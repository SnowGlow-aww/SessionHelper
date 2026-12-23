//! 读取各工具写在本机的记录。文件可能有数百 MB，因此只读开头与末尾，之后只读新增部分；末行可能只写到一半。
//!
//! 每次打开、读完即关闭；标准库在 Windows 上打开文件时允许对方读、写与删除。有无新内容以大小判断：
//! 在 Windows 上，写入方关闭文件之前，修改时间可能没有更新。

use super::Millis;
use chrono::{DateTime, NaiveDateTime};
use serde_json::{Map, Value};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub type Object = Map<String, Value>;

// ───────────── 文件的状态 ─────────────

/// 相同即没有变化，不必重新读取
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    /// 所在的卷与文件编号：以改名替换之后与先前不同
    pub identity: (u64, u64),
    pub size: u64,
    pub modified: Millis,
    /// 有的文件系统不记录创建时间
    pub created: Option<Millis>,
    /// 修改时间的原值，精度高于毫秒
    exact: SystemTime,
}

impl Stamp {
    pub fn of(path: &Path) -> Option<Self> {
        let (identity, size, exact, created) = stat(path)?;
        let stamp = Stamp { identity, size, modified: millis(exact), created: created.map(millis), exact };
        #[cfg(any(test, feature = "test-hooks"))]
        let stamp = testing::adjusted(path, stamp);
        Some(stamp)
    }
}

type Stat = ((u64, u64), u64, SystemTime, Option<SystemTime>);

#[cfg(unix)]
fn stat(path: &Path) -> Option<Stat> {
    use std::os::unix::fs::MetadataExt;
    let found = std::fs::metadata(path).ok()?;
    Some(((found.dev(), found.ino()), found.len(), found.modified().ok()?, found.created().ok()))
}

/// 文件夹中列出的大小与时间可能是旧的，因此打开后查询；只取属性，不读内容
#[cfg(windows)]
fn stat(path: &Path) -> Option<Stat> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES};
    let file = std::fs::OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path).ok()?;
    // SAFETY: 全部为整数，全零有效
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: 句柄在 file 存续期间有效，info 为本函数所有
    if unsafe { GetFileInformationByHandle(file.as_raw_handle().cast(), &mut info) } == 0 {
        return None;
    }
    let found = file.metadata().ok()?;
    let number = u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow);
    Some(((info.dwVolumeSerialNumber.into(), number), found.len(), found.modified().ok()?, found.created().ok()))
}

fn millis(time: SystemTime) -> Millis {
    match time.duration_since(UNIX_EPOCH) {
        Ok(past) => past.as_millis() as Millis,
        Err(before) => -(before.duration().as_millis() as Millis),
    }
}

/// 文件夹中的名称，按字符编码排序；不存在或读不到时为空
pub fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder).into_iter().flatten().filter_map(|entry| entry.ok()?.file_name().into_string().ok()).collect();
    names.sort_unstable();
    names
}

// ───────────── 内容 ─────────────

/// [from, to) 的内容；文件此时已变短的，只有其中一部分
pub fn read(path: &Path, from: u64, to: u64) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    if from > 0 {
        file.seek(SeekFrom::Start(from)).ok()?;
    }
    let mut bytes = Vec::with_capacity(to.saturating_sub(from) as usize);
    file.take(to.saturating_sub(from)).read_to_end(&mut bytes).ok()?;
    #[cfg(any(test, feature = "test-hooks"))]
    testing::count(bytes.len());
    Some(bytes)
}

/// 以换行结尾的各行，以及它们占用的字节数；末尾不完整的一行留待下次。cut 为真表示从中间读起，第一行多半不完整，略去。
/// 空行与不是 UTF-8 的行不在其中
pub fn lines(bytes: &[u8], cut: bool) -> (Vec<&str>, u64) {
    let Some(end) = bytes.iter().rposition(|byte| *byte == b'\n') else { return (vec![], 0) };
    let lines = bytes[..end].split(|byte| *byte == b'\n').skip(cut.into()).filter(|line| !line.is_empty());
    (lines.filter_map(|line| std::str::from_utf8(line).ok()).collect(), end as u64 + 1)
}

pub fn json(line: &str) -> Option<Object> {
    match serde_json::from_str(line).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// 不为空的文字
pub fn text<'a>(object: &'a Object, key: &str) -> Option<&'a str> {
    object.get(key)?.as_str().filter(|text| !text.is_empty())
}

pub fn is_true(object: &Object, key: &str) -> bool {
    object.get(key).and_then(Value::as_bool) == Some(true)
}

