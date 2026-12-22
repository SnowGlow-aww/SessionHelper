//! 移植自 cc-switch（MIT）的 src-tauri/src/copilot_config.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

use crate::config::get_home_dir;

/// Copilot 配置目录：先看 `COPILOT_HOME`，默认 `~/.copilot`
pub fn copilot_dir() -> PathBuf {
    std::env::var_os("COPILOT_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| get_home_dir().join(".copilot"))
}

pub fn session_state_dir() -> PathBuf {
    copilot_dir().join("session-state")
}

/// `/model` 选择 id 的供应商部分：`<供应商>/<模型>` 的 `<供应商>`（供应商名不含 `/`）。
pub(crate) fn selected_provider_name(model: &str) -> Option<&str> {
    model
        .split_once('/')
        .map(|(name, _)| name)
        .filter(|name| !name.is_empty())
}
