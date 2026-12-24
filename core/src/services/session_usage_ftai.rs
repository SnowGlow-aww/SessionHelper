//! FtAi 会话日志用量导入。续读、去重、计价与入库见 `session_usage_dsh_like`。
//!
//! 每个会话写成 `$FTAI_HOST_HOME/sessions/<项目目录>/<会话目录>/session.v4.jsonl.zstd`。一次模型调用的用量挂在
//! `assistant/message` 上，压缩上下文另发的请求挂在 `compaction/summary` 上：
//!
//! ```json
//! {"type":"assistant/message","time":1792746605000,"data":{
//!   "turn":1,"step":1,
//!   "message":{"id":"...","source":{"kind":"model","provider":"custom-1","model":"vendor/model-a"}},
//!   "usage":{"inputTokens":1200,"outputTokens":80,"cacheReadTokens":8000,"totalTokens":9280},
//!   "stream":[]}}
//! ```
//!
//! `stream` 几乎总是空的，因此没有首字时间。effort 不在其中，而在此前最近的 `request/header` 上，为实际发出的值，
//! 只在请求头有变化时才写。压缩用的是模型默认的 effort，日志中没有写明，因此留空。
//! `inputTokens` 只算没有命中、也没有写进缓存的部分，`totalTokens` 为四项之和；没有用到缓存时不写相应的项。

use crate::database::Database;
use crate::error::AppError;
use crate::ftai_config;
use crate::proxy::usage::parser::TokenUsage;
use crate::services::{
    session_usage::{SessionSyncResult, SyncCursors},
    session_usage_dsh_like::{
        self, first_output_time, step, text, tokens, Call, Entry, Provider, Source,
    },
};
use serde_json::Value;

/// 服务商由用户自行添加，日志中只有编号，因此合并为一个占位供应商
const SESSION: Provider = Provider {
    id: "_ftai_session",
    kind: "ftai_session",
};

const SOURCE: Source = Source {
    app: "ftai",
    data_source: "ftai_session",
    name: "FtAi",
    versions: ftai_config::VERSIONS,
    translate,
    pricing_model,
};

/// 扫描并导入 FtAi 会话用量。开发版的数据在别处，不计入
pub(crate) fn sync_ftai_usage(
    db: &Database,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    session_usage_dsh_like::sync(
        db,
        &ftai_config::data_dir().join("sessions"),
        cursors,
        &SOURCE,
    )
}

fn translate(row: &Value) -> Option<Entry<'_>> {
    let data = row.get("data")?;
    match row.get("type")?.as_str()? {
        "step/start" => Some(Entry::Started(step(data))),
        "request/header" => Some(Entry::Effort(
            data.pointer("/header/config")
                .and_then(|config| text(config, "reasoningEffort")),
        )),
        "assistant/message" => {
            let message = data.get("message");
            Some(Entry::Reply {
                step: step(data),
                id: message.and_then(|message| text(message, "id")),
                first_output: first_output_time(data.get("stream")),
                call: Call {
                    model: message
                        .and_then(|message| message.get("source"))
                        .and_then(|source| text(source, "model")),
                    provider: SESSION,
                    usage: usage(data)?,
                },
            })
        }
        "compaction/summary" => Some(Entry::Compaction {
            id: text(data, "compactionId")?,
            call: Call {
                model: text(data, "model"),
                provider: SESSION,
                usage: usage(data)?,
            },
        }),
        _ => None,
    }
}

