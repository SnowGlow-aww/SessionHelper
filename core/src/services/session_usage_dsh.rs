//! 移植自 cc-switch（MIT）的 src-tauri/src/services/session_usage_dsh.rs。续读、去重、计价与入库见 `session_usage_dsh_like`。
//!
//! DeepSeek Harness（DSH）会话日志用量导入。
//!
//! DSH 把每个会话写成
//! `$DSH_HOME/sessions/<项目目录>/<会话目录>/session.v4.jsonl.zstd`
//! （关闭压缩时是 `session.v4.jsonl`）。
//!
//! 一次模型调用的用量挂在 `assistant/message` 事件上：
//!
//! ```json
//! {"type":"assistant/message","time":1792746645334,"data":{
//!   "turn":1,"step":1,
//!   "message":{"id":"...","source":{"kind":"model","provider":"deepseek-account","model":"deepseek-flash"}},
//!   "usage":{"inputTokens":1895,"outputTokens":561,"cacheReadTokens":8704,"cacheWriteTokens":0,"totalTokens":11160},
//!   "stream":[...]}}
//! ```
//!
//! `inputTokens` 是**不含缓存**的新增输入（DSH 的三种 token 互不重叠，
//! `totalTokens = input + output + cacheRead + cacheWrite`），所以按 fresh-input
//! 语义入库。耗时用 `step/start` 到 `assistant/message` 的时间差估算，首字时间
//! 取 `stream` 里最早的一块时间戳。
//!
//! `/compact` 和自动压缩另发一次模型请求，不产生 `assistant/message`，用量挂在
//! `compaction/summary` 上，口径相同，模型和路由直接写在 `data` 里：
//!
//! ```json
//! {"type":"compaction/summary","time":1792746645334,"data":{
//!   "compactionId":"...","provider":"deepseek-account","model":"deepseek-flash",
//!   "usage":{"inputTokens":1895,"outputTokens":561,"cacheReadTokens":8704},
//!   "summary":[...]}}
//! ```

use crate::database::Database;
use crate::dsh_config;
use crate::error::AppError;
use crate::proxy::usage::parser::TokenUsage;
use crate::services::{
    session_usage::{SessionSyncResult, SyncCursors},
    session_usage_dsh_like::{
        self, first_output_time, step, text, tokens, Call, Entry, Provider, Source,
    },
    usage_stats::find_model_pricing,
};
use serde_json::Value;
use std::path::PathBuf;

/// 写入 `proxy_request_logs.app_type` 的应用标识。
///
/// DSH 没有路由服务，用量只来自会话日志。Web 和 Desktop 共用 `$DSH_HOME/sessions`，
/// 会话里也没记是哪一端建的，所以两端的用量合并记在 `dsh` 名下。
const DSH_APP_TYPE: &str = "dsh";

const SESSION: Provider = Provider {
    id: "_dsh_session",
    kind: "dsh_session",
};
/// DeepSeek 账号（OAuth 登录）路由的请求单独记一个占位供应商，用量面板能分开看
/// 登录账号和 API Key 供应商各用了多少。Web 和 Desktop 共用同一份登录。
const ACCOUNT: Provider = Provider {
    id: crate::proxy::usage::peak_pricing::DSH_ACCOUNT_PROVIDER_ID,
    kind: "dsh_account_session",
};
/// DSH 账号路由在会话日志 `source.provider` 里的名字（`@deepseek-ai/dsh-llm-deepseek-account`）。
const DSH_ACCOUNT_ROUTE: &str = "deepseek-account";

const SOURCE: Source = Source {
    app: DSH_APP_TYPE,
    data_source: "dsh_session",
    name: "DeepSeek Harness",
    versions: dsh_config::VERSIONS,
    translate,
    pricing_model,
};

/// 扫描并导入 DSH 会话用量（后台定时任务与手动同步共用）。
pub(crate) fn sync_dsh_usage(
    db: &Database,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    session_usage_dsh_like::sync(db, &dsh_sessions_root(), cursors, &SOURCE)
}

/// DSH 的会话根目录：`$DSH_HOME/sessions`，未设置环境变量时用 `~/.dsh/sessions`。
///
/// 与 DSH 自身同一套规则，用户把 home 指到别处时统计跟着走。
fn dsh_sessions_root() -> PathBuf {
    dsh_config::data_dir().join("sessions")
}

