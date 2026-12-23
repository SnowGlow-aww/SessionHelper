//! 只读访问其他程序正在使用的 SQLite 数据库。
//!
//! 连接只在读取期间存在：WAL 模式下连接即使空闲也占有共享锁，长期不关闭会使对方退出时无法收回日志。
//! 共享内存文件同样以只读方式打开，因此不改动任何文件，也不会触发检查点。

use super::transcript::{read, Stamp};
use crate::contract::Millis;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{ffi, Connection, OpenFlags};
use std::collections::HashSet;
use std::ffi::CString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Reader(Connection);

impl Reader {
    /// 数据库不存在、正在创建或暂时无法读取时为 `None`，由调用方沿用上次结果。
    pub fn open(path: &Path) -> Option<Self> {
        Stamp::of(path)?;
        // 正常关闭后的 WAL 数据库没有共享内存文件，只读方式无法打开，SQLite 还会在对方的文件夹里留下一个空的日志文件。
        // 此时若日志中没有尚未并入的内容，数据库文件本身就是完整的。
        // 先看有无共享内存文件：对方正在使用时不自行打开数据库文件，否则关闭时会使本进程中其他连接的锁失效
        let closed = Stamp::of(&beside(path, "-shm")).is_none() && uses_wal(path);
        let live = if closed { None } else { Self::connect(path, "mode=ro&readonly_shm=1") };
        live.or_else(|| {
            let pending = Stamp::of(&beside(path, "-wal")).is_some_and(|log| log.size > 0);
            if pending { None } else { Self::connect(path, "mode=ro&immutable=1") }
        })
    }

    fn connect(path: &Path, options: &str) -> Option<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection = Connection::open_with_flags(format!("{}?{options}", uri(path.to_str()?, cfg!(windows))), flags).ok()?;
        connection.busy_timeout(Duration::from_millis(20)).ok()?;
        connection.execute_batch("SELECT 1 FROM sqlite_master LIMIT 1").ok()?;
        Some(Reader(connection))
    }

    /// 在同一时刻的内容上执行多条查询
    pub fn snapshot<T>(&self, work: impl FnOnce() -> Option<T>) -> Option<T> {
        self.0.execute_batch("BEGIN").ok()?;
        let result = work();
        let _ = self.0.execute_batch("COMMIT");
        result
    }

    /// 查询结果；表或列不存在、数据库正忙时为 `None`
    pub fn rows(&self, sql: &str, values: &[Value]) -> Option<Vec<Row>> {
        let mut statement = self.0.prepare(sql).ok()?;
        let count = statement.column_count();
        let mut rows = statement.query(rusqlite::params_from_iter(values)).ok()?;
        let mut result = vec![];
        while let Some(row) = rows.next().ok()? {
            result.push(Row((0..count).map(|at| row.get_ref(at).map_or(Value::Null, owned)).collect()));
        }
        Some(result)
    }

    pub fn columns(&self, table: &str) -> HashSet<String> {
        let rows = self.rows("SELECT name FROM pragma_table_info(?)", &[Value::Text(table.into())]).unwrap_or_default();
        rows.iter().filter_map(|row| row.text(0).map(str::to_string)).collect()
    }

    /// 分段读取一个二进制字段：单个字段可达上百 MB，不能整体载入。work 得到其长度与读取一段的办法
    pub fn blob<T>(&self, table: &str, column: &str, row: i64, work: impl FnOnce(usize, &dyn Fn(Range<usize>) -> Option<Vec<u8>>) -> Option<T>) -> Option<T> {
        /// 无论如何都关闭
        struct Blob(*mut ffi::sqlite3_blob);
        impl Drop for Blob {
            fn drop(&mut self) {
                // SAFETY: 由 sqlite3_blob_open 得到，只关闭一次；空指针不起作用
                unsafe { ffi::sqlite3_blob_close(self.0) };
            }
        }
        let (table, column) = (CString::new(table).ok()?, CString::new(column).ok()?);
        let mut blob = Blob(std::ptr::null_mut());
        // SAFETY: 连接在 self 存续期间有效，且 Reader 不能跨线程共享；各文字以零结尾
        let status = unsafe { ffi::sqlite3_blob_open(self.0.handle(), c"main".as_ptr(), table.as_ptr(), column.as_ptr(), row, 0, &mut blob.0) };
        if status != ffi::SQLITE_OK {
            return None;
        }
        // SAFETY: 已成功打开
        let size = unsafe { ffi::sqlite3_blob_bytes(blob.0) } as usize;
        work(size, &|range| {
            if range.is_empty() || range.end > size {
                return None;
            }
            let mut bytes = vec![0u8; range.len()];
            // SAFETY: 范围已核对，且长度不超过 i32（字段的长度即以此表示）
            let status = unsafe { ffi::sqlite3_blob_read(blob.0, bytes.as_mut_ptr().cast(), range.len() as i32, range.start as i32) };
            (status == ffi::SQLITE_OK).then_some(bytes)
        })
    }
}

