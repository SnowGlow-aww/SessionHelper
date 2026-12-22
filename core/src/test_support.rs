//! 移植自 cc-switch（MIT）的 src-tauri/src/test_support.rs，只保留用量统计用到的部分。
//!
//! Helpers shared by unit tests.

use std::ffi::{OsStr, OsString};
use std::path::Path;

/// Process environment changes that last as long as the guard. On drop every
/// variable goes back to what it was before (set again, or removed if it was
/// unset), last change first.
#[must_use]
pub(crate) struct EnvVars(Vec<(&'static str, Option<OsString>)>);

impl EnvVars {
    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn set(mut self, key: &'static str, value: impl AsRef<OsStr>) -> Self {
        self.0.push((key, std::env::var_os(key)));
        std::env::set_var(key, value);
        self
    }

    pub(crate) fn remove(mut self, key: &'static str) -> Self {
        self.0.push((key, std::env::var_os(key)));
        std::env::remove_var(key);
        self
    }
}

impl Drop for EnvVars {
    fn drop(&mut self) {
        for (key, previous) in self.0.drain(..).rev() {
            match previous {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

/// A temporary directory as `CC_SWITCH_TEST_HOME`. On drop the previous home comes back.
pub(crate) struct TestHome {
    _env: EnvVars,
    dir: tempfile::TempDir,
}

impl TestHome {
    pub(crate) fn new() -> Self {
        let dir = tempfile::tempdir().expect("create test home");
        let env = EnvVars::new().set("CC_SWITCH_TEST_HOME", dir.path());
        Self { _env: env, dir }
    }

    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }
}

mod tests {
    use super::EnvVars;

    // Each test uses its own variable names, so they need no #[serial].

    #[test]
    fn env_vars_restores_set_values_and_removes_new_ones() {
        std::env::set_var("CCS_ENV_VARS_TEST_SET", "before");
        std::env::set_var("CCS_ENV_VARS_TEST_REMOVED", "kept");
        std::env::remove_var("CCS_ENV_VARS_TEST_UNSET");
        let env = EnvVars::new()
            .set("CCS_ENV_VARS_TEST_SET", "during")
            .set("CCS_ENV_VARS_TEST_UNSET", "during")
            .remove("CCS_ENV_VARS_TEST_REMOVED");
        assert_eq!(
            std::env::var("CCS_ENV_VARS_TEST_SET").as_deref(),
            Ok("during")
        );
        assert_eq!(
            std::env::var("CCS_ENV_VARS_TEST_UNSET").as_deref(),
            Ok("during")
        );
        assert!(std::env::var_os("CCS_ENV_VARS_TEST_REMOVED").is_none());

        drop(env);
        assert_eq!(
            std::env::var("CCS_ENV_VARS_TEST_SET").as_deref(),
            Ok("before")
        );
        assert!(std::env::var_os("CCS_ENV_VARS_TEST_UNSET").is_none());
        assert_eq!(
            std::env::var("CCS_ENV_VARS_TEST_REMOVED").as_deref(),
            Ok("kept")
        );
    }

    #[test]
    fn env_vars_setting_one_variable_twice_restores_the_original() {
        std::env::set_var("CCS_ENV_VARS_TEST_TWICE", "original");
        let env = EnvVars::new()
            .set("CCS_ENV_VARS_TEST_TWICE", "first")
            .set("CCS_ENV_VARS_TEST_TWICE", "second");
        assert_eq!(
            std::env::var("CCS_ENV_VARS_TEST_TWICE").as_deref(),
            Ok("second")
        );

        drop(env);
        assert_eq!(
            std::env::var("CCS_ENV_VARS_TEST_TWICE").as_deref(),
            Ok("original")
        );
    }
}