/// 不论原样能否查到定价，都略去路由：同一个模型经不同的路由使用，仍合为一项
fn pricing_model(_: &rusqlite::Connection, model: &str) -> Option<String> {
    let bare = ftai_config::bare_model(model);
    (bare != model).then(|| bare.to_owned())
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::session_usage::load_sync_cursors;
    use std::{fs, path::Path};

    /// 与读取状态的测试共用，见 `live::ftai`
    const SAMPLE: &str = include_str!("../../tests/fixtures/sessions/ftai.v4.jsonl");

    fn write(root: &Path, session: &str, name: &str) {
        write_lines(root, session, name, &SAMPLE.lines().collect::<Vec<_>>());
    }

    fn write_lines(root: &Path, session: &str, name: &str, lines: &[&str]) {
        let folder = root.join("--work--").join(session);
        fs::create_dir_all(&folder).unwrap();
        // 每批一帧
        let frames = lines.chunks(5).flat_map(|batch| {
            zstd::stream::encode_all((batch.join("\n") + "\n").as_bytes(), 3).unwrap()
        });
        fs::write(folder.join(name), frames.collect::<Vec<u8>>()).unwrap();
    }

    fn import(db: &Database, root: &Path) -> SessionSyncResult {
        let cursors = load_sync_cursors(db).unwrap();
        session_usage_dsh_like::sync(db, root, &cursors, &SOURCE).unwrap()
    }

    /// 各请求的编号与 effort
    fn efforts(db: &Database) -> Vec<(String, Option<String>)> {
        let conn = db.conn.lock().unwrap();
        let mut query = conn
            .prepare(
                "SELECT request_id, reasoning_effort FROM proxy_request_logs ORDER BY created_at",
            )
            .unwrap();
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
        rows.unwrap().collect::<Result<_, _>>().unwrap()
    }

    /// 请求头只在有变化时才写，因此不论分几次读完，都须记得此前的
    #[test]
    fn effort_is_the_one_in_the_latest_header() {
        let mut lines: Vec<&str> = SAMPLE.lines().collect();
        lines.extend([
            r#"{"type":"request/header","time":1792746640000,"data":{"header":{"config":{"model":"vendor/model-c"}}}}"#,
            r#"{"type":"assistant/message","time":1792746641000,"data":{"turn":2,"step":1,"message":{"id":"m-4","source":{"model":"vendor/model-c"}},"usage":{"inputTokens":1}}}"#,
        ]);
        let expected = [
            ("ftai:m-1", Some("high")),
            ("ftai:m-2", Some("xhigh")),
            ("ftai:m-3", Some("medium")),
            ("ftai:compaction:k-1", None),
            ("ftai:m-4", None),
        ]
        .map(|(id, effort)| (id.to_owned(), effort.map(str::to_owned)));
        for split in 1..=lines.len() {
            let db = Database::memory().unwrap();
            let place = tempfile::tempdir().unwrap();
            for part in [&lines[..split], &lines[..]] {
                write_lines(place.path(), "session-a", "session.v4.jsonl.zstd", part);
                let result = import(&db, place.path());
                assert!(result.errors.is_empty(), "{:?}", result.errors);
            }
            assert_eq!(efforts(&db), expected, "先读 {split} 行");
        }
    }

    #[test]
    fn imports_the_sample_once() {
        let db = Database::memory().unwrap();
        let place = tempfile::tempdir().unwrap();
        write(place.path(), "session-a", "session.v4.jsonl.zstd");
        let first = import(&db, place.path());
        assert_eq!(
            (first.imported, first.skipped, first.errors.len()),
            (4, 0, 0)
        );

        type Row = (String, String, [i64; 6], Option<i64>);
        let rows: Vec<Row> = {
            let conn = db.conn.lock().unwrap();
            let mut query = conn
                .prepare(
                    "SELECT request_id, model || ' ' || pricing_model, input_tokens, output_tokens, cache_read_tokens,
                            cache_creation_tokens, latency_ms, created_at, first_token_ms
                     FROM proxy_request_logs
                     WHERE app_type = 'ftai' AND provider_id = '_ftai_session'
                       AND data_source = 'ftai_session' AND session_id = 'session-a'
                     ORDER BY created_at",
                )
                .unwrap();
            let rows = query.query_map([], |row| {
                let mut numbers = [0; 6];
                for (at, number) in numbers.iter_mut().enumerate() {
                    *number = row.get(at + 2)?;
                }
                Ok((row.get(0)?, row.get(1)?, numbers, row.get(8)?))
            });
            rows.unwrap().collect::<Result<_, _>>().unwrap()
        };
        let start = 1_792_746_600;
        // 日志中的原文，与计价、分组所用的名称
        let row = |id: &str, route: &str, model: &str, numbers| {
            (
                format!("ftai:{id}"),
                format!("{route}/{model} {model}"),
                numbers,
                None,
            )
        };
        assert_eq!(
            rows,
            [
                row(
                    "m-1",
                    "vendor",
                    "model-a",
                    [1200, 80, 8000, 0, 3000, start + 5]
                ),
                row(
                    "m-2",
                    "other/vendor",
                    "model-a",
                    [300, 40, 9200, 100, 2480, start + 12]
                ),
                row(
                    "m-3",
                    "vendor",
                    "model-b",
                    [500, 60, 0, 0, 1980, start + 22]
                ),
                row(
                    "compaction:k-1",
                    "vendor",
                    "model-b",
                    [900, 70, 0, 0, 0, start + 34]
                ),
            ]
        );

        // 没有变化的不再读取；分叉的会话抄走同一段日志，不重复计入
        assert_eq!(import(&db, place.path()).files_scanned, 0);
        write(place.path(), "session-fork", "session.v4.jsonl.zstd");
        let fork = import(&db, place.path());
        assert_eq!((fork.imported, fork.skipped), (0, 4));
    }

    /// 入库后不会重导，记错便无法更正，因此含义不明的一律不导入
    #[test]
    fn a_newer_format_is_reported_and_not_imported() {
        let db = Database::memory().unwrap();
        let place = tempfile::tempdir().unwrap();
        write(place.path(), "session-a", "session.v5.jsonl.zstd");
        write(place.path(), "session-b", "session.v5.jsonl.zstd");
        let result = import(&db, place.path());
        assert_eq!((result.imported, result.files_scanned), (0, 0));
        assert_eq!(
            result.errors.len(),
            1,
            "多个会话只提示一次：{:?}",
            result.errors
        );
        assert!(result.errors[0].contains("v5"), "{:?}", result.errors);
        // 更新格式后仍留在原处的旧文件照常导入
        write(place.path(), "session-a", "session.v4.jsonl.zstd");
        assert_eq!(import(&db, place.path()).imported, 4);
    }
}
