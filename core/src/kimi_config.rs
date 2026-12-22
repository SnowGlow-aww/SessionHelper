//! 移植自 cc-switch（MIT）的 src-tauri/src/kimi_config.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

use crate::config::get_home_dir;

/// Kimi Code 数据目录：先看 `KIMI_CODE_HOME`，默认 `~/.kimi-code`
pub(crate) fn data_dir() -> PathBuf {
    std::env::var_os("KIMI_CODE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| get_home_dir().join(".kimi-code"))
}
