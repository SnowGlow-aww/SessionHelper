//! 移植自 cc-switch（MIT）的 src-tauri/src/workbuddy_config.rs，只保留用量统计用到的部分。

use std::path::{Path, PathBuf};

use crate::config::get_home_dir;

/// WorkBuddy 桌面端的版本：国际版（`~/.workbuddy-ai`）或国内版（`~/.workbuddy`），两个都导入。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkBuddyEdition {
    Global,
    Cn,
}

impl WorkBuddyEdition {
    pub const ALL: [WorkBuddyEdition; 2] = [WorkBuddyEdition::Global, WorkBuddyEdition::Cn];

    fn dir_name(self) -> &'static str {
        match self {
            WorkBuddyEdition::Global => ".workbuddy-ai",
            WorkBuddyEdition::Cn => ".workbuddy",
        }
    }
}

fn data_dir_for(edition: WorkBuddyEdition) -> PathBuf {
    resolve_data_dir(
        &get_home_dir(),
        edition,
        explicit_data_dir(std::env::var("WORKBUDDY_CONFIG_DIR").ok().as_deref()).as_deref(),
        explicit_data_dir(std::env::var("WORKBUDDY_AI_CONFIG_DIR").ok().as_deref()).as_deref(),
    )
}

fn explicit_data_dir(value: Option<&str>) -> Option<PathBuf> {
    value
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

fn override_edition(path: &Path) -> WorkBuddyEdition {
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(".workbuddy-ai"))
    {
        WorkBuddyEdition::Global
    } else {
        WorkBuddyEdition::Cn
    }
}

fn resolve_data_dir(
    home: &Path,
    edition: WorkBuddyEdition,
    config_override: Option<&Path>,
    ai_override: Option<&Path>,
) -> PathBuf {
    // 专用变量 WORKBUDDY_AI_CONFIG_DIR 只给国际版；WORKBUDDY_CONFIG_DIR 只在路径末段与版本匹配时生效
    // （默认/未指明时归国内版，末段为 `.workbuddy-ai` 时归国际版），保证 models.json / mcp.json / skills
    // 与该版本的凭据路径（keyblob / wbipc / account-snapshot）始终一致，避免跨版本串读。
    if edition == WorkBuddyEdition::Global {
        if let Some(path) = ai_override {
            return path.to_path_buf();
        }
    }
    if let Some(path) = config_override.filter(|path| override_edition(path) == edition) {
        return path.to_path_buf();
    }
    home.join(edition.dir_name())
}

/// 默认的数据目录（国内版），两个版本都不存在时用。
pub(crate) fn data_dir() -> PathBuf {
    data_dir_for(WorkBuddyEdition::Cn)
}

/// 本机已存在的所有 WorkBuddy 数据目录（国内版与国际版并存时两个都返回，供会话与用量扫描）。
pub(crate) fn all_existing_data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for edition in WorkBuddyEdition::ALL {
        let dir = data_dir_for(edition);
        if dir.is_dir() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_override_ignores_blank_values() {
        assert_eq!(explicit_data_dir(Some(" /wb ")), Some("/wb".into()));
        assert_eq!(explicit_data_dir(Some(" \t")), None);
        assert_eq!(explicit_data_dir(None), None);
    }

    #[test]
    fn data_dir_overrides_only_redirect_the_selected_edition() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let custom_cn = home.join("custom-cn");
        let custom_ai = home.join("custom-ai");
        let selected_ai = home.join("selected").join(".workbuddy-ai");
        assert_eq!(
            resolve_data_dir(
                home,
                WorkBuddyEdition::Cn,
                Some(&custom_cn),
                Some(&custom_ai)
            ),
            custom_cn
        );
        assert_eq!(
            resolve_data_dir(
                home,
                WorkBuddyEdition::Global,
                Some(&custom_cn),
                Some(&custom_ai)
            ),
            custom_ai
        );
        assert_eq!(
            resolve_data_dir(home, WorkBuddyEdition::Global, Some(&custom_cn), None),
            home.join(".workbuddy-ai")
        );
        assert_eq!(
            resolve_data_dir(home, WorkBuddyEdition::Cn, Some(&selected_ai), None),
            home.join(".workbuddy")
        );
        // 专用 WORKBUDDY_AI_CONFIG_DIR 优先于后缀兼容的 WORKBUDDY_CONFIG_DIR。
        assert_eq!(
            resolve_data_dir(
                home,
                WorkBuddyEdition::Global,
                Some(&selected_ai),
                Some(&custom_ai)
            ),
            custom_ai
        );
        assert_eq!(
            resolve_data_dir(home, WorkBuddyEdition::Global, Some(&selected_ai), None),
            selected_ai
        );
    }
}
