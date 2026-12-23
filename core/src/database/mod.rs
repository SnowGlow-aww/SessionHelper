//! 移植自 cc-switch（MIT）的 src-tauri/src/database/mod.rs，只保留用量统计用到的部分。
//!
//! 与上游的主要差别：
//! - 数据库文件由调用方指定，只有用量相关的表；表结构与版本号和 cc-switch 一致，便于导入。
//! - 写入仍共用一条连接，统计查询另用几条只读连接。首次扫描可能持续数分钟，期间写连接
//!   几乎一直被占用；WAL 模式下读写互不等待，界面不会因此停住。

mod backup;
mod pricing_seed;
mod schema;
mod usage_rollup;

#[cfg(test)]
mod tests;

use crate::error::{tr, AppError};
use rusqlite::{Connection, OpenFlags};
use std::ops::Deref;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// 当前 Schema 版本号，与 cc-switch 相同
pub(crate) const SCHEMA_VERSION: i32 = 31;

/// 只读连接的数量。界面同时发出的查询不超过这个数时互不等待。
const READERS: usize = 4;

/// 获取数据库的锁，锁中毒时清理后继续使用，见 [`lock_recovering`]。
macro_rules! lock_conn {
    ($mutex:expr) => {
        $crate::database::lock_recovering(&$mutex)?
    };
}

// 导出宏供子模块使用
pub(crate) use lock_conn;

/// SQLite 的 'localtime' 由 C 库换算，而 Linux 与 Windows 的 C 库只在首次使用时读取系统时区。
/// 运行期间更改时区后，会与 chrono 得出的起止不一致，因此以 'localtime' 分段之前先重新读取；macOS 的 C 库自行更新。
pub(crate) fn refresh_time_zone() {
    #[cfg(not(target_os = "macos"))]
    {
        extern "C" {
            #[cfg_attr(windows, link_name = "_tzset")]
            fn tzset();
        }
        // SAFETY: 没有参数，C 库在内部加锁；与 SQLite 链接的是同一个 C 库。
        unsafe { tzset() }
    }
}

/// 持锁的任务 panic 后 `Mutex` 会中毒，之后每次 `lock()` 都失败，只能重启进程。
/// 这里取回锁内的值，清理成功后清除中毒标记照常返回；清理失败则保持中毒并报错。
pub(crate) fn lock_recovering<T: RecoverPoisoned>(
    mutex: &Mutex<T>,
) -> Result<MutexGuard<'_, T>, AppError> {
    mutex.lock().or_else(|poisoned| {
        let mut guard = poisoned.into_inner();
        guard.recover_poisoned()?;
        mutex.clear_poison();
        log::warn!("数据库锁因持锁任务 panic 而中毒，已清理后继续使用");
        Ok(guard)
    })
}

/// 锁中毒后、继续使用锁内的值之前要做的清理。
pub(crate) trait RecoverPoisoned {
    fn recover_poisoned(&mut self) -> Result<(), AppError>;
}

impl RecoverPoisoned for Connection {
    /// rusqlite 的 `Transaction` 在 panic 展开时会自己回滚；这里兜底手写 `BEGIN` 等还停在
    /// 事务里的情况，否则之后的写入都会落进一个永远不会提交的事务。
    fn recover_poisoned(&mut self) -> Result<(), AppError> {
        if !self.is_autocommit() {
            if let Err(e) = self.execute_batch("ROLLBACK") {
                log::error!("数据库锁中毒后回滚未完成的事务失败: {e}");
            }
        }
        if self.is_autocommit() {
            Ok(())
        } else {
            Err(AppError::Database(
                "Mutex lock failed: connection is still in a transaction after poisoning".into(),
            ))
        }
    }
}

impl RecoverPoisoned for Option<crate::services::usage_stats::LogCountCache> {
    /// 只是加速用的缓存，清空后下次查询重新统计。
    fn recover_poisoned(&mut self) -> Result<(), AppError> {
        *self = None;
        Ok(())
    }
}