/// 毫秒数；零与负数视同没有
pub fn time(object: &Object, key: &str) -> Option<Millis> {
    object.get(key)?.as_f64().filter(|value| *value > 0.0).map(|value| value as Millis)
}

/// 2026-12-22T12:36:01.295Z 或 2026-12-22 12:36:01.295357+00:00；没有写明时差的为 UTC
pub fn iso(text: &str) -> Option<Millis> {
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Some(time.timestamp_millis());
    }
    let plain = text.get(..19)?.replace('T', " ");
    Some(NaiveDateTime::parse_from_str(&plain, "%Y-%m-%d %H:%M:%S").ok()?.and_utc().timestamp_millis())
}

/// 一行中标明的时刻，不必解析整行。引号在文字中会写作 \"，因此不会误取正文
pub fn stated(line: &str) -> Option<Millis> {
    iso(field(line, "\"timestamp\":\"")?)
}

/// 标记之后、下一个引号、逗号或右括号之前的内容
pub fn field<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = &line[line.find(marker)? + marker.len()..];
    Some(&rest[..rest.find(['"', ',', '}'])?])
}

/// 记录中第一个标明的时刻，用于文件系统没有创建时间时代替它
pub fn first_time(path: &Path) -> Option<Millis> {
    [64 << 10, 1 << 20].into_iter().find_map(|window| lines(&read(path, 0, window)?, false).0.into_iter().find_map(stated))
}

// ───────────── 跟踪 ─────────────

/// 由各行得出内容的记录
pub trait Record {
    /// 将从更早处重新读起
    fn restart(&mut self) {}
    fn take(&mut self, line: &str);
    /// 所需的内容已经齐全，不必再往前读
    fn satisfied(&self) -> bool {
        true
    }
}

/// 一份只追加的记录读到何处
#[derive(Default)]
pub struct Follower {
    identity: Option<(u64, u64)>,
    offset: u64,
}

/// 由末尾向前读取的长度，逐级加大
const WINDOWS: [u64; 3] = [256 << 10, 2 << 20, 16 << 20];
/// 新增的内容多于此数时，改为只读末尾
const FORWARD: u64 = 8 << 20;

impl Follower {
    /// 是否为另一份文件，或已被截短；是则从头读起，由调用方清除已知的内容
    pub fn replaced(&mut self, stamp: &Stamp) -> bool {
        if self.identity == Some(stamp.identity) && stamp.size >= self.offset {
            return false;
        }
        (self.identity, self.offset) = (Some(stamp.identity), 0);
        true
    }

    /// 首次只读末尾，之后只读新增的
    pub fn tail(&mut self, path: &Path, stamp: &Stamp, record: &mut impl Record) {
        if self.offset > 0 && stamp.size.saturating_sub(self.offset) <= FORWARD {
            return self.forward(path, stamp, record);
        }
        for window in WINDOWS {
            let start = stamp.size.saturating_sub(window);
            let Some(bytes) = read(path, start, stamp.size) else { return };
            let (lines, used) = lines(&bytes, start > 0);
            record.restart();
            lines.into_iter().for_each(|line| record.take(line));
            self.offset = start + used;
            if start == 0 || record.satisfied() {
                return;
            }
        }
    }

    /// 读取新增的全部内容
    pub fn forward(&mut self, path: &Path, stamp: &Stamp, record: &mut impl Record) {
        if stamp.size <= self.offset {
            return;
        }
        let Some(bytes) = read(path, self.offset, stamp.size) else { return };
        let (lines, used) = lines(&bytes, false);
        lines.into_iter().for_each(|line| record.take(line));
        self.offset += used;
    }
}

/// 测试中核对读取的字节数，以及代替无法设定的创建时间
#[cfg(any(test, feature = "test-hooks"))]
pub mod testing {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::path::PathBuf;

    thread_local! {
        static READ: Cell<u64> = const { Cell::new(0) };
        static CREATED: RefCell<HashMap<PathBuf, Option<Millis>>> = RefCell::default();
    }

    pub fn count(bytes: usize) {
        READ.set(READ.get() + bytes as u64);
    }

    /// work 执行期间读取的字节数
    pub fn bytes_read(work: impl FnOnce()) -> u64 {
        let before = READ.get();
        work();
        READ.get() - before
    }

    /// 只在当前线程有效；`None` 为文件系统不记录创建时间
    pub fn set_created(path: &Path, created: Option<Millis>) {
        CREATED.with_borrow_mut(|all| all.insert(path.into(), created));
    }

    pub fn adjusted(path: &Path, stamp: Stamp) -> Stamp {
        CREATED.with_borrow(|all| all.get(path).map_or(stamp, |created| Stamp { created: *created, ..stamp }))
    }
}
