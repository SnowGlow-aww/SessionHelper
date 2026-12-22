//! 移植自 cc-switch（MIT）的 src-tauri/src/session_manager/providers/gemini.rs，只保留用量统计用到的部分。

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

/// 会话文件：旧版 `.json`，或新版 Gemini CLI 写的 `.jsonl`。旧文件被 resume 迁移后
/// 会留下同名 `.json`，此时只认 `.jsonl`，避免同一会话列两次。
pub(crate) fn is_session_file(path: &Path) -> bool {
    match path.extension().and_then(|e| e.to_str()) {
        Some("jsonl") => true,
        Some("json") => !path.with_extension("jsonl").exists(),
        _ => false,
    }
}

/// 把会话文件还原成旧版单个 JSON 对象的形状 `{sessionId, ..., messages: [...]}`。
///
/// 旧版 `.json` 整个文件就是这个对象，原样返回。新版 `.jsonl` 按 Gemini CLI 的
/// `loadConversationRecord` 回放：带 `sessionId` 的行是元数据；带 `id` 的行是消息，
/// 同 id 后写覆盖先写（位置不变）；`{"$set": {...}}` 合并元数据，带 `messages` 时整体
/// 替换消息；`{"$rewindTo": id}` 删掉该条及之后的消息，找不到 id 时清空。
pub(crate) fn parse_session_document(data: &str) -> Option<Value> {
    // 只有元数据一行的 `.jsonl` 也能整体解析成对象，补上空的 messages
    if let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(data) {
        map.entry("messages")
            .or_insert_with(|| Value::Array(Vec::new()));
        return Some(Value::Object(map));
    }

    let mut metadata = serde_json::Map::new();
    let mut log = MessageLog::default();
    let mut seen_record = false;

    for line in data.lines() {
        let Ok(Value::Object(mut record)) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        seen_record = true;
        if let Some(id) = record.get("$rewindTo").and_then(Value::as_str) {
            log.rewind_to(id);
        } else if record.get("id").is_some_and(Value::is_string) {
            log.upsert(Value::Object(record));
        } else if let Some(Value::Object(mut set)) = record.remove("$set") {
            if let Some(Value::Array(list)) = set.remove("messages") {
                log.reset(list);
            }
            metadata.extend(set);
        } else if record.get("sessionId").is_some_and(Value::is_string) {
            if let Some(Value::Array(list)) = record.remove("messages") {
                for msg in list {
                    log.upsert(msg);
                }
            }
            metadata.extend(record);
        }
    }

    if !seen_record {
        return None;
    }
    metadata.insert("messages".to_string(), Value::Array(log.messages));
    Some(Value::Object(metadata))
}

/// JSONL 回放中的消息表：同 id 原位覆盖、保持首次出现的顺序（同上游的 JS `Map`），
/// 按 id 建索引，整体回放是线性的。
#[derive(Default)]
struct MessageLog {
    messages: Vec<Value>,
    index: HashMap<String, usize>,
}

impl MessageLog {
    /// 没有字符串 `id` 的不是消息，忽略
    fn upsert(&mut self, msg: Value) {
        let Some(id) = msg.get("id").and_then(Value::as_str).map(str::to_string) else {
            return;
        };
        match self.index.get(&id) {
            Some(&i) => self.messages[i] = msg,
            None => {
                self.index.insert(id, self.messages.len());
                self.messages.push(msg);
            }
        }
    }

    /// 删掉该条及之后的消息；找不到 id 时清空
    fn rewind_to(&mut self, id: &str) {
        let len = self.index.get(id).copied().unwrap_or(0);
        self.messages.truncate(len);
        self.index.retain(|_, i| *i < len);
    }

    /// `$set.messages` 检查点：整体替换
    fn reset(&mut self, list: Vec<Value>) {
        self.messages.clear();
        self.index.clear();
        for msg in list {
            self.upsert(msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #7861：新版 Gemini CLI 写 `.jsonl`，按记录回放成消息列表
    #[test]
    fn jsonl_session_replays_updates_set_and_rewind() {
        let user = |id: &str, text: &str| {
            serde_json::json!({"id": id, "timestamp": "2026-10-04T10:00:00Z", "type": "user",
                               "content": [{"text": text}]})
        };
        let gemini = |id: &str, text: &str| {
            serde_json::json!({"id": id, "timestamp": "2026-10-04T10:00:01Z", "type": "gemini",
                               "content": text})
        };
        let lines: String = [
            serde_json::json!({"sessionId": "sess-1", "projectHash": "h",
                               "startTime": "2026-10-04T10:00:00Z",
                               "lastUpdated": "2026-10-04T10:00:00Z"}),
            user("u1", "first question"),
            gemini("g1", "draft"),
            // 同 id 再写一次：原位替换
            gemini("g1", "answer one"),
            user("u2", "dropped"),
            gemini("g2", "dropped too"),
            serde_json::json!({"$rewindTo": "u2"}),
            user("u3", "second question"),
            serde_json::json!({"$set": {"lastUpdated": "2026-10-04T11:00:00Z"}}),
        ]
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();

        let doc = parse_session_document(&lines).expect("doc");
        let messages: Vec<_> = doc["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["id"].as_str().unwrap(), m["content"].clone()))
            .collect();
        assert_eq!(
            messages,
            [
                ("u1", serde_json::json!([{"text": "first question"}])),
                ("g1", serde_json::json!("answer one")),
                ("u3", serde_json::json!([{"text": "second question"}])),
            ]
        );
        assert_eq!(doc["sessionId"], "sess-1");
        assert_eq!(doc["lastUpdated"], "2026-10-04T11:00:00Z");

        // `$set.messages` 是检查点：整体替换消息
        let doc = parse_session_document(
            &[
                serde_json::json!({"sessionId": "s", "projectHash": "h"}),
                user("a", "old"),
                serde_json::json!({"$set": {"messages": [user("b", "new")]}}),
            ]
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>(),
        )
        .expect("doc");
        assert_eq!(doc["messages"].as_array().map(Vec::len), Some(1));
        assert_eq!(doc["messages"][0]["id"], "b");
    }

    #[test]
    fn migrated_legacy_json_is_hidden() {
        let temp = tempfile::tempdir().expect("tempdir");
        let legacy = temp.path().join("session-x.json");
        let migrated = temp.path().join("session-x.jsonl");
        let only_legacy = temp.path().join("session-y.json");
        for path in [&legacy, &migrated, &only_legacy] {
            std::fs::write(path, "{}").expect("write");
        }
        assert!(!is_session_file(&legacy));
        assert!(is_session_file(&migrated));
        assert!(is_session_file(&only_legacy));
    }
}
