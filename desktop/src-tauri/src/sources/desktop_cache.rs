//! 从 Claude 桌面应用在本机的缓存中得出云端会话现在的名称与状态。全程只读。
//!
//! 派出云端会话时，本机的记录只写下当时的标题；之后改名、归档或运行结束都不再写回。桌面应用把会话列表缓存在自己的 IndexedDB 中，
//! 存储为 LevelDB：最近的写入在 `*.log`，较早的在 `*.ldb`。这里只查找会话列表所在的一项，且只取其中的编号、名称与状态。
//! 不得打开其中的 `LOCK`；遇到共享冲突时沿用上次的结果。

use super::leveldb::{log, snappy, table, Cursor, Item};
use super::transcript::{names, Stamp};
use crate::contract::{Activity, Millis};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub title: String,
    pub archived: bool,
    /// 桌面应用近来没有更新缓存时为 `None`
    pub state: Option<Activity>,
    updated: String,
}

/// 各数据目录的缓存，各自跟踪
pub struct DesktopCache(Vec<Cache>);

impl DesktopCache {
    /// folders 为桌面应用可能的数据目录，不存在的视同没有内容
    pub fn new(folders: Vec<PathBuf>) -> Self {
        DesktopCache(folders.iter().map(|folder| Cache::new(folder)).collect())
    }

    /// 键为云端会话的编号；同一会话有几份时取更新较晚的
    pub fn entries(&mut self, now: Millis) -> HashMap<String, Entry> {
        let mut result: HashMap<String, Entry> = HashMap::new();
        for (id, entry) in self.0.iter_mut().flat_map(|cache| cache.entries(now)) {
            if result.get(&id).is_none_or(|other| other.updated < entry.updated) {
                result.insert(id, entry);
            }
        }
        result
    }
}

type Stamps = HashMap<String, Stamp>;

struct Cache {
    folder: PathBuf,
    blobs: PathBuf,
    checked: Option<Millis>,
    signature: Stamps,
    /// 最近一次见到文件改变。Windows 上写入方关闭文件之前，修改时间可能没有更新
    changed: Millis,
    /// 读到过的会话，以及最近一次读出的内容的序号；序号未变时不必重新解读
    known: HashMap<String, Entry>,
    sequence: Option<u64>,
    fresh: bool,
    /// 已写成的 *.ldb 不再改变，每个只读一次；正在写入的读不出内容，写完后大小不同，会再读一次
    tables: HashMap<String, (Stamp, Option<Item>)>,
}

impl Cache {
    fn new(folder: &Path) -> Self {
        let base = |suffix: &str| folder.join("IndexedDB").join(format!("https_claude.ai_0.indexeddb.{suffix}"));
        Cache { folder: base("leveldb"), blobs: base("blob"), checked: None, signature: HashMap::new(), changed: 0, known: HashMap::new(), sequence: None, fresh: false, tables: HashMap::new() }
    }

    /// 至多每十秒查看一次，且只在文件有变化时重新读取。
    fn entries(&mut self, now: Millis) -> HashMap<String, Entry> {
        if self.checked.is_none_or(|checked| !(0..10_000).contains(&(now - checked))) {
            let names: Vec<String> = names(&self.folder).into_iter().filter(|name| name.ends_with(".log") || name.ends_with(".ldb")).collect();
            let stamps: Stamps = names.iter().filter_map(|name| Some((name.clone(), Stamp::of(&self.folder.join(name))?))).collect();
            if self.checked.is_some() && stamps != self.signature {
                self.changed = now;
            }
            self.checked = Some(now);
            let latest = stamps.values().map(|stamp| stamp.modified).max().map(|modified| modified.max(self.changed));
            self.fresh = latest.is_some_and(|latest| now - latest < 900_000);
            // 列出后文件可能随即被合并、删除。有任何一个读不到时不作判断，留待下次，以免退回到较早的内容
            if stamps != self.signature && stamps.len() == names.len() {
                self.refresh(stamps);
            }
        }
        if self.fresh { self.known.clone() } else { stateless(&self.known) }
    }

    fn refresh(&mut self, stamps: Stamps) -> Option<()> {
        let item = self.newest(&stamps)?;
        self.signature = stamps;
        let item = item.filter(|item| self.sequence != Some(item.sequence))?;
        // 列表只含最近更新的几十个；不在其中的，以及缓存已删除或读不出时，只保留名称与是否归档
        self.known = stateless(&self.known);
        self.known.extend(sessions(&self.open(&item)?));
        self.sequence = Some(item.sequence);
        Some(())
    }

