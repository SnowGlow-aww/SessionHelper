//! 移植自 cc-switch（MIT）的 src-tauri/src/database/backup.rs，只保留重建 Codex 用量前的安全备份。

use super::{lock_conn, Database};
use crate::config::get_app_config_dir;
use crate::error::{tr, AppError};
use chrono::Local;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::Builder;

/// 保留最近几份备份。上游由用户设置（默认 10 份）；这里只在重建时备份，几份足够回退。
const BACKUP_RETAIN_COUNT: usize = 3;

impl Database {
    /// 生成一致性快照备份，返回备份文件路径
    pub(crate) fn backup_database_file(&self) -> Result<PathBuf, AppError> {
        let conn = lock_conn!(self.conn);
        let backup_dir = get_app_config_dir().join("backups");
        fs::create_dir_all(&backup_dir).map_err(|e| AppError::io(&backup_dir, e))?;
        let base_id = format!("usage_backup_{}", Local::now().format("%Y%m%d_%H%M%S"));

        // 先写到临时文件并检查完整性，再改成正式名称，目录里不会出现半份备份。
        let mut temp_path = Builder::new()
            .prefix(".usage-backup-")
            .suffix(".tmp")
            .tempfile_in(&backup_dir)
            .map_err(|e| AppError::io(&backup_dir, e))?
            .into_temp_path();
        let mut dest_conn = Connection::open(&temp_path)?;
        let backup = Backup::new(&conn, &mut dest_conn)?;
        match backup.step(-1)? {
            StepResult::Done => {}
            result => {
                return Err(AppError::Database(tr!(
                    "创建数据库安全备份未完成: SQLite Backup 返回 {result:?}",
                    "The database backup didn’t finish: SQLite Backup returned {result:?}"
                )))
            }
        }
        drop(backup);
        Self::validate_sqlite_integrity(&dest_conn)?;
        dest_conn.close().map_err(|(_, e)| {
            AppError::Database(tr!(
                "关闭数据库安全备份失败: {e}",
                "Couldn’t close the database backup: {e}"
            ))
        })?;

        let mut next_suffix = 0;
        let backup_path = loop {
            let path = Self::next_available_backup_path(&backup_dir, &base_id, &mut next_suffix);
            match temp_path.persist_noclobber(&path) {
                Ok(()) => break path,
                Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                    temp_path = error.path;
                }
                Err(error) => return Err(AppError::io(&path, error.error)),
            }
        };
        Self::cleanup_db_backups(&backup_dir, &backup_path);
        Ok(backup_path)
    }

    fn next_available_backup_path(
        backup_dir: &Path,
        base_id: &str,
        next_suffix: &mut usize,
    ) -> PathBuf {
        loop {
            let backup_id = if *next_suffix == 0 {
                base_id.to_string()
            } else {
                format!("{base_id}_{}", *next_suffix)
            };
            *next_suffix += 1;
            let backup_path = backup_dir.join(format!("{backup_id}.db"));
            if !backup_path.exists() {
                return backup_path;
            }
        }
    }

    /// 只留最新的几份；刚创建的这一份永远不删。
    fn cleanup_db_backups(dir: &Path, newest: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut backups: Vec<_> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("usage_backup_") && name.ends_with(".db"))
            })
            .map(|entry| {
                let modified = entry.metadata().and_then(|meta| meta.modified()).ok();
                (modified, entry.path())
            })
            .filter(|(_, path)| path != newest)
            .collect();
        backups.sort();
        let excess = (backups.len() + 1).saturating_sub(BACKUP_RETAIN_COUNT);
        for (_, path) in &backups[..excess] {
            if let Err(err) = fs::remove_file(path) {
                log::warn!("删除旧数据库备份失败 {}: {err}", path.display());
            }
        }
    }

    fn validate_sqlite_integrity(conn: &Connection) -> Result<(), AppError> {
        let results = conn
            .prepare("PRAGMA quick_check;")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        if results.len() == 1 && results[0].eq_ignore_ascii_case("ok") {
            return Ok(());
        }
        Err(AppError::Database(tr!(
            "数据库备份完整性检查失败: {}",
            "The database backup failed its integrity check: {}",
            results.join("; ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[serial_test::serial]
    fn backup_holds_the_data_and_keeps_only_the_newest_few() {
        let _home = crate::test_support::TestHome::new();
        let db = Database::open(&get_app_config_dir().join("usage.db")).unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO session_log_sync (file_path, last_modified, last_synced_at)
                 VALUES ('a.jsonl', 1, 1)",
                [],
            )
            .unwrap();
        let mut newest = PathBuf::new();
        for _ in 0..BACKUP_RETAIN_COUNT + 2 {
            newest = db.backup_database_file().unwrap();
        }
        let copy = Connection::open(&newest).unwrap();
        let rows: i64 = copy
            .query_row("SELECT COUNT(*) FROM session_log_sync", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 1);
        drop(copy);
        let files: Vec<_> = fs::read_dir(newest.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert!(files.contains(&newest));
        assert_eq!(files.len(), BACKUP_RETAIN_COUNT, "{files:?}");
    }
}
