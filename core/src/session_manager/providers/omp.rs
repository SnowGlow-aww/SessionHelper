//! 移植自 cc-switch（MIT）的 src-tauri/src/session_manager/providers/omp.rs，只保留用量统计用到的部分。

use std::path::PathBuf;

use super::pi::{self, Dialect, SessionLayout, SessionRootResolution};

pub(crate) const OMP: Dialect = Dialect {
    label: "Oh My Pi",
    resolve_root: resolve_session_root,
};

/// omp 与 Pi 共用 `PI_CODING_AGENT_SESSION_DIR`（上游行为）；未设置时按 profile 放在数据目录下。
fn resolve_session_root() -> SessionRootResolution {
    if let Some(raw) = std::env::var_os("PI_CODING_AGENT_SESSION_DIR").filter(|raw| !raw.is_empty())
    {
        let root = PathBuf::from(&raw);
        return if root.is_absolute() {
            SessionRootResolution::Available {
                root,
                layout: SessionLayout::Flat,
            }
        } else {
            SessionRootResolution::RequiresProjectContext {
                configured_path: raw.to_string_lossy().into_owned(),
            }
        };
    }
    match crate::omp_config::get_omp_data_dir() {
        Ok(dir) => SessionRootResolution::Available {
            root: dir.join("sessions"),
            layout: SessionLayout::ProjectDirectories,
        },
        Err(error) => SessionRootResolution::Unavailable {
            reason: error.to_string(),
        },
    }
}

pub fn session_roots() -> Vec<PathBuf> {
    pi::session_roots_for(&OMP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[serial_test::serial]
    fn relative_custom_root_never_falls_back_to_default_history() {
        let _env = crate::test_support::EnvVars::new()
            .set("PI_CODING_AGENT_SESSION_DIR", ".omp/project-sessions");
        assert!(matches!(
            resolve_session_root(),
            SessionRootResolution::RequiresProjectContext { .. }
        ));
        assert!(session_roots().is_empty());
    }
}