    /// 序号最大的即为最近一次写入。日志总是比表新，日志中有时不必再读表。外层 `None` 为有文件读不到
    fn newest(&mut self, stamps: &Stamps) -> Option<Option<Item>> {
        let latest = |items: Vec<Option<Item>>| items.into_iter().flatten().max_by_key(|item| item.sequence);
        let content = |name: &String| std::fs::read(self.folder.join(name)).ok();
        self.tables.retain(|name, (stamp, _)| stamps.get(name) == Some(stamp));
        let logs = stamps.keys().filter(|name| name.ends_with(".log")).map(|name| Some(log(&content(name)?))).collect::<Option<Vec<_>>>()?;
        if let Some(item) = latest(logs) {
            return Some(Some(item));
        }
        for (name, stamp) in stamps.iter().filter(|(name, _)| name.ends_with(".ldb")) {
            if !self.tables.contains_key(name) {
                self.tables.insert(name.clone(), (*stamp, table(&content(name)?)));
            }
        }
        Some(latest(self.tables.values().map(|(_, item)| item.clone()).collect()))
    }

    /// 值的开头为版本号；其后的 FF 11 02 表示经 Snappy 压缩，FF 11 01 表示内容过大、另存为文件。
    fn open(&self, item: &Item) -> Option<Vec<u8>> {
        let plain = |bytes: &[u8]| match bytes.strip_prefix(&[0xFF, 0x11, 0x02]) {
            Some(packed) => snappy(packed),
            None => Some(bytes.to_vec()),
        };
        let mut cursor = Cursor(item.value.as_deref()?);
        cursor.varint()?;
        let Some(rest) = cursor.0.strip_prefix(&[0xFF, 0x11, 0x01]) else { return plain(cursor.0) };
        let size = Cursor(rest).varint()?;
        let base = self.blobs.join(format!("{:x}", item.database));
        let inside = |folder: PathBuf| names(&folder).into_iter().map(move |name| folder.join(name));
        let found = inside(base).flat_map(inside).filter_map(|path| Some((Stamp::of(&path).filter(|stamp| stamp.size == size)?.modified, path))).max()?;
        plain(&std::fs::read(found.1).ok()?)
    }
}

fn stateless(known: &HashMap<String, Entry>) -> HashMap<String, Entry> {
    known.iter().map(|(id, entry)| (id.clone(), Entry { state: None, ..entry.clone() })).collect()
}

/// 列表以 V8 的序列化格式保存。逐个查找 id 为 session_… 的对象，依次读取其后的文字项。
fn sessions(bytes: &[u8]) -> HashMap<String, Entry> {
    const MARK: &[u8] = b"\"\x02id\"";
    let mut result: HashMap<String, Entry> = HashMap::new();
    let mut at = 0;
    while let Some(found) = bytes[at..].windows(MARK.len()).position(|window| window == MARK) {
        // 编号从标记末尾的引号读起
        let mut cursor = Cursor(&bytes[at + found + MARK.len() - 1..]);
        let entry = entry(&mut cursor);
        // 读过的部分不再查找：文字中形似对象的内容不计入，也不会反复读取同一段
        at = bytes.len() - cursor.0.len();
        if let Some((id, entry)) = entry.filter(|(id, entry)| result.get(id).is_none_or(|other| other.updated < entry.updated)) {
            result.insert(id, entry);
        }
    }
    result
}

fn entry(cursor: &mut Cursor) -> Option<(String, Entry)> {
    let id = cursor.text()?;
    let mut fields: HashMap<String, String> = HashMap::new();
    // 遇到嵌套的内容即止；所需的几项都在其前
    while fields.len() < 24 {
        let Some(key) = cursor.text() else { break };
        let Some(value) = cursor.scalar() else { break };
        fields.insert(key, value);
    }
    let title = fields.remove("title").filter(|title| !title.is_empty())?;
    let status = fields.get("session_status").map(String::as_str);
    let entry = Entry {
        title,
        archived: status == Some("archived") || fields.get("lifecycle_status").is_some_and(|life| life == "archived"),
        state: match status {
            Some("running") => Some(Activity::Busy),
            Some("idle") => Some(Activity::Idle),
            Some("requires_action") => Some(Activity::Waiting),
            _ => None,
        },
        updated: fields.remove("updated_at").unwrap_or_default(),
    };
    (id.starts_with("session_") && id.len() < 64).then_some((id, entry))
}

#[cfg(test)]
pub mod tests;
