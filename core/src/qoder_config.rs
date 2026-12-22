//! 移植自 cc-switch（MIT）的 src-tauri/src/qoder_config.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

use crate::config::get_home_dir;

/// Qoder CLI 的版本：国际版（`~/.qoder`）或国内版（`~/.qoder-cn`），会话互相独立，两个都导入。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QoderEdition {
    Global,
    Cn,
}

impl QoderEdition {
    pub const ALL: [QoderEdition; 2] = [QoderEdition::Global, QoderEdition::Cn];
}

pub fn data_dir(edition: QoderEdition) -> PathBuf {
    let (variable, directory) = match edition {
        QoderEdition::Cn => ("QODERCN_CONFIG_DIR", ".qoder-cn"),
        QoderEdition::Global => ("QODER_CONFIG_DIR", ".qoder"),
    };
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| get_home_dir().join(directory))
}
