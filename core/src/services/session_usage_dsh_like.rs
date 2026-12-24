//! DSH 类格式的用量导入：DeepSeek Harness 与由它发展而来的工具共用的部分，移植自 cc-switch（MIT）的
//! src-tauri/src/services/session_usage_dsh.rs。
//!
//! 与上游不同：上游只有 DeepSeek Harness 一种；这里把“哪一种记录是什么意思”交给各工具的 [`Source::translate`]，
//! 见 `session_usage_dsh` 与 `session_usage_ftai`，它们互不引用。续读、去重、计价与入库在这里，不得按工具判断。
//!
//! 每个会话写成 `<数据目录>/sessions/<项目目录>/<会话目录>/session.v<版本>.jsonl.zstd`（关闭压缩时没有 `.zstd`）。
//! `.zstd` 文件是一串首尾相接、各自独立可解的 zstd 帧：每追加一个事件批次就追加一帧，所以不能整文件一次解压，
//! 必须逐帧解码，并容忍末尾那一帧只写了一半。
//!
//! 数据流：
//! ```text
//! sessions/*/*/session.v*.jsonl.zstd → 逐帧解压 → 由各工具解释 → 去重 → 费用计算 → proxy_request_logs 表
//! ```

use crate::database::{lock_conn, Database};
use crate::dsh_like_file::{scan_zstd_frames, version, ZSTD_MAGIC};
use crate::error::{tr, AppError};
use crate::proxy::usage::parser::TokenUsage;
use crate::services::{
    session_usage::{
        cost_columns, estimated_first_token_ms, estimated_latency_ms, metadata_modified_nanos,
        SessionSyncResult, SyncCursor,
    },
    sql_helpers::INPUT_TOKEN_SEMANTICS_FRESH,
    usage_stats::find_model_pricing,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fs,
    io::{Read, Seek, SeekFrom},
    ops::RangeInclusive,
    path::Path,
};

/// 一种工具自己的部分
pub(crate) struct Source {
    /// 写入 `proxy_request_logs.app_type` 的应用标识，也是请求编号与游标的前缀
    pub app: &'static str,
    /// `session_usage_dedup` / `proxy_request_logs.data_source` 里的来源标识。各工具不同，去重因此互不影响
    pub data_source: &'static str,
    /// 工具的名称，用于错误信息
    pub name: &'static str,
    /// 能够解读的格式版本。去重账本使已入库的请求不会重导，因此其他版本一律不导入，以免记错之后无法更正
    pub versions: RangeInclusive<u32>,
    /// 解释一条记录；与用量无关的为 `None`
    pub translate: fn(&Value) -> Option<Entry<'_>>,
    /// 用于计价与分组的模型名，写入 `pricing_model` 列；与日志中的相同时为 `None`。
    /// `model` 列始终保留日志中的原文
    pub pricing_model: fn(&rusqlite::Connection, &str) -> Option<String>,
}

/// 轮次与步骤
pub(crate) type Step = (u64, u64);

/// 一条记录中与用量有关的内容
pub(crate) enum Entry<'a> {
    /// 一次请求开始，由此计时
    Started(Step),
    /// 此后各次回复所用的 effort，直到再次写明；没有的为 `None`
    Effort(Option<&'a str>),
    Reply {
        step: Step,
        /// 分叉出来的会话把父会话的前缀原样抄进新日志，编号随之不变，据此只记一次
        id: Option<&'a str>,
        /// 最早一块输出的时间
        first_output: Option<i64>,
        call: Call<'a>,
    },
    /// 压缩上下文时另发的请求，没有计时，日志中也没有写明 effort
    Compaction { id: &'a str, call: Call<'a> },
}

pub(crate) struct Call<'a> {
    pub model: Option<&'a str>,
    pub provider: Provider,
    /// 输入不含缓存，几项互不重叠
    pub usage: TokenUsage,
}

/// 占位供应商：会话日志不知道用户在 CC Switch 里建过哪张卡，和其余应用一致
#[derive(Clone, Copy)]
pub(crate) struct Provider {
    pub id: &'static str,
    /// 详情面板里标明这条记录来自会话日志导入
    pub kind: &'static str,
}

