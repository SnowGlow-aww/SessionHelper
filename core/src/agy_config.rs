//! 移植自 cc-switch（MIT）的 src-tauri/src/agy_config.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

use crate::config::{cc_switch_dir, get_home_dir};

/// `~/.gemini/antigravity-cli`
pub fn agy_dir() -> PathBuf {
    get_home_dir().join(".gemini").join("antigravity-cli")
}

/// cc-switch 为 Key 模式供应商建的私有 `--gemini_dir` 的上级目录，会话也在里面。
pub fn key_profiles_root() -> PathBuf {
    cc_switch_dir().join("agy")
}
