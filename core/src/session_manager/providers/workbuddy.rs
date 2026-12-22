//! 移植自 cc-switch（MIT）的 src-tauri/src/session_manager/providers/workbuddy.rs，只保留用量统计用到的部分。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn projects_dir() -> PathBuf {
    crate::workbuddy_config::data_dir().join("projects")
}

fn projects_dirs() -> Vec<PathBuf> {
    crate::workbuddy_config::all_existing_data_dirs()
        .into_iter()
        .map(|dir| dir.join("projects"))
        .collect()
}

pub(crate) fn session_roots() -> Vec<PathBuf> {
    let dirs = projects_dirs();
    if dirs.is_empty() {
        vec![projects_dir()]
    } else {
        dirs
    }
}

/// 每个项目目录下的顶层 `*.jsonl`（子目录里的子代理记录不是独立会话）。
fn session_files(projects: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(projects) = fs::read_dir(projects) else {
        return files;
    };
    for project in projects.flatten() {
        let Ok(entries) = fs::read_dir(project.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") {
                files.push(path);
            }
        }
    }
    files
}

/// 导入用量要读的文件：顶层会话文件，加上 `<sessionId>/subagents/*.jsonl`。
/// 子代理不是独立会话，但它的请求算在父会话头上；返回 `(文件, 父会话 ID)`，
/// 顶层文件的父会话 ID 为 `None`（用记录里的 `sessionId`）。
pub(crate) fn usage_files(projects: &Path) -> Vec<(PathBuf, Option<String>)> {
    let mut files: Vec<_> = session_files(projects)
        .into_iter()
        .map(|path| (path, None))
        .collect();
    let Ok(projects) = fs::read_dir(projects) else {
        return files;
    };
    for project in projects.flatten() {
        let Ok(sessions) = fs::read_dir(project.path()) else {
            continue;
        };
        for session in sessions.flatten() {
            let session_dir = session.path();
            let Some(parent_id) = session_dir
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let Ok(entries) = fs::read_dir(session_dir.join("subagents")) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("jsonl")
                {
                    files.push((path, Some(parent_id.clone())));
                }
            }
        }
    }
    files
}

fn kind(record: &Value) -> &str {
    record.get("type").and_then(Value::as_str).unwrap_or("")
}

fn role(record: &Value) -> &str {
    record.get("role").and_then(Value::as_str).unwrap_or("")
}

/// assistant 消息的用量口径，供用量导入使用。
///
/// `prompt_tokens` 是 OpenAI 口径（已含缓存命中：`prompt_cache_hit_tokens +
/// prompt_cache_miss_tokens == prompt_tokens`），`completion_tokens` 已含思考 token。
/// 这里拆成「新输入 / 缓存读 / 缓存写 / 输出」，新输入不含缓存。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    pub model: Option<String>,
    pub fresh_input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
}

impl Usage {
    pub(crate) fn is_empty(&self) -> bool {
        self.fresh_input == 0 && self.output == 0 && self.cache_read == 0 && self.cache_write == 0
    }
}