/// 一张从会话日志里解析出来、还没入库的请求。
struct PendingRequest {
    request_id: String,
    model: String,
    usage: TokenUsage,
    created_at_ms: i64,
    latency_ms: i64,
    first_token_ms: Option<i64>,
    session_id: String,
    provider: Provider,
    effort: Option<String>,
}

/// 解读后面的内容时须知道的前文。续读从上次的末尾开始，因此与游标一同保存
#[derive(Default)]
struct Context {
    /// 各步开始的时间，用来估算耗时与首字
    steps: HashMap<Step, i64>,
    effort: Option<String>,
}

/// [`Context`] 保存时的样子
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Saved {
    /// 没有 effort 时沿用早先的格式，已有的游标照常可用
    Steps(Vec<(Step, i64)>),
    Full {
        steps: Vec<(Step, i64)>,
        effort: String,
    },
}

impl Context {
    fn load(state: &str) -> Result<Self, AppError> {
        let saved = serde_json::from_str(state)
            .map_err(|error| AppError::Config(format!("Invalid session parser state: {error}")))?;
        let (steps, effort) = match saved {
            Saved::Steps(steps) => (steps, None),
            Saved::Full { steps, effort } => (steps, Some(effort)),
        };
        Ok(Self {
            steps: steps.into_iter().collect(),
            effort,
        })
    }

    fn save(self) -> Result<String, AppError> {
        let steps = self.steps.into_iter().collect();
        serde_json::to_string(&match self.effort {
            None => Saved::Steps(steps),
            Some(effort) => Saved::Full { steps, effort },
        })
        .map_err(|error| AppError::Config(error.to_string()))
    }
}

/// 扫描并导入 root（会话根目录）中的用量。
pub(crate) fn sync(
    db: &Database,
    root: &Path,
    cursors: &crate::services::session_usage::SyncCursors,
    source: &Source,
) -> Result<SessionSyncResult, AppError> {
    let mut result = SessionSyncResult::default();
    let mut unsupported = None;
    // 目录层级：sessions/<项目>/<会话>/session.v4.jsonl(.zstd)
    let Ok(projects) = fs::read_dir(root) else {
        return Ok(result);
    };
    for project in projects.flatten() {
        let Ok(sessions) = fs::read_dir(project.path()) else {
            continue;
        };
        for session in sessions.flatten() {
            let session_dir = session.path();
            if !session_dir.is_dir() {
                continue;
            }
            // 会话目录名就是编码后的 session id（`session-<uuid>`），先写到
            // 目录名上，读文件时不用等表头也是稳定的。
            let session_id = session.file_name().to_string_lossy().into_owned();
            let Ok(entries) = fs::read_dir(&session_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(version) = path.file_name().and_then(OsStr::to_str).and_then(version)
                else {
                    continue;
                };
                if !path.is_file() {
                    continue;
                }
                if !source.versions.contains(&version) {
                    unsupported = unsupported.max(Some(version));
                    continue;
                }
                let key = format!("{}:{}", source.app, path.to_string_lossy());
                match sync_file(db, &path, &session_id, &key, cursors, source) {
                    Ok(part) => result.merge(part),
                    Err(error) => result.errors.push(format!(
                        "{} 会话 {}: {error}",
                        source.name,
                        path.display()
                    )),
                }
            }
        }
    }
    if let Some(version) = unsupported {
        let problem = tr!(
            "{} 的会话格式 v{} 暂不支持，其用量没有导入",
            "{} session format v{} is not supported yet; its usage was not imported",
            source.name,
            version
        );
        log::warn!("{problem}");
        result.errors.push(problem);
    }
    Ok(result)
}

/// 一次同步从会话日志里读到的增量。
struct SessionChunk {
    /// 只含完整帧（`.zstd`）或完整行（纯 JSONL）的 JSONL 文本。
    text: Vec<u8>,
    /// 每个完整帧/行在 `text` 里的结束位置，以及它在文件里的绝对结束位置。
    boundaries: Vec<(usize, i64)>,
    /// 续读起点是否落在合法边界上；不是说明文件被重写过，需要从头重扫。
    boundary_ok: bool,
}

