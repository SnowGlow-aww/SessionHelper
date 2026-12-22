//! 移植自 cc-switch（MIT）的 src-tauri/src/session_manager/providers/utils.rs，只保留用量统计用到的部分。

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use chrono::{DateTime, FixedOffset};
use serde_json::Value;

/// 读目录时遇到的错误只记日志：用量导入没有“清理已删除会话”这一步，不需要知道扫描是否完整。
#[derive(Default)]
pub(crate) struct ScanStatus;

impl ScanStatus {
    pub fn record<T, E: std::fmt::Display>(&mut self, result: Result<T, E>) -> Option<T> {
        result
            .map_err(|error| log::debug!("Session scan incomplete: {error}"))
            .ok()
    }

    pub fn entries(&mut self, path: &Path) -> Vec<std::fs::DirEntry> {
        let entries = match std::fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => {
                self.record::<(), _>(Err(error));
                return Vec::new();
            }
        };
        entries.filter_map(|entry| self.record(entry)).collect()
    }
}

pub fn parse_timestamp_to_ms(value: &Value) -> Option<i64> {
    // Integer: milliseconds (>1e12) or seconds
    if let Some(n) = value.as_i64() {
        return Some(if n > 1_000_000_000_000 { n } else { n * 1000 });
    }
    if let Some(n) = value.as_f64() {
        let n = n as i64;
        return Some(if n > 1_000_000_000_000 { n } else { n * 1000 });
    }
    // RFC3339 string
    let raw = value.as_str()?;
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt: DateTime<FixedOffset>| dt.timestamp_millis())
}

/// 逐行读取 JSONL，跳过空行和无法解析的行。复用同一块缓冲区，不做 UTF-8 校验
/// （交给 `serde_json::from_slice`），所以比 `BufRead::lines()` 少一次分配和一次校验。
/// 回调返回 `Err` 时立即停止并向上传递。
pub fn for_each_jsonl_value(
    path: &Path,
    mut f: impl FnMut(Value) -> Result<(), String>,
) -> Result<(), String> {
    let file = File::open(path).map_err(|e| format!("Failed to open session file: {e}"))?;
    let mut reader = BufReader::new(file);
    let mut line = Vec::with_capacity(64 * 1024);
    loop {
        line.clear();
        let read = reader
            .read_until(b'\n', &mut line)
            .map_err(|e| format!("Failed to read session file: {e}"))?;
        if read == 0 {
            return Ok(());
        }
        if let Ok(value) = serde_json::from_slice::<Value>(line.trim_ascii()) {
            f(value)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_timestamp_to_ms_supports_integers_and_rfc3339() {
        assert_eq!(
            parse_timestamp_to_ms(&json!(1_771_061_953_033_i64)),
            Some(1_771_061_953_033)
        );
        assert_eq!(
            parse_timestamp_to_ms(&json!(1_771_061_953_i64)),
            Some(1_771_061_953_000)
        );
        assert_eq!(
            parse_timestamp_to_ms(&json!("1970-01-01T00:00:01Z")),
            Some(1_000)
        );
    }
}