/// 带用量的 `assistant/message` 和 `compaction/summary`，以及供计时的 `step/start`。
fn translate(row: &Value) -> Option<Entry<'_>> {
    let data = row.get("data")?;
    match row.get("type")?.as_str()? {
        "step/start" => Some(Entry::Started(step(data))),
        "assistant/message" => {
            let message = data.get("message");
            let source = message.and_then(|message| message.get("source"));
            Some(Entry::Reply {
                step: step(data),
                id: message.and_then(|message| text(message, "id")),
                first_output: first_output_time(data.get("stream")),
                call: Call {
                    model: source.and_then(|source| text(source, "model")),
                    provider: provider(source.and_then(|source| text(source, "provider"))),
                    usage: usage(data)?,
                },
            })
        }
        // `compactionId` 是 DSH 给每次压缩生成的 UUID，分叉会话会原样抄过去，所以和
        // message id 一样跨文件去重。没有它的只有最早的 v0 日志，DSH 迁移时会补一个新 id，
        // 按内容指纹去重会把迁移前后的两份各记一次，直接跳过。
        "compaction/summary" => Some(Entry::Compaction {
            id: text(data, "compactionId")?,
            call: Call {
                model: text(data, "model"),
                provider: provider(text(data, "provider")),
                usage: usage(data)?,
            },
        }),
        _ => None,
    }
}

fn provider(route: Option<&str>) -> Provider {
    if route == Some(DSH_ACCOUNT_ROUTE) {
        ACCOUNT
    } else {
        SESSION
    }
}

/// `inputTokens` 不含缓存
fn usage(data: &Value) -> Option<TokenUsage> {
    let usage = data.get("usage")?;
    tokens(
        [
            "inputTokens",
            "outputTokens",
            "cacheReadTokens",
            "cacheWriteTokens",
        ]
        .map(|key| usage.get(key)),
    )
}

