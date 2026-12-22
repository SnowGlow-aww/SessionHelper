//! 移植自 cc-switch（MIT）的 src-tauri/src/codex_config.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

use crate::config::get_home_dir;

/// 获取 Codex 配置目录路径
pub fn get_codex_config_dir() -> PathBuf {
    get_home_dir().join(".codex")
}
