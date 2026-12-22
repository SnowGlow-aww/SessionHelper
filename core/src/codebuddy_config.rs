//! 移植自 cc-switch（MIT）的 src-tauri/src/codebuddy_config.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

use crate::config::get_home_dir;

/// CodeBuddy 配置目录：先看 `CODEBUDDY_CONFIG_DIR`，默认 `~/.codebuddy`
pub(crate) fn data_dir() -> PathBuf {
    explicit_data_dir(std::env::var("CODEBUDDY_CONFIG_DIR").ok().as_deref())
        .unwrap_or_else(|| get_home_dir().join(".codebuddy"))
}

fn explicit_data_dir(value: Option<&str>) -> Option<PathBuf> {
    value
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_dir_override_ignores_blank_values() {
        assert_eq!(explicit_data_dir(Some(" /custom ")), Some("/custom".into()));
        assert_eq!(explicit_data_dir(Some("  ")), None);
        assert_eq!(explicit_data_dir(None), None);
    }
}