/// DSH 的模型 id 可能带 `<路由>:<模型>` 前缀（例如网关写入的
/// `global:deepseek-v4.1-flash`）。原样查得到定价时不动；查不到就把去掉前缀的
/// 裸模型名交给 `pricing_model` 列。
///
/// 关键在于**当时有没有价都要记下裸名**：`pricing_model` 为空时，
/// `backfill_missing_usage_costs` 会回落到 `model` 列，而
/// `clean_model_id_for_pricing` 取的是 `:` **前**的部分，`global:<新模型>` 会被
/// 当成 `global` 去查，之后定价表补上 `<新模型>` 也永远补不回费用；记下裸名后，
/// 补价时按 `pricing_model` 就能命中。
///
/// 不直接改写 `model` 列：请求日志仍显示 DSH 真实写入的 id，和其余会话导入器
/// 一致；只有计价与模型分组收敛到干净的名字。
fn pricing_model(conn: &rusqlite::Connection, model: &str) -> Option<String> {
    if find_model_pricing(conn, model).is_some() {
        return None;
    }
    let (_, stripped) = model.split_once(':')?;
    (!stripped.is_empty()).then(|| stripped.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::sql_helpers::INPUT_TOKEN_SEMANTICS_FRESH;
    use serde_json::json;
    use serial_test::serial;
    use std::{fs, path::Path};

    /// 导入 root 中的用量，不经环境变量
    fn sync_dsh_usage_from(db: &Database, root: &Path) -> Result<SessionSyncResult, AppError> {
        let cursors = crate::services::session_usage::load_sync_cursors(db)?;
        session_usage_dsh_like::sync(db, root, &cursors, &SOURCE)
    }

    /// 一帧 = 一个事件批次。真实写入器每批追加一帧，测试里也用同样形状。
    fn frame(events: &[Value]) -> Vec<u8> {
        let text = events
            .iter()
            .map(|event| format!("{event}\n"))
            .collect::<String>();
        zstd::stream::encode_all(text.as_bytes(), 3).unwrap()
    }

    fn header() -> Value {
        json!({"type":"session","version":4,"id":"session-test","createdAt":1_792_746_632_526i64,
               "cwd":"D:\\proj","isSeeded":false,"delegationDepth":0,"agentPreset":"standard"})
    }

    fn step_start(turn: u64, step: u64, time: i64) -> Value {
        json!({"type":"step/start","seq":1,"time":time,"data":{"turn":turn,"step":step}})
    }

    #[allow(clippy::too_many_arguments)]
    fn assistant_message(
        turn: u64,
        step: u64,
        id: &str,
        time: i64,
        model: &str,
        input: u64,
        output: u64,
        cache_read: u64,
        first_output: i64,
    ) -> Value {
        json!({
            "type":"assistant/message","seq":2,"time":time,
            "data":{
                "turn":turn,"step":step,
                "message":{"role":"assistant","id":id,
                    "source":{"kind":"model","provider":"deepseek-account","model":model},
                    "content":[{"type":"text","text":"ok"}]},
                "usage":{"inputTokens":input,"outputTokens":output,
                         "cacheReadTokens":cache_read,"cacheWriteTokens":0},
                "stream":[{"type":"chunk","time":first_output,"chunk":{"type":"block-start","index":0}}]
            }
        })
    }

    fn compaction_summary(id: &str, time: i64, provider: &str, usage: Option<Value>) -> Value {
        let mut event = json!({
            "type":"compaction/summary","seq":5,"time":time,
            "data":{
                "compactionId":id,
                "summary":[{"type":"text","text":"summary"}],
                "rawOutput":[{"type":"text","text":"summary"}],
                "llmStreamCall":true,
                "shadowedRange":{"start":1,"end":4},"shadowedSeqs":[1,2,3,4],
                "shadowedTokenCount":5_000,
                "provider":provider,"model":"deepseek-flash","maxTokens":8_192
            }
        });
        if let Some(usage) = usage {
            event["data"]["usage"] = usage;
        }
        event
    }

    fn write_lines(path: &Path, events: &[Value]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            events
                .iter()
                .map(|event| format!("{event}\n"))
                .collect::<String>(),
        )
        .unwrap();
    }

    fn row_count(db: &Database) -> i64 {
        db.conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM proxy_request_logs", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[test]
    fn dsh_usage_counts_each_compaction_request_once() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("--proj--");
        let path = project.join("session-test").join("session.v4.jsonl.zstd");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let time = 1_700_000_003_000;
        let conversation = [
            header(),
            step_start(1, 1, time - 3_000),
            assistant_message(1, 1, "m1", time, "deepseek-flash", 100, 50, 900, time),
        ];
        // 推理 token 已含在输出里，不另外相加。
        let usage = json!({"inputTokens":30,"outputTokens":400,"cacheReadTokens":4_000,
            "cacheWriteTokens":7,"reasoningTokens":120,"totalTokens":4_437});
        let compactions = [
            json!({"type":"compaction/start","seq":4,"time":time + 1_000,
                   "data":{"compactionId":"c1","turn":null}}),
            compaction_summary("c1", time + 9_000, DSH_ACCOUNT_ROUTE, Some(usage.clone())),
            json!({"type":"compaction/end","seq":7,"time":time + 9_000,
                   "data":{"compactionId":"c1","turn":null}}),
            compaction_summary("c2", time + 20_000, "my-relay", Some(usage.clone())),
            // 供应商没报用量、用量全 0、v0 日志没有 compactionId：都不入库。
            compaction_summary("c3", time + 30_000, "my-relay", None),
            compaction_summary(
                "c4",
                time + 40_000,
                "my-relay",
                Some(json!({"inputTokens":0,"outputTokens":0})),
            ),
            compaction_summary("", time + 50_000, "my-relay", Some(usage)),
        ];

        fs::write(&path, frame(&conversation)).unwrap();
        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 1);
        // 压缩事件在已有游标之后追加，按增量读到。
        let mut bytes = frame(&conversation);
        bytes.extend(frame(&compactions));
        fs::write(&path, &bytes).unwrap();
        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 2);

        {
            let conn = db.conn.lock().unwrap();
            let rows = conn
                .prepare(
                    "SELECT request_id, provider_id, model, input_tokens, output_tokens,
                            cache_read_tokens, cache_creation_tokens, created_at, session_id
                     FROM proxy_request_logs WHERE request_id LIKE 'dsh:compaction:%'
                     ORDER BY created_at",
                )
                .unwrap()
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        [row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?],
                        row.get::<_, i64>(7)?,
                        row.get::<_, String>(8)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<(String, String, String, [i64; 4], i64, String)>, _>>()
                .unwrap();
            let expected = |id: &str, provider: &str, at_ms: i64| {
                (
                    format!("dsh:compaction:{id}"),
                    provider.to_string(),
                    "deepseek-flash".to_string(),
                    [30, 400, 4_000, 7],
                    at_ms / 1000,
                    "session-test".to_string(),
                )
            };
            assert_eq!(
                rows,
                vec![
                    expected("c1", ACCOUNT.id, time + 9_000),
                    expected("c2", SESSION.id, time + 20_000),
                ]
            );
        }

        // 游标丢失后整份重读、分叉会话抄走同一段日志，都不重复计数。
        db.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM session_log_sync", [])
            .unwrap();
        let fork = project.join("session-fork").join("session.v4.jsonl.zstd");
        fs::create_dir_all(fork.parent().unwrap()).unwrap();
        fs::write(&fork, &bytes).unwrap();
        let again = sync_dsh_usage_from(&db, dir.path()).unwrap();
        assert_eq!((again.imported, again.skipped), (0, 6));
        assert_eq!(row_count(&db), 3);
    }

    #[test]
    fn dsh_usage_imports_messages_with_tokens_timing_and_dedup() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("--proj--")
            .join("session-test")
            .join("session.v4.jsonl");
        let events = vec![
            header(),
            step_start(1, 1, 1_700_000_000_000),
            assistant_message(
                1,
                1,
                "m1",
                1_700_000_003_000,
                "deepseek-flash",
                100,
                50,
                900,
                1_700_000_000_200,
            ),
            step_start(1, 2, 1_700_000_010_000),
            // 第二次调用走 API Key 供应商（pi-ai 路由），不是 DeepSeek 账号
            {
                let mut message = assistant_message(
                    1,
                    2,
                    "m2",
                    1_700_000_012_500,
                    "deepseek-pro",
                    20,
                    10,
                    1_000,
                    1_700_000_010_300,
                );
                message["data"]["message"]["source"]["provider"] = json!("gateway");
                message
            },
        ];
        write_lines(&path, &events);

        let first = sync_dsh_usage_from(&db, dir.path()).unwrap();
        assert_eq!(first.files_scanned, 1);
        assert_eq!(first.imported, 2);
        assert!(first.errors.is_empty(), "{:?}", first.errors);
        assert_eq!(row_count(&db), 2);

        {
            let conn = db.conn.lock().unwrap();
            let mut stmt = conn
                .prepare(
                    "SELECT app_type, provider_id, model, input_tokens, output_tokens,
                            cache_read_tokens, latency_ms, first_token_ms, session_id,
                            input_token_semantics, data_source, created_at
                     FROM proxy_request_logs ORDER BY created_at, first_token_ms",
                )
                .unwrap();
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, Option<i64>>(7)?,
                        row.get::<_, Option<String>>(8)?,
                        row.get::<_, i64>(9)?,
                        row.get::<_, String>(10)?,
                        row.get::<_, i64>(11)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(
                rows,
                vec![
                    (
                        "dsh".to_string(),
                        "_dsh_account_session".to_string(),
                        "deepseek-flash".to_string(),
                        100,
                        50,
                        900,
                        3_000,
                        Some(200),
                        Some("session-test".to_string()),
                        INPUT_TOKEN_SEMANTICS_FRESH,
                        "dsh_session".to_string(),
                        1_700_000_003,
                    ),
                    (
                        "dsh".to_string(),
                        "_dsh_session".to_string(),
                        "deepseek-pro".to_string(),
                        20,
                        10,
                        1_000,
                        2_500,
                        Some(300),
                        Some("session-test".to_string()),
                        INPUT_TOKEN_SEMANTICS_FRESH,
                        "dsh_session".to_string(),
                        1_700_000_012,
                    ),
                ]
            );
        }

        // 没变化就不重扫。
        let unchanged = sync_dsh_usage_from(&db, dir.path()).unwrap();
        assert_eq!(unchanged.files_scanned, 0);
        assert_eq!(unchanged.imported, 0);
    }

    #[test]
    fn dsh_usage_skips_already_imported_messages_after_growth() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("--proj--")
            .join("session-test")
            .join("session.v4.jsonl");
        let mut events = vec![
            header(),
            step_start(1, 1, 1_700_000_000_000),
            assistant_message(
                1,
                1,
                "m1",
                1_700_000_003_000,
                "deepseek-flash",
                100,
                50,
                900,
                1_700_000_000_200,
            ),
        ];
        write_lines(&path, &events);
        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 1);

        events.push(assistant_message(
            1,
            2,
            "m2",
            1_700_000_012_500,
            "deepseek-flash",
            20,
            10,
            1_000,
            1_700_000_010_300,
        ));
        write_lines(&path, &events);
        let second = sync_dsh_usage_from(&db, dir.path()).unwrap();
        assert_eq!(second.imported, 1);
        // 续读只读追加的那一段，之前那条根本不会被再读一遍，因此不会算作 skipped
        assert_eq!(second.skipped, 0);
        assert_eq!(row_count(&db), 2);
    }

    #[test]
    fn dsh_usage_decodes_concatenated_frames_and_waits_for_torn_tail() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("--proj--")
            .join("session-test")
            .join("session.v4.jsonl.zstd");
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let first = frame(&[
            header(),
            step_start(1, 1, 1_700_000_000_000),
            assistant_message(
                1,
                1,
                "m1",
                1_700_000_003_000,
                "deepseek-flash",
                100,
                50,
                900,
                1_700_000_000_200,
            ),
        ]);
        let second = frame(&[assistant_message(
            1,
            2,
            "m2",
            1_700_000_012_500,
            "deepseek-flash",
            20,
            10,
            1_000,
            1_700_000_010_300,
        )]);
        let third = frame(&[assistant_message(
            1,
            3,
            "m3",
            1_700_000_020_000,
            "deepseek-flash",
            30,
            15,
            1_100,
            1_700_000_019_200,
        )]);

        // 两帧完整 + 第三帧只写了一半：正在运行的会话就是这个状态。
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&first);
        bytes.extend_from_slice(&second);
        bytes.extend_from_slice(&third[..third.len() / 2]);
        fs::write(&path, &bytes).unwrap();

        let partial = sync_dsh_usage_from(&db, dir.path()).unwrap();
        assert_eq!(partial.imported, 2);

        bytes.extend_from_slice(&third[third.len() / 2..]);
        fs::write(&path, &bytes).unwrap();
        let complete = sync_dsh_usage_from(&db, dir.path()).unwrap();
        assert_eq!(complete.imported, 1);
        // 前两帧上一轮已经处理过，这一轮从游标续读，不会再解一遍
        assert_eq!(complete.skipped, 0);
        assert_eq!(row_count(&db), 3);
    }

    #[test]
    fn dsh_usage_prices_known_models_and_keeps_unknown_models_at_zero() {
        let db = Database::memory().unwrap();
        {
            let conn = db.conn.lock().unwrap();
            // 覆盖内置定价：这条断言要的是「按 pricing 表算」，不是某个版本的种子数据。
            conn.execute(
                "INSERT OR REPLACE INTO model_pricing (model_id, display_name, input_cost_per_million,
                    output_cost_per_million, cache_read_cost_per_million, cache_creation_cost_per_million)
                 VALUES ('deepseek-flash', 'DeepSeek V4.1 Flash', '0.3', '1.2', '0.006', '0')",
                [],
            )
            .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("--proj--")
            .join("session-test")
            .join("session.v4.jsonl");
        write_lines(
            &path,
            &[
                header(),
                step_start(1, 1, 1_700_000_000_000),
                assistant_message(
                    1,
                    1,
                    "m1",
                    1_700_000_003_000,
                    "deepseek-flash",
                    1_000_000,
                    1_000_000,
                    1_000_000,
                    1_700_000_000_200,
                ),
                assistant_message(
                    1,
                    2,
                    "m2",
                    1_700_000_012_500,
                    "unpriced-model",
                    1_000_000,
                    1_000_000,
                    0,
                    1_700_000_010_300,
                ),
            ],
        );
        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 2);

        let conn = db.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT model, input_cost_usd, output_cost_usd, cache_read_cost_usd, total_cost_usd
                 FROM proxy_request_logs ORDER BY model",
            )
            .unwrap();
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            rows[0],
            (
                "deepseek-flash".to_string(),
                "0.3".to_string(),
                "1.2".to_string(),
                "0.006".to_string(),
                "1.506".to_string(),
            )
        );
        assert_eq!(rows[1].0, "unpriced-model");
        assert_eq!(rows[1].4, "0");
    }

    #[test]
    fn dsh_usage_prices_route_prefixed_models_by_the_bare_model_name() {
        let db = Database::memory().unwrap();
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO model_pricing (model_id, display_name, input_cost_per_million,
                    output_cost_per_million, cache_read_cost_per_million, cache_creation_cost_per_million)
                 VALUES ('deepseek-v4.1-flash', 'DeepSeek V4.1 Flash', '1', '2', '0.1', '0')",
                [],
            )
            .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("--proj--")
            .join("session-test")
            .join("session.v4.jsonl");
        write_lines(
            &path,
            &[
                header(),
                step_start(1, 1, 1_700_000_000_000),
                assistant_message(
                    1,
                    1,
                    "m1",
                    1_700_000_003_000,
                    "global:deepseek-v4.1-flash",
                    1_000_000,
                    1_000_000,
                    0,
                    1_700_000_000_200,
                ),
            ],
        );
        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 1);

        let conn = db.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT model, pricing_model, total_cost_usd FROM proxy_request_logs",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(row.0, "global:deepseek-v4.1-flash");
        assert_eq!(row.1.as_deref(), Some("deepseek-v4.1-flash"));
        assert_eq!(row.2, "3");
    }

    #[test]
    fn dsh_usage_reprices_prefixed_models_after_pricing_is_added() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("--proj--")
            .join("session-test")
            .join("session.v4.jsonl");
        write_lines(
            &path,
            &[
                header(),
                step_start(1, 1, 1_700_000_000_000),
                assistant_message(
                    1,
                    1,
                    "m1",
                    1_700_000_003_000,
                    "global:brand-new-model",
                    1_000_000,
                    500_000,
                    0,
                    1_700_000_000_200,
                ),
            ],
        );
        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 1);

        // 导入时还没有这个模型的定价：成本为 0，但裸模型名必须已经落库，
        // 否则之后补价时回填会回落到 `model` 列、把 `global` 当成模型名去查。
        {
            let conn = db.conn.lock().unwrap();
            let (pricing_model, total): (Option<String>, String) = conn
                .query_row(
                    "SELECT pricing_model, total_cost_usd FROM proxy_request_logs",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(pricing_model.as_deref(), Some("brand-new-model"));
            assert_eq!(total, "0");
        }

        // 之后补上定价：回填按 pricing_model 命中，把这条历史行重算。
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO model_pricing (model_id, display_name, input_cost_per_million,
                    output_cost_per_million, cache_read_cost_per_million, cache_creation_cost_per_million)
                 VALUES ('brand-new-model', 'Brand New Model', '1', '2', '0', '0')",
                [],
            )
            .unwrap();
        }
        assert_eq!(db.backfill_missing_usage_costs().unwrap(), 1);

        let conn = db.conn.lock().unwrap();
        let (pricing_model, total): (Option<String>, String) = conn
            .query_row(
                "SELECT pricing_model, total_cost_usd FROM proxy_request_logs",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(pricing_model.as_deref(), Some("brand-new-model"));
        assert_eq!(total, "2.000000");
    }

    /// 同步游标记下的字节位置，用来断言“这一轮到底从哪里续读”。
    fn cursor_byte_offset(db: &Database, path: &Path) -> Option<i64> {
        db.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT last_byte_offset FROM session_log_sync WHERE file_path = ?1",
                rusqlite::params![format!("dsh:{}", path.to_string_lossy())],
                |row| row.get::<_, Option<i64>>(0),
            )
            .unwrap()
    }

    #[test]
    fn dsh_usage_preserves_timing_across_syncs_and_database_reopen() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        use std::io::Write;
        let open_db = |path: &Path| {
            // 不用 Database::open：它会按数据目录读写定价文件，与这里要测的无关
            let db = Database::from_connection(rusqlite::Connection::open(path).unwrap());
            db.create_tables().unwrap();
            db
        };
        for compressed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db_path = dir.path().join("usage.db");
            let db = open_db(&db_path);
            let root = dir.path().join("sessions");
            // Match the separators produced by read_dir, including in Windows cursor keys.
            let path = root
                .join("project")
                .join("session-test")
                .join(if compressed {
                    "session.v4.jsonl.zstd"
                } else {
                    "session.v4.jsonl"
                });
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let encode = |events: &[Value]| {
                if compressed {
                    frame(events)
                } else {
                    events
                        .iter()
                        .map(|event| format!("{event}\n"))
                        .collect::<String>()
                        .into_bytes()
                }
            };
            let start = 1_700_000_000_000;
            fs::write(&path, encode(&[header(), step_start(1, 1, start)])).unwrap();
            let initial = sync_dsh_usage_from(&db, &root).unwrap();
            assert!(initial.errors.is_empty(), "{:?}", initial.errors);
            assert_eq!(initial.files_scanned, 1);
            assert_eq!(initial.imported, 0);
            assert_eq!(
                cursor_byte_offset(&db, &path),
                Some(fs::metadata(&path).unwrap().len() as i64)
            );
            drop(db);
            let db = open_db(&db_path);
            let message = assistant_message(
                1,
                1,
                "split",
                start + 3000,
                "test-model",
                10,
                5,
                0,
                start + 200,
            );
            fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap()
                .write_all(&encode(&[message]))
                .unwrap();
            let result = sync_dsh_usage_from(&db, &root).unwrap();
            assert_eq!(result.imported, 1);
            assert_eq!(result.skipped, 0);
            let conn = db.conn.lock().unwrap();
            let timings: (i64, Option<i64>) = conn
                .query_row(
                    "SELECT latency_ms, first_token_ms FROM proxy_request_logs",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(timings, (3000, Some(200)));
        }
    }

    /// 追加一条之后只读追加的那一段：把去重账本清空再同步，仍然只导入 1 条。
    /// （整份重读的话，账本一空就会把历史那几条再导一遍。）
    #[test]
    fn dsh_usage_resumes_from_the_cursor_instead_of_rescanning() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("--proj--")
            .join("session-test")
            .join("session.v4.jsonl.zstd");
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let mut bytes = frame(&[
            header(),
            step_start(1, 1, 1_700_000_000_000),
            assistant_message(
                1,
                1,
                "m1",
                1_700_000_003_000,
                "deepseek-flash",
                100,
                50,
                900,
                1_700_000_000_200,
            ),
        ]);
        fs::write(&path, &bytes).unwrap();
        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 1);
        assert_eq!(
            cursor_byte_offset(&db, &path),
            Some(bytes.len() as i64),
            "同步完整帧后游标应当停在文件末尾"
        );

        // 追加一帧，并把去重账本清空：只有真正只读增量时才仍然只导 1 条
        bytes.extend_from_slice(&frame(&[assistant_message(
            1,
            2,
            "m2",
            1_700_000_012_500,
            "deepseek-flash",
            20,
            10,
            1_000,
            1_700_000_010_300,
        )]));
        fs::write(&path, &bytes).unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM session_usage_dedup", [])
            .unwrap();

        let second = sync_dsh_usage_from(&db, dir.path()).unwrap();
        assert_eq!(second.imported, 1, "只应导入追加的那一条");
        assert_eq!(row_count(&db), 2);
        assert_eq!(
            cursor_byte_offset(&db, &path),
            Some(bytes.len() as i64),
            "游标应当推进到新的文件末尾"
        );
    }

    /// 末尾写了一半的帧不能让游标越过它，否则那一帧永远不会被读。
    #[test]
    fn dsh_usage_cursor_stops_before_a_torn_tail_frame() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("--proj--")
            .join("session-test")
            .join("session.v4.jsonl.zstd");
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let complete = frame(&[
            header(),
            step_start(1, 1, 1_700_000_000_000),
            assistant_message(
                1,
                1,
                "m1",
                1_700_000_003_000,
                "deepseek-flash",
                100,
                50,
                900,
                1_700_000_000_200,
            ),
        ]);
        let pending = frame(&[assistant_message(
            1,
            2,
            "m2",
            1_700_000_012_500,
            "deepseek-flash",
            20,
            10,
            1_000,
            1_700_000_010_300,
        )]);
        let mut bytes = complete.clone();
        bytes.extend_from_slice(&pending[..pending.len() / 2]);
        fs::write(&path, &bytes).unwrap();

        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 1);
        assert_eq!(
            cursor_byte_offset(&db, &path),
            Some(complete.len() as i64),
            "游标必须停在完整帧的末尾"
        );

        // 半帧写完后接着读，导入新的一条
        bytes.extend_from_slice(&pending[pending.len() / 2..]);
        fs::write(&path, &bytes).unwrap();
        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 1);
        assert_eq!(row_count(&db), 2);
    }

    /// 日志被重写（变短）时从头重扫，且不会把已经入过库的请求再导一遍。
    #[test]
    fn dsh_usage_rescans_a_truncated_log_without_duplicates() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("--proj--")
            .join("session-test")
            .join("session.v4.jsonl");
        let header_event = header();
        write_lines(
            &path,
            &[
                header_event.clone(),
                step_start(1, 1, 1_700_000_000_000),
                assistant_message(
                    1,
                    1,
                    "m1",
                    1_700_000_003_000,
                    "deepseek-flash",
                    100,
                    50,
                    900,
                    1_700_000_000_200,
                ),
                step_start(1, 2, 1_700_000_010_000),
                assistant_message(
                    1,
                    2,
                    "m2",
                    1_700_000_012_500,
                    "deepseek-flash",
                    20,
                    10,
                    1_000,
                    1_700_000_010_300,
                ),
            ],
        );
        assert_eq!(sync_dsh_usage_from(&db, dir.path()).unwrap().imported, 2);

        // 用户把日志重写成更短的一份：保留 m1，去掉 m2
        write_lines(
            &path,
            &[
                header_event,
                step_start(1, 1, 1_700_000_000_000),
                assistant_message(
                    1,
                    1,
                    "m1",
                    1_700_000_003_000,
                    "deepseek-flash",
                    100,
                    50,
                    900,
                    1_700_000_000_200,
                ),
            ],
        );
        let rewritten = sync_dsh_usage_from(&db, dir.path()).unwrap();
        assert_eq!(rewritten.imported, 0, "重写后不该重复导入");
        assert_eq!(rewritten.skipped, 1);
        assert_eq!(row_count(&db), 2);
    }

    #[test]
    fn dsh_usage_reports_missing_session_root_as_empty() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        let result = sync_dsh_usage_from(&db, &missing).unwrap();
        assert_eq!(result.files_scanned, 0);
        assert_eq!(result.imported, 0);
        assert!(result.errors.is_empty());
    }

    #[test]
    fn dsh_usage_counts_a_forked_message_only_once() {
        let db = Database::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let parent = dir
            .path()
            .join("--proj--")
            .join("session-parent")
            .join("session.v4.jsonl");
        write_lines(
            &parent,
            &[
                header(),
                step_start(1, 1, 1_700_000_000_000),
                assistant_message(
                    1,
                    1,
                    "m1",
                    1_700_000_003_000,
                    "deepseek-flash",
                    100,
                    50,
                    900,
                    1_700_000_000_200,
                ),
            ],
        );

        // 分叉会话：父会话的前缀被原样抄进新日志（header.seedLength），m1 因此出现两次。
        let forked = dir
            .path()
            .join("--proj--")
            .join("session-fork")
            .join("session.v4.jsonl");
        let mut seed_header = header();
        seed_header["seedLength"] = json!(3);
        write_lines(
            &forked,
            &[
                seed_header,
                step_start(1, 1, 1_700_000_000_000),
                assistant_message(
                    1,
                    1,
                    "m1",
                    1_700_000_003_000,
                    "deepseek-flash",
                    100,
                    50,
                    900,
                    1_700_000_000_200,
                ),
                step_start(1, 2, 1_700_000_010_000),
                assistant_message(
                    1,
                    2,
                    "m2",
                    1_700_000_012_500,
                    "deepseek-flash",
                    20,
                    10,
                    1_000,
                    1_700_000_010_300,
                ),
            ],
        );

        let result = sync_dsh_usage_from(&db, dir.path()).unwrap();
        assert_eq!(result.imported, 2);
        assert_eq!(result.skipped, 1);
        assert_eq!(row_count(&db), 2);
    }

    #[test]
    #[serial]
    fn dsh_usage_reads_session_root_from_env_override() {
        let dir = tempfile::tempdir().unwrap();
        let previous = std::env::var_os("DSH_HOME");
        set_dsh_home(Some(dir.path().as_os_str()));
        assert_eq!(dsh_sessions_root(), dir.path().join("sessions"));
        set_dsh_home(previous.as_deref());
    }

    /// 单元测试并行跑，只在本测试内部改这个变量，并在结束时还原。
    fn set_dsh_home(value: Option<&std::ffi::OsStr>) {
        match value {
            Some(value) => std::env::set_var("DSH_HOME", value),
            None => std::env::remove_var("DSH_HOME"),
        }
    }
}