fn sync_file(
    db: &Database,
    path: &Path,
    session_id: &str,
    key: &str,
    cursors: &HashMap<String, SyncCursor>,
    source: &Source,
) -> Result<SessionSyncResult, AppError> {
    let metadata = fs::metadata(path).map_err(|error| AppError::io(path, error))?;
    let modified = metadata_modified_nanos(&metadata);
    let size = metadata.len() as i64;
    let cursor = cursors.get(key);
    // 上次已经处理到文件末尾、文件也没变：直接跳过。
    if cursor.is_some_and(|cursor| {
        cursor.last_modified == modified
            && cursor.last_byte_offset == Some(size)
            && cursor.parser_state.is_some()
    }) {
        return Ok(SessionSyncResult::default());
    }

    // 从上次处理到的字节位置续读。会话日志只会追加，整份重读/重解压是 O(文件长度) 的
    // 无谓开销：一个长会话每次同步都要把所有历史重新解一遍。
    let mut start = cursor
        // Older cursors did not save step timestamps. Replay once to recover the context;
        // the durable request ledger prevents previously imported usage from being counted twice.
        .filter(|cursor| cursor.parser_state.is_some())
        .and_then(|cursor| cursor.last_byte_offset)
        .filter(|offset| (0..=size).contains(offset))
        .unwrap_or(0);
    let mut chunk = read_chunk(path, start)?;
    if !chunk.boundary_ok {
        // 续读点不在帧头说明文件被重写过，从头重扫（去重账本保证不会重复入库）。
        start = 0;
        chunk = read_chunk(path, 0)?;
    }
    // 还没有完整帧（刚创建、正在写第一帧）或没有新内容：这一轮先不动游标，下一轮再看，
    // 别把它当成同步错误。
    if chunk.text.is_empty() {
        return Ok(SessionSyncResult {
            files_scanned: 1,
            ..Default::default()
        });
    }
    let mut context = cursor
        .filter(|_| start > 0)
        .and_then(|cursor| cursor.parser_state.as_deref())
        .map_or_else(|| Ok(Context::default()), Context::load)?;
    let pending = collect_requests(&chunk.text, session_id, &mut context, source);
    let parser_state = context.save()?;
    // 游标推进到这批增量最后一个完整帧的末尾：下一轮只读新追加的部分。测试与真实日志里
    // 一次 append 就是一帧，所以窗口边界永远落在帧边界上。
    let next_offset = chunk
        .boundaries
        .last()
        .map(|(_, file_end)| *file_end)
        .unwrap_or(start);

    let mut result = SessionSyncResult {
        files_scanned: 1,
        ..Default::default()
    };
    let mut conn = lock_conn!(db.conn);
    let tx = conn.transaction()?;
    for request in pending {
        // 先记长期收据：日志被重写、分叉或明细行被汇总剪掉之后，都不会重导。
        if tx.execute(
            "INSERT OR IGNORE INTO session_usage_dedup (data_source, request_id, semantic_id, has_entry_id)
             VALUES (?1, ?2, ?2, 1)",
            rusqlite::params![source.data_source, request.request_id],
        )? == 0
        {
            result.skipped += 1;
            continue;
        }
        // 计价按去掉路由前缀的模型名，并把真正用于计价的 id 记在 pricing_model 上，
        // 面板的模型分组也按它收敛，避免同一个模型被拆成两行。
        let pricing_model = (source.pricing_model)(&tx, &request.model);
        let priced_as = pricing_model.as_deref().unwrap_or(&request.model);
        let amounts = cost_columns(
            source.app,
            &request.usage,
            find_model_pricing(&tx, priced_as).as_ref(),
            Decimal::ONE,
        );
        tx.execute(
            "INSERT OR IGNORE INTO proxy_request_logs (
                request_id, provider_id, app_type, model, request_model, pricing_model,
                input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                input_cost_usd, output_cost_usd, cache_read_cost_usd, cache_creation_cost_usd, total_cost_usd,
                latency_ms, first_token_ms, status_code, session_id, provider_type, is_streaming,
                cost_multiplier, created_at, data_source, input_token_semantics, reasoning_effort
            ) VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 200, ?17, ?18, 1, '1', ?19, ?20, ?21, ?22)",
            rusqlite::params![
                request.request_id,
                request.provider.id,
                source.app,
                request.model,
                pricing_model,
                request.usage.input_tokens,
                request.usage.output_tokens,
                request.usage.cache_read_tokens,
                request.usage.cache_creation_tokens,
                amounts[0],
                amounts[1],
                amounts[2],
                amounts[3],
                amounts[4],
                request.latency_ms,
                request.first_token_ms,
                request.session_id,
                request.provider.kind,
                request.created_at_ms / 1000,
                source.data_source,
                INPUT_TOKEN_SEMANTICS_FRESH,
                request.effort,
            ],
        )?;
        Database::apply_session_peak_pricing(&tx, &request.request_id, priced_as, None, None)?;
        result.imported += 1;
    }
    update_sync_state(&tx, key, modified, size, next_offset, &parser_state)?;
    tx.commit()?;
    Ok(result)
}

