//! 移植自 cc-switch（MIT）的 src-tauri/src/session_manager/providers/grokbuild.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

pub fn session_roots() -> Vec<PathBuf> {
    let config_dir = crate::grok_config::get_grok_config_dir();
    vec![
        config_dir.join("sessions"),
        config_dir.join("archived_sessions"),
    ]
}
