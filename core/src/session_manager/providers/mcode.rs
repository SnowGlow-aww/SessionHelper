//! 移植自 cc-switch（MIT）的 src-tauri/src/session_manager/providers/mcode.rs，只保留用量统计用到的部分。

use rusqlite::Connection;
use std::path::PathBuf;

pub(crate) fn database_path() -> PathBuf {
    crate::mcode_config::data_dir().join("v2/sqlite/runtime-state.sqlite")
}

pub(crate) fn open_database() -> rusqlite::Result<Connection> {
    crate::database::open_foreign(&database_path())
}