/// 游标同时记下文件大小（判断“这一轮没新内容”）和已处理到的字节位置（下一轮从这里续读）。
fn update_sync_state(
    conn: &rusqlite::Connection,
    file_path: &str,
    last_modified: i64,
    file_size: i64,
    byte_offset: i64,
    parser_state: &str,
) -> Result<(), AppError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    conn.prepare_cached(
        "INSERT OR REPLACE INTO session_log_sync
             (file_path, last_modified, last_line_offset, last_synced_at, last_byte_offset, parser_state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .and_then(|mut stmt| {
        stmt.execute(rusqlite::params![
            file_path,
            last_modified,
            file_size,
            now,
            byte_offset,
            parser_state
        ])
    })
    .map_err(|error| AppError::Database(format!("更新同步状态失败: {error}")))?;
    Ok(())
}

/// 从 `start` 读到文件末尾，只留下完整的帧或完整的行。
fn read_chunk(path: &Path, start: i64) -> Result<SessionChunk, AppError> {
    let mut file = fs::File::open(path).map_err(|error| AppError::io(path, error))?;
    if start > 0 {
        file.seek(SeekFrom::Start(start as u64))
            .map_err(|error| AppError::io(path, error))?;
    }
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)
        .map_err(|error| AppError::io(path, error))?;
    if path.extension().and_then(OsStr::to_str) == Some("zstd") {
        decode_zstd_frames(&tail, start, path)
    } else {
        Ok(complete_lines(&tail, start))
    }
}

/// 逐帧解压拼接的 zstd 流：只在解出完整帧时前移，末尾写了一半的帧留给下一轮。
fn decode_zstd_frames(tail: &[u8], start: i64, path: &Path) -> Result<SessionChunk, AppError> {
    let boundary_ok =
        tail.len() < 4 || u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]) == ZSTD_MAGIC;
    let (frames, _torn) = scan_zstd_frames(tail);
    let mut text = Vec::new();
    let mut boundaries = Vec::with_capacity(frames.len());
    for (frame_start, frame_end) in frames {
        let decoded = zstd::stream::decode_all(&tail[frame_start..frame_end]).map_err(|error| {
            AppError::Message(format!(
                "解压会话日志帧失败（{} 第 {} 字节处）: {error}",
                path.display(),
                start + frame_start as i64
            ))
        })?;
        text.extend_from_slice(&decoded);
        boundaries.push((text.len(), start + frame_end as i64));
    }
    Ok(SessionChunk {
        text,
        boundaries,
        boundary_ok,
    })
}

/// 纯 JSONL：只取到最后一个换行符，没写完的那一行留给下一轮。
fn complete_lines(tail: &[u8], start: i64) -> SessionChunk {
    let end = tail
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let text = tail[..end].to_vec();
    SessionChunk {
        text,
        boundaries: vec![(end, start + end as i64)],
        boundary_ok: true,
    }
}

