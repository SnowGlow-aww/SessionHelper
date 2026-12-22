//! 移植自 cc-switch（MIT）的 src-tauri/src/grok_config.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

use crate::config::get_home_dir;

/// Grok Build 配置目录（`~/.grok`）
pub fn get_grok_config_dir() -> PathBuf {
    get_home_dir().join(".grok")
}
