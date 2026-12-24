//! 移植自 cc-switch（MIT）的 src-tauri/src/dsh_config.rs，只保留用量统计用到的部分。

use std::ops::RangeInclusive;
use std::path::PathBuf;

use crate::config::get_home_dir;

/// 能够解读的会话格式版本。更新的版本须先核对各种记录的含义，再放宽
pub(crate) const VERSIONS: RangeInclusive<u32> = 0..=4;

/// DSH 数据目录：先看 `DSH_HOME`，默认 `~/.dsh`
pub(crate) fn data_dir() -> PathBuf {
    std::env::var_os("DSH_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| get_home_dir().join(".dsh"))
}