/// 逐行解析会话日志，收集所有带用量的请求。
fn collect_requests(
    text: &[u8],
    session_id: &str,
    context: &mut Context,
    source: &Source,
) -> Vec<PendingRequest> {
    let mut requests = Vec::new();
    for line in text.split(|byte| *byte == b'\n') {
        if line.iter().all(|byte| byte.is_ascii_whitespace()) {
            continue;
        }
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let (Some(entry), Some(time)) = (
            (source.translate)(&row),
            row.get("time").and_then(Value::as_i64),
        ) else {
            continue;
        };
        let (request_id, call, latency_ms, first_token_ms, effort) = match entry {
            Entry::Started(step) => {
                context.steps.insert(step, time);
                continue;
            }
            Entry::Effort(effort) => {
                context.effort = effort.map(str::to_owned);
                continue;
            }
            Entry::Reply {
                step,
                id,
                first_output,
                call,
            } => {
                let start = context.steps.remove(&step);
                let latency_ms = start
                    .and_then(|start| estimated_latency_ms(start, time))
                    .unwrap_or(0);
                let first_token_ms = match (start, first_output) {
                    (Some(start), Some(first_output)) if latency_ms > 0 => {
                        estimated_first_token_ms(start, first_output, latency_ms)
                    }
                    _ => None,
                };
                // 没有编号时退化为整行内容的指纹，同样能保证不重复入库。
                let id = id
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{:x}", Sha256::digest(row.to_string().as_bytes())));
                (
                    format!("{}:{id}", source.app),
                    call,
                    latency_ms,
                    first_token_ms,
                    context.effort.clone(),
                )
            }
            Entry::Compaction { id, call } => (
                format!("{}:compaction:{id}", source.app),
                call,
                0,
                None,
                None,
            ),
        };
        let model = call.model.unwrap_or("unknown").to_owned();
        requests.push(PendingRequest {
            request_id,
            usage: TokenUsage {
                model: Some(model.clone()),
                ..call.usage
            },
            model,
            created_at_ms: time,
            latency_ms,
            first_token_ms,
            session_id: session_id.to_owned(),
            provider: call.provider,
            effort,
        });
    }
    requests
}

// ── 供各工具取值 ──

/// 不为空的文字
pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// 事件所在的轮次与步骤
pub(crate) fn step(data: &Value) -> Step {
    let number = |key: &str| data.get(key).and_then(Value::as_u64).unwrap_or(u64::MAX);
    (number("turn"), number("step"))
}

/// 四项依次为不含缓存的输入、输出、读取缓存、写入缓存；全为 0 时返回 `None`。
pub(crate) fn tokens(counts: [Option<&Value>; 4]) -> Option<TokenUsage> {
    let [input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens] =
        counts.map(token_count);
    (input_tokens != 0
        || output_tokens != 0
        || cache_read_tokens != 0
        || cache_creation_tokens != 0)
        .then_some(TokenUsage {
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_creation_tokens,
            ..Default::default()
        })
}

/// `stream` 里最早一块的时间戳：`time` 是整块的发送时间，`time0` 是打包块的起始时间。
pub(crate) fn first_output_time(stream: Option<&Value>) -> Option<i64> {
    stream?
        .as_array()?
        .iter()
        .flat_map(|entry| [entry.get("time"), entry.get("time0")])
        .flatten()
        .filter_map(Value::as_i64)
        .min()
}

fn token_count(value: Option<&Value>) -> u32 {
    value
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(u64::from(u32::MAX)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 早先的游标只有各步开始的时间；没有 effort 的工具至今如此
    #[test]
    fn cursors_without_effort_keep_their_format() {
        let old = "[[[1,2],5]]";
        let context = Context::load(old).unwrap();
        assert_eq!((context.steps[&(1, 2)], &context.effort), (5, &None));
        assert_eq!(context.save().unwrap(), old);

        let context = Context {
            steps: HashMap::from([((1, 2), 5)]),
            effort: Some("high".into()),
        };
        let context = Context::load(&context.save().unwrap()).unwrap();
        assert_eq!(
            (context.steps[&(1, 2)], context.effort.as_deref()),
            (5, Some("high"))
        );
        assert!(Context::load("{}").is_err());
    }
}
