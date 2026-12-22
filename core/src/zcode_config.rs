//! 移植自 cc-switch（MIT）的 src-tauri/src/zcode_config.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

use crate::config::get_home_dir;

/// ZCode 配置根目录（`~/.zcode`）
pub fn get_zcode_dir() -> PathBuf {
    get_home_dir().join(".zcode")
}

/// Usage 数据库路径：`~/.zcode/cli/db/db.sqlite`
pub fn get_zcode_usage_db_path() -> PathBuf {
    get_zcode_dir().join("cli").join("db").join("db.sqlite")
}