fn owned(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(value) => Value::Integer(value),
        ValueRef::Real(value) => Value::Real(value),
        ValueRef::Text(value) => Value::Text(String::from_utf8_lossy(value).into_owned()),
        ValueRef::Blob(value) => Value::Blob(value.to_vec()),
    }
}

pub struct Row(Vec<Value>);

impl Row {
    pub fn integer(&self, at: usize) -> Option<i64> {
        match self.0.get(at)? {
            Value::Integer(value) => Some(*value),
            Value::Real(value) => Some(*value as i64),
            _ => None,
        }
    }

    /// 空文字视同未填写
    pub fn text(&self, at: usize) -> Option<&str> {
        match self.0.get(at)? {
            Value::Text(value) if !value.is_empty() => Some(value),
            _ => None,
        }
    }

    pub fn bytes(&self, at: usize) -> Option<&[u8]> {
        match self.0.get(at)? {
            Value::Blob(value) => Some(value),
            _ => None,
        }
    }
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    name.into()
}

/// 文件头的第 18 字节为读取格式版本，2 表示 WAL
fn uses_wal(path: &Path) -> bool {
    read(path, 0, 19).is_some_and(|header| header.len() == 19 && header.starts_with(b"SQLite format 3\0") && header[18] == 2)
}

/// 路径写成 SQLite 的地址。Windows 上超过 260 个字符的，SQLite 不会自行处理，须写明 `\\?\`
fn uri(path: &str, windows: bool) -> String {
    let escape = |text: &str| -> String {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte);
        text.bytes().map(|byte| if plain(byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect()
    };
    if !windows || path.starts_with(r"\\?\") {
        return format!("file:{}", escape(path));
    }
    // 另须留出 -wal 与 -shm 的长度
    if path.encode_utf16().count() < 240 {
        let path = path.replace('\\', "/");
        let root = if path.starts_with("//") { "" } else { "/" };
        return format!("file://{root}{}", escape(&path));
    }
    let long = path.replace('/', "\\");
    format!("file:{}", escape(&long.strip_prefix(r"\\").map_or_else(|| format!(r"\\?\{long}"), |share| format!(r"\\?\UNC\{share}"))))
}

/// 数据库文件与其日志的状态；都未变化时无需重新读取
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamps {
    main: Stamp,
    log: Option<Stamp>,
    /// 日志索引的开头，每次提交都会改变。日志写满后从头写起，大小不变，而 Windows 上修改时间也未必更新，因此另看这一项。
    /// 其他系统上修改时间可靠，且本进程关闭该文件会使其他连接的锁失效，因此不读
    index: Option<[u8; 48]>,
}

impl Stamps {
    pub fn of(path: &Path) -> Option<Self> {
        let index = if cfg!(windows) { read(&beside(path, "-shm"), 0, 48).and_then(|bytes| bytes.try_into().ok()) } else { None };
        Some(Stamps { main: Stamp::of(path)?, log: Stamp::of(&beside(path, "-wal")), index })
    }

    pub fn modified(&self) -> Millis {
        self.main.modified.max(self.log.map_or(Millis::MIN, |log| log.modified))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(uri("/home/a b/库?#%.db", false), "file:/home/a%20b/%E5%BA%93%3F%23%25.db");
        assert_eq!(uri(r"C:\Users\a b\x.db", true), "file:///C%3A/Users/a%20b/x.db");
        assert_eq!(uri(r"\\server\share\x.db", true), "file:////server/share/x.db");
        let long = format!(r"C:\{}\x.db", "a".repeat(250));
        assert_eq!(uri(&long, true), format!("file:%5C%5C%3F%5CC%3A%5C{}%5Cx.db", "a".repeat(250)));
        let share = format!(r"\\server\share\{}", "a".repeat(250));
        assert_eq!(uri(&share, true), format!("file:%5C%5C%3F%5CUNC%5Cserver%5Cshare%5C{}", "a".repeat(250)));
    }
}