/// 数据库连接封装
#[derive(Clone)]
pub struct Database {
    /// 写连接：扫描、定价、归档都经过它
    pub(crate) conn: Arc<Mutex<Connection>>,
    /// 只读连接；内存数据库（单元测试）无法另开连接，为空时读写共用 `conn`
    readers: Arc<Vec<Mutex<Connection>>>,
    next_reader: Arc<AtomicUsize>,
    /// 请求日志总数缓存，见 `services::usage_stats::LogCountCache`
    pub(crate) log_count_cache: Arc<Mutex<Option<crate::services::usage_stats::LogCountCache>>>,
}

/// 一次统计查询用的连接。一次查询往往有几条语句，放在同一个读事务里，
/// 避免归档在两条语句之间把明细移进汇总，造成重复或遗漏。
pub(crate) struct ReadConn<'a> {
    conn: MutexGuard<'a, Connection>,
    in_transaction: bool,
}

impl Deref for ReadConn<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.conn
    }
}

impl Drop for ReadConn<'_> {
    fn drop(&mut self) {
        if self.in_transaction {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

impl Database {
    fn new(conn: Connection, readers: Vec<Mutex<Connection>>) -> Self {
        Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: Arc::new(readers),
            next_reader: Arc::default(),
            log_count_cache: Arc::default(),
        }
    }

    fn configure_connection(conn: &Connection) -> Result<(), AppError> {
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000;
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA temp_store = MEMORY;
            PRAGMA cache_size = -16000;
            PRAGMA journal_size_limit = 8388608;",
        )
        .map_err(|e| AppError::Database(format!("Configure SQLite connection: {e}")))
    }

    /// 打开（必要时创建）数据库文件。
    pub fn open(db_path: &Path) -> Result<Self, AppError> {
        let db_exists = db_path.exists();
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::io(parent, e))?;
        }

        let conn = Connection::open(db_path)?;
        // 用量数据属于个人信息，只允许本人读写。Windows 上由所在的用户目录限制
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) =
                std::fs::set_permissions(db_path, std::fs::Permissions::from_mode(0o600))
            {
                log::warn!(
                    "Failed to restrict permissions on {}: {e}",
                    db_path.display()
                );
            }
        }
        if !db_exists {
            // 必须在建表之前设置，否则之后要整库重建才能生效
            conn.execute("PRAGMA auto_vacuum = INCREMENTAL;", [])?;
        }
        Self::configure_connection(&conn)?;
        {
            let version = Self::get_user_version(&conn)?;
            if version > SCHEMA_VERSION {
                // 先检查再建表：较新版本留下的库不能改动
                return Err(AppError::Database(tr!(
                    "数据库版本过新（{version}），当前应用仅支持 {SCHEMA_VERSION}，请升级应用后再尝试。", "The database is from a newer version ({version}); this app supports up to {SCHEMA_VERSION}. Update the app and try again."
                )));
            }
        }
        Self::create_tables_on_conn(&conn)?;
        Self::apply_schema_migrations_on_conn(&conn)?;

        let readers = (0..READERS)
            .map(|_| {
                let reader = Connection::open_with_flags(
                    db_path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )?;
                reader.execute_batch(
                    "PRAGMA busy_timeout = 5000;
                     PRAGMA temp_store = MEMORY;
                     PRAGMA cache_size = -4000;",
                )?;
                Ok(Mutex::new(reader))
            })
            .collect::<Result<Vec<_>, rusqlite::Error>>()?;

        let db = Self::new(conn, readers);
        db.ensure_model_pricing_seeded()?;
        if let Err(e) = crate::services::model_pricing::sync_local_model_pricing(&db) {
            log::warn!("Failed to sync local model pricing file: {e}");
        }
        Ok(db)
    }

    #[cfg(test)]
    pub(crate) fn from_connection(conn: Connection) -> Self {
        Self::new(conn, Vec::new())
    }

    /// 创建内存数据库（用于测试）
    #[cfg(test)]
    pub fn memory() -> Result<Self, AppError> {
        let conn = Connection::open_in_memory()?;
        conn.execute("PRAGMA auto_vacuum = INCREMENTAL;", [])?;
        Self::configure_connection(&conn)?;
        let db = Self::new(conn, Vec::new());
        db.create_tables()?;
        db.ensure_model_pricing_seeded()?;
        Ok(db)
    }

    /// 某个应用下已知的供应商 ID（只来自导入的 cc-switch 数据）
    pub(crate) fn get_provider_ids(
        &self,
        app_type: &crate::app_config::AppType,
    ) -> Result<std::collections::HashSet<String>, AppError> {
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare("SELECT id FROM providers WHERE app_type = ?1")?;
        let ids = stmt
            .query_map([app_type.as_str()], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// 取一条空闲的只读连接；都在用时轮流等待。
    pub(crate) fn read_conn(&self) -> Result<ReadConn<'_>, AppError> {
        refresh_time_zone();
        if self.readers.is_empty() {
            return Ok(ReadConn {
                conn: lock_recovering(&self.conn)?,
                in_transaction: false,
            });
        }
        // 第一条留给请求日志，见 `log_read_conn`
        let pool = &self.readers[1..];
        for reader in pool {
            if let Ok(conn) = reader.try_lock() {
                return Self::begin_read(conn);
            }
        }
        let next = self.next_reader.fetch_add(1, Ordering::Relaxed) % pool.len();
        Self::begin_read(lock_recovering(&pool[next])?)
    }

    /// 请求日志固定用同一条连接：总数缓存靠 `PRAGMA data_version` 判断有没有新写入，
    /// 不同连接的取值不能相互比较。
    pub(crate) fn log_read_conn(&self) -> Result<ReadConn<'_>, AppError> {
        match self.readers.first() {
            Some(reader) => Self::begin_read(lock_recovering(reader)?),
            None => self.read_conn(),
        }
    }

    fn begin_read(conn: MutexGuard<'_, Connection>) -> Result<ReadConn<'_>, AppError> {
        conn.execute_batch("BEGIN")?;
        Ok(ReadConn {
            conn,
            in_transaction: true,
        })
    }

    /// 汇总并清理过期明细，回收空闲页。上游在启动后和每天的维护里执行，固定保留 30 天。
    pub fn maintain(&self, retain_days: i64) -> Result<u64, AppError> {
        // 应用更新可能带来新的内置价格，此前按 0 计入的明细随之补算。
        if let Err(e) = self.backfill_missing_usage_costs() {
            log::warn!("补算费用失败：{e}");
        }
        let pruned = self.rollup_and_prune(retain_days)?;
        {
            let conn = lock_conn!(self.conn);
            if let Err(e) = Self::incremental_vacuum_on_conn(&conn) {
                log::warn!("Periodic incremental vacuum failed: {e}");
            }
        }
        self.settle();
        Ok(pruned)
    }

    /// 扫描期间定时调用。查询一个接一个时，SQLite 的自动 checkpoint 总有读者挡着，WAL 只增
    /// 不减（实测能到近 1 GB，查询也随之变慢）；超过上限时等当前的读者结束，让它从头写起。
    pub(crate) fn trim_wal(&self) {
        const LIMIT: u64 = 64 * 1024 * 1024;
        let Ok(conn) = lock_recovering(&self.conn) else {
            return;
        };
        let size = conn
            .path()
            .and_then(|path| std::fs::metadata(format!("{path}-wal")).ok())
            .map_or(0, |meta| meta.len());
        if size > LIMIT {
            let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        }
    }

    /// 扫描、导入和维护之后收尾：把 WAL 写回库文件（首次扫描或导入后它可能有几十 MB），
    /// 并释放 SQLite 页缓存里不再活跃的页，避免常驻内存。
    pub fn settle(&self) {
        if let Ok(conn) = lock_recovering(&self.conn) {
            // 有查询正在读时写不完，留到下一次
            let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        }
        for conn in std::iter::once(self.conn.as_ref()).chain(self.readers.iter()) {
            // 正在查询的连接跳过，不为此等待
            if let Ok(conn) = conn.try_lock() {
                if let Err(e) = conn.execute_batch("PRAGMA shrink_memory;") {
                    log::debug!("PRAGMA shrink_memory 失败: {e}");
                }
            }
        }
    }

    /// 回收全部空闲页。`PRAGMA incremental_vacuum` 每释放一页产出一行结果，
    /// 必须把结果读完才会回收完；`execute_batch` 只 step 一次，只能回收 1 页。
    pub(crate) fn incremental_vacuum_on_conn(conn: &Connection) -> Result<(), AppError> {
        let mut stmt = conn.prepare("PRAGMA incremental_vacuum;").map_err(|e| {
            AppError::Database(tr!(
                "执行 incremental_vacuum 失败: {e}",
                "Couldn’t run incremental_vacuum: {e}"
            ))
        })?;
        let mut rows = stmt.query([]).map_err(|e| {
            AppError::Database(tr!(
                "执行 incremental_vacuum 失败: {e}",
                "Couldn’t run incremental_vacuum: {e}"
            ))
        })?;
        while rows
            .next()
            .map_err(|e| {
                AppError::Database(tr!(
                    "执行 incremental_vacuum 失败: {e}",
                    "Couldn’t run incremental_vacuum: {e}"
                ))
            })?
            .is_some()
        {}
        Ok(())
    }
}

