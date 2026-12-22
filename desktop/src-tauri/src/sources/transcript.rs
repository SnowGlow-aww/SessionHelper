//! 读取各工具的记录文件：可能有数百 MB，只读开头与末尾；末行可能只写到一半。

use serde_json::{Map, Value};
use std::path::Path;

/// 末尾至多 bytes 字节之内的完整各行，按先后次序；不是 JSON 对象的行略去。文件读不到时为 `None`
pub fn tail(_path: &Path, _bytes: u64) -> Option<Vec<Map<String, Value>>> {
    None
}

/// 开头至多 bytes 字节之内的完整各行
pub fn head(_path: &Path, _bytes: u64) -> Option<Vec<Map<String, Value>>> {
    None
}