fn count(value: Option<&Value>, key: &str) -> u64 {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// 自定义模型在 `requestModelId` 里记成 `custom-local:<id>`；去掉前缀，
/// 让用量里的模型和价格表、用户配置的模型 ID 对得上。
fn strip_custom_prefix(model: &str) -> &str {
    match model.split_once(':') {
        Some((prefix, id)) if prefix.starts_with("custom-") && !id.trim().is_empty() => id.trim(),
        _ => model,
    }
}

/// 从模型产出的事件里取用量；没有任何用量字段时返回 `None`。
///
/// 一次请求的 `rawUsage` 记在这次请求的最后一个事件上：只回文本时是 assistant
/// `message`，调用工具时是最后一个 `function_call`（实际日志里大部分 token 在这里），
/// 所以只要带 `rawUsage` 就算，不看事件类型。
pub(crate) fn assistant_usage(record: &Value) -> Option<Usage> {
    if role(record) == "user" {
        return None;
    }
    let data = record.get("providerData");
    let model = data
        .and_then(|data| data.get("model").or_else(|| data.get("requestModelId")))
        .and_then(Value::as_str)
        .map(|model| strip_custom_prefix(model.trim()))
        .filter(|model| !model.is_empty())
        .map(str::to_string);
    let raw = data.and_then(|data| data.get("rawUsage"));
    if raw.is_some_and(Value::is_object) {
        let details = raw.and_then(|raw| raw.get("prompt_tokens_details"));
        let cache_read = [
            count(raw, "prompt_cache_hit_tokens"),
            count(raw, "cache_read_input_tokens"),
            count(raw, "cached_tokens"),
            count(details, "cached_tokens"),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        let cache_write =
            count(raw, "cache_creation_input_tokens").max(count(raw, "prompt_cache_write_tokens"));
        let reasoning = count(raw, "completion_thinking_tokens").max(count(
            raw.and_then(|raw| raw.get("completion_tokens_details")),
            "reasoning_tokens",
        ));
        return Some(Usage {
            model,
            fresh_input: count(raw, "prompt_tokens")
                .saturating_sub(cache_read)
                .saturating_sub(cache_write),
            output: count(raw, "completion_tokens"),
            cache_read,
            cache_write,
            reasoning,
        });
    }
    // 没有 rawUsage 时退回 agents SDK 的 usage（同样是含缓存的输入），只认 assistant 消息。
    if kind(record) != "message" || role(record) != "assistant" {
        return None;
    }
    let usage = data.and_then(|data| data.get("usage"))?;
    let cache_read = usage
        .get("inputTokensDetails")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|detail| count(Some(detail), "cached_tokens"))
        .sum::<u64>();
    let reasoning = usage
        .get("outputTokensDetails")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|detail| count(Some(detail), "reasoning_tokens"))
        .sum::<u64>();
    Some(Usage {
        model,
        fresh_input: count(Some(usage), "inputTokens").saturating_sub(cache_read),
        output: count(Some(usage), "outputTokens"),
        cache_read,
        cache_write: 0,
        reasoning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbuddy_usage_falls_back_to_sdk_usage() {
        let record: Value = serde_json::json!({
            "type": "message", "role": "assistant",
            "providerData": {"model": "m", "usage": {
                "inputTokens": 900, "outputTokens": 40,
                "inputTokensDetails": [{"cached_tokens": 100}],
                "outputTokensDetails": [{"reasoning_tokens": 7}]
            }}
        });
        let usage = assistant_usage(&record).unwrap();
        assert_eq!(
            usage,
            Usage {
                model: Some("m".into()),
                fresh_input: 800,
                output: 40,
                cache_read: 100,
                cache_write: 0,
                reasoning: 7,
            }
        );
        let user = serde_json::json!({"type": "message", "role": "user"});
        assert!(assistant_usage(&user).is_none());
        // SDK usage 只认 assistant 消息。
        let call =
            serde_json::json!({"type": "function_call", "providerData": record["providerData"]});
        assert!(assistant_usage(&call).is_none());
    }

    #[test]
    fn workbuddy_usage_reads_raw_usage_on_function_calls() {
        let record = serde_json::json!({
            "type": "function_call", "name": "Read", "callId": "c1",
            "providerData": {"model": "hy4-preview", "messageId": "m1", "rawUsage": {
                "prompt_tokens": 32302, "completion_tokens": 505,
                "prompt_cache_hit_tokens": 11968, "prompt_cache_miss_tokens": 20334
            }}
        });
        let usage = assistant_usage(&record).unwrap();
        assert_eq!(
            (usage.fresh_input, usage.cache_read, usage.output),
            (20334, 11968, 505)
        );
        let bare = serde_json::json!({"type": "function_call", "providerData": {"model": "m"}});
        assert!(assistant_usage(&bare).is_none());
    }

    #[test]
    fn workbuddy_usage_files_include_subagents_under_their_parent() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("Users-me-proj");
        let subagents = project.join("parent-1").join("subagents");
        fs::create_dir_all(subagents.join("agent-a")).unwrap();
        fs::write(project.join("parent-1.jsonl"), "").unwrap();
        fs::write(subagents.join("agent-a.jsonl"), "").unwrap();
        fs::write(subagents.join("agent-a").join("note.txt"), "").unwrap();

        let mut files = usage_files(dir.path());
        files.sort();
        assert_eq!(
            files,
            vec![
                (
                    subagents.join("agent-a.jsonl"),
                    Some("parent-1".to_string())
                ),
                (project.join("parent-1.jsonl"), None),
            ]
        );
        // 会话列表仍只有父会话。
        assert_eq!(
            session_files(dir.path()),
            vec![project.join("parent-1.jsonl")]
        );
    }

    #[test]
    fn workbuddy_usage_drops_the_custom_model_prefix() {
        let record = serde_json::json!({
            "type": "message", "role": "assistant",
            "providerData": {"requestModelId": "custom-local:deepseek-flash", "rawUsage": {"prompt_tokens": 10, "completion_tokens": 2}}
        });
        assert_eq!(
            assistant_usage(&record)
                .and_then(|usage| usage.model)
                .as_deref(),
            Some("deepseek-flash")
        );
        assert_eq!(strip_custom_prefix("glm-5"), "glm-5");
    }
}