/// 以只读方式打开其他工具的数据库，不在对方的文件夹里留下文件。
///
/// WAL 数据库正常关闭后没有 `-shm`，此时以普通的只读方式打开，SQLite 会新建 `-wal` 与 `-shm`，
/// 只读连接关闭时又无法删除。日志中没有尚未并入的内容时，库文件本身就是完整的，改用 immutable。
pub(crate) fn open_foreign(path: &Path) -> rusqlite::Result<Connection> {
    let resolved = path.canonicalize();
    let path = resolved.as_deref().unwrap_or(path);
    let sibling = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        std::fs::metadata(name).ok()
    };
    let closed = is_wal(path)
        && sibling("-shm").is_none()
        && sibling("-wal").is_none_or(|meta| meta.len() == 0);
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if closed {
        Connection::open_with_flags(
            sqlite_uri(path, "mode=ro&immutable=1"),
            flags | OpenFlags::SQLITE_OPEN_URI,
        )
    } else {
        Connection::open_with_flags(path, flags)
    }
}

/// 文件头的第 18 字节为读取格式版本，2 表示 WAL。
fn is_wal(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 19];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok()
        && header.starts_with(b"SQLite format 3\0")
        && header[18] == 2
}

/// SQLite 的 `file:` URI。路径里的空格、`?`、`#` 等都要转义，否则会被当作参数。
pub(crate) fn sqlite_uri(path: &Path, query: &str) -> String {
    #[cfg(unix)]
    let (bytes, plain) = {
        use std::os::unix::ffi::OsStrExt;
        (path.as_os_str().as_bytes(), b"/-_.~".as_slice())
    };
    #[cfg(windows)]
    let text = windows_uri_path(&path.to_string_lossy());
    // 盘符后的冒号须原样保留
    #[cfg(windows)]
    let (bytes, plain) = (text.as_bytes(), b"/-_.~:".as_slice());
    let mut uri = String::from("file:");
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || plain.contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri.push('?');
    uri.push_str(query);
    uri
}

/// Windows 路径在 URI 中的写法：先去掉 `\\?\` 前缀，盘符之前为三个斜杠，网络路径之前为四个。
#[cfg(any(windows, test))]
pub(crate) fn windows_uri_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = match path.strip_prefix("//?/UNC/") {
        Some(rest) => format!("//{rest}"),
        None => path.strip_prefix("//?/").unwrap_or(&path).to_string(),
    };
    let drive = path.as_bytes().get(1) == Some(&b':');
    match (drive, path.starts_with("//")) {
        (true, _) => format!("///{path}"),
        (_, true) => format!("//{path}"),
        _ => path,
    }
}
