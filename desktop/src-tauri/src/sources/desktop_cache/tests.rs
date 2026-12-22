//! LevelDB、Snappy 与 V8 的数据均在此合成，只写出测试所需的部分；各处校验和不予核对，写为零。

use super::super::tests::{modified, now, write, Place};
use super::*;
use std::collections::BTreeSet;
use std::fs;
use std::time::{Duration, Instant};

fn varint(mut value: usize) -> Vec<u8> {
    let mut out = vec![];
    while value > 0x7F {
        out.push(value as u8 & 0x7F | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

fn little(value: u64, count: usize) -> Vec<u8> {
    value.to_le_bytes()[..count].to_vec()
}

/// 固定种子的随机数（SplitMix64），每次运行的结果相同
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// [from, to)
    fn pick(&mut self, from: usize, to: usize) -> usize {
        from + (self.next() % (to - from) as u64) as usize
    }
    fn bytes(&mut self, count: usize) -> Vec<u8> {
        (0..count).map(|_| self.next() as u8).collect()
    }
}

// ───────────── V8 的序列化格式 ─────────────

#[derive(Clone)]
enum V8 {
    Text(String),
    Number(f64),
    Whole(usize),
    No,
    Null,
    Undefined,
    Object(Vec<(&'static str, V8)>),
    List(Vec<V8>),
}

fn text(value: impl Into<String>) -> V8 {
    V8::Text(value.into())
}

#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    /// 双字节文字之前有无补零的次数
    padded: usize,
    unpadded: usize,
}

impl Writer {
    fn new() -> Self {
        Writer { bytes: vec![0xFF, 0x0F], ..Writer::default() }
    }

    fn put(&mut self, value: &V8) {
        match value {
            V8::Text(text) if text.chars().all(|c| u32::from(c) < 256) => {
                self.bytes.push(0x22);
                self.bytes.extend(varint(text.chars().count()));
                self.bytes.extend(text.chars().map(|c| c as u8));
            }
            V8::Text(text) => {
                let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                // 内容须从偶数位置开始
                if (self.bytes.len() + 1 + varint(units.len()).len()) % 2 == 1 {
                    self.bytes.push(0);
                    self.padded += 1;
                } else {
                    self.unpadded += 1;
                }
                self.bytes.push(0x63);
                self.bytes.extend(varint(units.len()));
                self.bytes.extend(units);
            }
            V8::Number(number) => {
                self.bytes.push(0x4E);
                self.bytes.extend(number.to_le_bytes());
            }
            V8::Whole(number) => {
                self.bytes.push(0x49);
                self.bytes.extend(varint(number * 2));
            }
            V8::No => self.bytes.push(0x46),
            V8::Null => self.bytes.push(0x30),
            V8::Undefined => self.bytes.push(0x5F),
            V8::Object(fields) => {
                self.bytes.push(0x6F);
                for (key, value) in fields {
                    self.put(&text(*key));
                    self.put(value);
                }
                self.bytes.push(0x7B);
                self.bytes.extend(varint(fields.len()));
            }
            V8::List(values) => {
                self.bytes.push(0x41);
                self.bytes.extend(varint(values.len()));
                values.iter().for_each(|value| self.put(value));
                self.bytes.extend([0x24, 0]);
                self.bytes.extend(varint(values.len()));
            }
        }
    }
}

fn v8(value: &V8) -> Vec<u8> {
    let mut writer = Writer::new();
    writer.put(value);
    writer.bytes
}

/// 会话列表中的一项，字段与次序同桌面应用的缓存
pub struct Remote {
    id: String,
    title: String,
    status: &'static str,
    life: &'static str,
    updated: String,
}

pub fn remote(id: &str, title: &str) -> Remote {
    Remote { id: id.into(), title: title.into(), status: "running", life: "active", updated: "2026-12-01T08:00:00.000000Z".into() }
}

impl Remote {
    pub fn status(self, status: &'static str) -> Self {
        Remote { status, ..self }
    }
    pub fn life(self, life: &'static str) -> Self {
        Remote { life, ..self }
    }
    fn updated(self, updated: &str) -> Self {
        Remote { updated: updated.into(), ..self }
    }
    fn v8(&self) -> V8 {
        V8::Object(vec![
            ("id", text(&self.id)),
            ("title", text(&self.title)),
            ("session_status", text(self.status)),
            ("lifecycle_status", text(self.life)),
            ("environment_id", text("env_1")),
            ("self_hosted_runner_pool_id", V8::Null),
            ("created_at", text("2026-12-01T00:00:00.000000Z")),
            ("updated_at", text(&self.updated)),
            ("tags", V8::List(vec![text("a")])),
            ("count", V8::Number(1.0)),
        ])
    }
}

fn client_of(sessions: Vec<V8>, before: Vec<V8>) -> V8 {
    let pages = V8::Object(vec![("pages", V8::List(sessions)), ("more", V8::No), ("next", V8::Undefined)]);
    let query = V8::Object(vec![("state", V8::Object(vec![("data", pages), ("dataUpdateCount", V8::Whole(3))])), ("queryKey", V8::List(vec![text("sessions")]))]);
    let queries = before.into_iter().chain([query]).collect();
    V8::Object(vec![("timestamp", V8::Number(1.766e12)), ("buster", text("v1")), ("clientState", V8::Object(vec![("mutations", V8::List(vec![])), ("queries", V8::List(queries))]))])
}

fn client(sessions: &[Remote]) -> V8 {
    client_of(sessions.iter().map(Remote::v8).collect(), vec![])
}

// ───────────── Snappy ─────────────

/// 贪婪查找重复的内容，三种回溯在条件允许时轮流使用。used 记下用到的种类
fn pack_with(bytes: &[u8], used: &mut BTreeSet<&'static str>) -> Vec<u8> {
    fn literal(bytes: &[u8]) -> Vec<u8> {
        if bytes.is_empty() {
            return vec![];
        }
        let count = bytes.len() - 1;
        let extra = [60, 256, 65_536].iter().filter(|limit| count >= **limit).count();
        let head = if extra == 0 { vec![(count << 2) as u8] } else { [vec![((59 + extra) << 2) as u8], little(count as u64, extra)].concat() };
        [head, bytes.to_vec()].concat()
    }
    let (mut out, mut at, mut pending, mut turn) = (varint(bytes.len()), 0, 0, 0);
    let mut seen: HashMap<[u8; 4], usize> = HashMap::new();
    while at + 4 <= bytes.len() {
        let word = bytes[at..at + 4].try_into().unwrap();
        let Some(from) = seen.insert(word, at) else {
            at += 1;
            continue;
        };
        let mut length = 4;
        while at + length < bytes.len() && length < 64 && bytes[from + length] == bytes[at + length] {
            length += 1;
        }
        out.extend(literal(&bytes[pending..at]));
        let back = at - from;
        turn += 1;
        if back < 2048 && (turn % 3 == 0 || length < 12) {
            length = length.min(11);
            out.extend([(1 | (length - 4) << 2 | (back >> 8) << 5) as u8, back as u8]);
            used.insert("一");
        } else if back < 65_536 && turn % 3 != 1 {
            out.push((2 | (length - 1) << 2) as u8);
            out.extend(little(back as u64, 2));
            used.insert("二");
        } else {
            out.push((3 | (length - 1) << 2) as u8);
            out.extend(little(back as u64, 4));
            used.insert("四");
        }
        if back < length {
            used.insert("重叠");
        }
        at += length;
        pending = at;
    }
    out.extend(literal(&bytes[pending..]));
    out
}

fn pack(bytes: &[u8]) -> Vec<u8> {
    pack_with(bytes, &mut BTreeSet::new())
}

#[test]
fn snappy_blocks() {
    let abc = b"abcdefgh".to_vec();
    let with = |head: &[u8], rest: &[u8]| [head, &abc, rest].concat();
    assert_eq!(snappy(&with(&[8, 7 << 2], &[])), Some(abc.clone()));
    assert_eq!(snappy(&[0]), Some(vec![]));
    let long: Vec<u8> = (0..300).map(|index| (index % 251) as u8).collect();
    assert_eq!(snappy(&[varint(100), vec![60 << 2, 99], long[..100].to_vec()].concat()).unwrap(), &long[..100], "长度另占一字节");
    assert_eq!(snappy(&[varint(300), vec![61 << 2, 43, 1], long.clone()].concat()).unwrap(), long, "长度另占两字节");
    assert_eq!(snappy(&with(&[12, 7 << 2], &[1, 8])).unwrap(), b"abcdefghabcd", "一字节距离的回溯");
    assert_eq!(snappy(&with(&[13, 7 << 2], &[4 << 2 | 2, 7, 0])).unwrap(), b"abcdefghbcdef");
    assert_eq!(snappy(&with(&[10, 7 << 2], &[1 << 2 | 3, 2, 0, 0, 0])).unwrap(), b"abcdefghgh");
    assert_eq!(snappy(&[12, 0, 97, 7 << 2 | 1, 1]).unwrap(), [97; 12], "距离小于长度时重叠复制");
    assert_eq!(snappy(&[9, 2 << 2, 97, 98, 99, 5 << 2 | 2, 3, 0]).unwrap(), b"abcabcabc");
    let bad = [
        vec![],
        vec![8],
        with(&[12, 7 << 2], &[1, 0]),
        with(&[12, 7 << 2], &[1, 9]),
        with(&[11, 7 << 2], &[1, 8]),
        with(&[13, 7 << 2], &[1, 8]),
        [vec![8, 7 << 2], abc[..7].to_vec()].concat(),
        vec![8, 60 << 2],
        with(&[12, 7 << 2], &[2, 1]),
        vec![0xFF, 0xFF, 0xFF, 0xFF, 0x7F, 0],
        vec![0xFF; 20],
    ];
    assert!(bad.iter().all(|bytes| snappy(bytes).is_none()), "距离为零或越界、长度不符、内容不全时拒绝");

    let (mut dice, mut used) = (Dice(1), BTreeSet::new());
    for size in [1, 3, 59, 60, 61, 256, 257, 5000, 70_000] {
        let mut bytes = dice.bytes(size);
        for _ in 0..size / 40 {
            // 前后重复的片段，以及一段相同的字节
            let (from, to) = (dice.pick(0, size), dice.pick(0, size));
            let count = dice.pick(1, 91).min(size - from.max(to));
            let piece = if dice.pick(0, 2) == 0 { bytes[from..from + count].to_vec() } else { vec![7; count] };
            bytes[to..to + count].copy_from_slice(&piece);
        }
        assert!(snappy(&pack_with(&bytes, &mut used)) == Some(bytes), "{size}");
    }
    assert_eq!(used, BTreeSet::from(["一", "二", "四", "重叠"]));
}

// ───────────── 会话列表 ─────────────

fn read_list(value: &V8) -> HashMap<String, Entry> {
    sessions(&v8(value))
}

fn titles(list: &HashMap<String, Entry>) -> Vec<(&str, &str)> {
    let mut titles: Vec<_> = list.iter().map(|(id, entry)| (id.as_str(), entry.title.as_str())).collect();
    titles.sort_unstable();
    titles
}

#[test]
fn session_list() {
    let mut writer = Writer::new();
    writer.put(&client(&[
        remote("session_a", "Plain é title"),
        remote("session_bc", "整理文档"),
        remote("session_d", "修复 🐛 与测试").status("idle"),
        remote("session_ef", "等待答复").status("requires_action"),
        remote("session_g", "未知").status("other"),
    ]));
    let list = sessions(&writer.bytes);
    assert_eq!(titles(&list), [("session_a", "Plain é title"), ("session_bc", "整理文档"), ("session_d", "修复 🐛 与测试"), ("session_ef", "等待答复"), ("session_g", "未知")]);
    assert_eq!(["session_a", "session_d", "session_ef", "session_g"].map(|id| list[id].state), [Some(Activity::Busy), Some(Activity::Idle), Some(Activity::Waiting), None]);
    assert!(list.values().all(|entry| !entry.archived));
    for count in 1..=6 {
        writer.put(&remote(&format!("session_{}", "z".repeat(count)), &format!("第 {count} 项")).v8());
    }
    let more = sessions(&writer.bytes);
    assert!((1..=6).all(|count| more[&format!("session_{}", "z".repeat(count))].title == format!("第 {count} 项")));
    assert!(writer.padded > 0 && writer.unpadded > 0, "双字节的文字有无补零都已覆盖");

    let archived = read_list(&client(&[remote("session_a", "甲").status("idle").life("archived"), remote("session_b", "乙").status("archived")]));
    assert!(archived["session_a"].archived && archived["session_b"].archived);
    let pair = || [remote("session_a", "旧名"), remote("session_a", "新名").status("idle").updated("2026-12-01T09:00:00.000000Z")];
    let mut reversed = pair();
    reversed.reverse();
    for list in [pair(), reversed] {
        let found = read_list(&client(&list));
        assert_eq!((found["session_a"].title.as_str(), found["session_a"].state), ("新名", Some(Activity::Idle)), "同一会话出现两次时取更新较晚的，与先后无关");
    }
}

#[test]
fn other_content_is_not_taken_for_sessions() {
    let long = format!("session_{}", "x".repeat(80));
    let noise = || {
        vec![
            V8::Object(vec![("id", text("session_a")), ("name", text("没有标题")), ("nested", V8::Object(vec![("title", text("嵌套的标题"))]))]),
            V8::Object(vec![("id", text("session_x")), ("data", V8::Object(vec![("title", text("嵌套的标题"))]))]),
            V8::Object(vec![("id", text("session_empty")), ("title", text(""))]),
            V8::Object(vec![("id", text("msg_1")), ("title", text("不是会话")), ("text", text("见 session_a 与 session_zz")), ("session_id", text("session_yy")), ("sessionId", text("session_ww"))]),
            V8::Object(vec![("id", text(&long)), ("title", text("编号过长"))]),
            V8::List(vec![text("id"), text("session_vv"), text("\"id\":\"session_uu\",\"title\":\"文字中的 JSON\"")]),
            V8::Object(vec![("id", V8::Number(5.0)), ("title", text("编号为数字"))]),
        ]
    };
    let list = [vec![remote("session_a", "session_b \"id\" session_c").v8()], noise()].concat();
    assert_eq!(titles(&read_list(&client_of(list, noise()))), [("session_a", "session_b \"id\" session_c")]);
    // 文字的内容恰为一个会话写成的字节
    let forged: String = v8(&remote("session_b", "文字中的会话").v8())[3..].iter().map(|byte| char::from(*byte)).collect();
    let list = vec![remote("session_a", &forged).v8(), V8::Object(vec![("id", text("msg_1")), ("text", text(&forged))]), remote("session_c", "其后的会话").v8()];
    assert_eq!(titles(&read_list(&client_of(list, vec![]))), [("session_a", forged.as_str()), ("session_c", "其后的会话")]);
}

/// 每处都像是对象的开头，且其后的内容都可以读下去；若各自从头读起，约需一分钟
#[test]
fn every_byte_is_read_once() {
    let pairs: Vec<u8> = b"\"\x02id\"\x09session_a".repeat(10_000);
    let long: Vec<u8> = (0..20_000usize).rev().flat_map(|index| { let rest = index * 8; [0x22, 2, 105, 100, 0x22, rest as u8 & 0x7F | 0x80, (rest >> 7) as u8 & 0x7F | 0x80, (rest >> 14) as u8] }).collect();
    for bytes in [pairs, long] {
        let start = Instant::now();
        sessions(&bytes);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

// ───────────── LevelDB ─────────────

/// 一次写入；value 为 `None` 表示删除
#[derive(Clone)]
pub struct Change {
    key: Vec<u8>,
    value: Option<Vec<u8>>,
    sequence: u64,
}

const NAME: &str = "react-query-cache";

fn key(database: u8, name: &str, index: u8) -> Vec<u8> {
    [vec![0, database, 1, index, 1], varint(name.len()), name.encode_utf16().flat_map(u16::to_be_bytes).collect()].concat()
}

/// 桌面应用写入的会话列表
pub fn list(sessions: &[Remote], sequence: u64) -> Change {
    let packed = [vec![0xFF, 0x11, 0x02], pack(&v8(&client(sessions)))].concat();
    Change { key: key(5, NAME, 1), value: Some([varint(7), packed].concat()), sequence }
}

fn plain(sessions: &[Remote], sequence: u64) -> Change {
    Change { key: key(5, NAME, 1), value: Some([varint(7), v8(&client(sessions))].concat()), sequence }
}

fn one(title: &str, sequence: u64) -> Change {
    list(&[remote("session_a", title)], sequence)
}

fn other(name: &str, value: Vec<u8>, sequence: u64) -> Change {
    Change { key: key(5, name, 1), value: Some(value), sequence }
}

fn removal(sequence: u64) -> Change {
    Change { key: key(5, NAME, 1), value: None, sequence }
}

/// 日志：每 32 KB 一块，写不下的记录分为首、中、尾几段；块末不足七字节时补零
#[derive(Clone, Default)]
pub struct Log(Vec<u8>);

impl Log {
    fn record(&mut self, content: &[u8]) {
        let (mut at, mut first) = (0, true);
        loop {
            let room = 32_768 - self.0.len() % 32_768;
            if room < 7 {
                self.0.extend(vec![0; room]);
                continue;
            }
            let count = (room - 7).min(content.len() - at);
            let last = at + count == content.len();
            let kind = match (first, last) {
                (true, true) => 1,
                (true, false) => 2,
                (false, true) => 4,
                (false, false) => 3,
            };
            self.0.extend(piece(kind, &content[at..at + count]));
            (at, first) = (at + count, false);
            if last {
                return;
            }
        }
    }

    /// 一批写入；其中各项的序号依次加一
    fn batch(&mut self, sequence: u64, changes: &[Change]) {
        let mut content = [little(sequence, 8), little(changes.len() as u64, 4)].concat();
        for change in changes {
            content.push(change.value.is_some().into());
            content.extend([varint(change.key.len()), change.key.clone()].concat());
            if let Some(value) = &change.value {
                content.extend([varint(value.len()), value.clone()].concat());
            }
        }
        self.record(&content);
    }

    pub fn of(changes: &[Change]) -> Vec<u8> {
        let mut log = Log::default();
        changes.iter().for_each(|change| log.batch(change.sequence, std::slice::from_ref(change)));
        log.0
    }
}

fn piece(kind: u8, content: &[u8]) -> Vec<u8> {
    [vec![0; 4], little(content.len() as u64, 2), vec![kind], content.to_vec()].concat()
}

const MAGIC: [u8; 8] = [0x57, 0xFB, 0x80, 0x8B, 0x24, 0x75, 0x47, 0xDB];

/// 表：数据块、元数据索引块、索引块与页脚
fn table_of(changes: &[Change], compressed: bool, size: usize) -> Vec<u8> {
    type Rows = Vec<(Vec<u8>, Vec<u8>)>;
    fn block(out: &mut Vec<u8>, rows: &Rows, every: usize, compressed: bool) -> Vec<u8> {
        let (mut body, mut restarts, mut last) = (vec![], vec![], vec![]);
        for (index, (key, value)) in rows.iter().enumerate() {
            let mut shared = 0;
            if index % every == 0 {
                restarts.push(body.len());
            } else {
                shared = Iterator::zip(last.iter(), key).take_while(|(a, b)| a == b).count();
            }
            body.extend([varint(shared), varint(key.len() - shared), varint(value.len()), key[shared..].to_vec(), value.clone()].concat());
            last.clone_from(key);
        }
        if restarts.is_empty() {
            restarts.push(0);
        }
        restarts.iter().for_each(|at| body.extend(little(*at as u64, 4)));
        body.extend(little(restarts.len() as u64, 4));
        let stored = if compressed { pack(&body) } else { body };
        let handle = [varint(out.len()), varint(stored.len())].concat();
        out.extend(stored);
        out.extend([compressed.into(), 0, 0, 0, 0]);
        handle
    }
    let mut sorted = changes.to_vec();
    sorted.sort_by(|a, b| a.key.cmp(&b.key).then(b.sequence.cmp(&a.sequence)));
    let rows = sorted.into_iter().map(|change| ([change.key, little(change.sequence << 8 | u64::from(change.value.is_some()), 8)].concat(), change.value.unwrap_or_default()));
    let (mut out, mut index, mut group) = (vec![], Rows::new(), Rows::new());
    for row in rows {
        let last = row.0.clone();
        group.push(row);
        if group.iter().map(|(key, value)| key.len() + value.len()).sum::<usize>() >= size {
            index.push((last, block(&mut out, &std::mem::take(&mut group), 16, compressed)));
        }
    }
    if let Some((last, _)) = group.last().cloned() {
        index.push((last, block(&mut out, &group, 16, compressed)));
    }
    let handles = [block(&mut out, &vec![], 1, false), block(&mut out, &index, 1, compressed)].concat();
    let padding = vec![0; 40 - handles.len()];
    [out, handles, padding, MAGIC.to_vec()].concat()
}

pub fn table_with(changes: &[Change]) -> Vec<u8> {
    table_of(changes, true, 4096)
}

/// 一处合成的桌面应用数据目录
pub struct Profile(pub Place);

impl Profile {
    pub fn new() -> Self {
        let place = Place::new();
        fs::create_dir_all(place.join("IndexedDB/https_claude.ai_0.indexeddb.leveldb")).unwrap();
        Profile(place)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join("IndexedDB/https_claude.ai_0.indexeddb.leveldb").join(name)
    }
    pub fn put(&self, name: &str, bytes: &[u8]) {
        write(&self.path(name), bytes);
    }
    /// age 为修改时间距今的秒数
    fn put_aged(&self, name: &str, bytes: &[u8], age: f64) {
        self.put(name, bytes);
        modified(&self.path(name), -age);
    }
    fn remove(&self, name: &str) {
        fs::remove_file(self.path(name)).unwrap();
    }
    fn blob(&self, path: &str, bytes: &[u8], age: f64) {
        let path = self.0.join("IndexedDB/https_claude.ai_0.indexeddb.blob").join(path);
        write(&path, bytes);
        modified(&path, -age);
    }
    fn cache(&self) -> DesktopCache {
        DesktopCache::new(vec![self.0.to_path_buf()])
    }
    /// 不沿用先前读到的内容
    fn read(&self) -> HashMap<String, Entry> {
        self.cache().entries(now())
    }
    fn title(&self) -> Option<String> {
        self.read().remove("session_a").map(|entry| entry.title)
    }
}

fn some(title: &str) -> Option<String> {
    Some(title.into())
}

#[test]
fn logs() {
    let (mut dice, profile) = (Dice(2), Profile::new());
    assert!(profile.read().is_empty(), "没有缓存文件时为空");
    // 块末的余量不同时，分别为写不下片段头、恰好写下一个空片段，以及只写下几个字节
    for room in 0..=10 {
        let mut log = Log::default();
        let filler = 32_768 - room - 7 - 8 - 4 - 1 - 1 - key(5, "filler", 1).len() - 3;
        log.batch(1, &[other("filler", dice.bytes(filler), 0)]);
        assert_eq!(log.0.len(), 32_768 - room);
        log.batch(2, &[one(&format!("跨块 {room}"), 0)]);
        profile.put("000004.log", &log.0);
        assert_eq!(profile.title(), some(&format!("跨块 {room}")));
    }
    let mut wide = Log::default();
    let long = client_of(vec![remote("session_a", "占用数块").v8()], vec![text("填充".repeat(30_000))]);
    let value = Change { key: key(5, NAME, 1), value: Some([varint(7), v8(&long)].concat()), sequence: 0 };
    wide.batch(1, &[other("before", dice.bytes(100), 0), value, other("after", dice.bytes(50_000), 0)]);
    profile.put("000004.log", &wide.0);
    assert!(wide.0.len() > 5 * 32_768);
    assert_eq!(profile.title(), some("占用数块"), "一批中有数项，且一项占用数块");

    let index = Change { key: key(5, NAME, 2), value: Some(vec![1]), sequence: 9 };
    profile.put("000004.log", &Log::of(&[one("一", 3), one("二", 8), index, other("react-query-cachf", vec![1], 10)]));
    assert_eq!(profile.title(), some("二"), "多次写入时取序号最大的，且不受其他键影响");
    profile.put("000009.log", &Log::of(&[one("后一个日志", 20)]));
    profile.put("000010.log", &Log::of(&[other("unrelated", vec![1], 30)]));
    assert_eq!(profile.title(), some("后一个日志"), "有数个文件时取序号最大的");
    // 不得打开的文件
    profile.put("LOCK", b"x");
    assert_eq!(profile.title(), some("后一个日志"));
}

/// 残缺的记录：若仍采用，读到的会是“残缺”
#[test]
fn incomplete_logs() {
    let profile = Profile::new();
    let (good, partial) = (Log::of(&[one("完整", 1)]), Log::of(&[one("残缺", 2)]));
    let body = &partial[7..];
    let mut broken = [good.clone(), piece(2, &body[..100]), piece(9, &[])].concat();
    broken.resize(32_768, 0);
    broken.extend(piece(4, &body[100..]));
    let mut unknown = Log::of(&[removal(2)]);
    unknown[7 + 12] = 5;
    for (what, bytes) in [("缺少开头", [good.clone(), piece(4, body)].concat()), ("中间有误", broken), ("类型不明", [good.clone(), unknown].concat()), ("尚未写完", [&good, &partial[..partial.len() - 1]].concat())] {
        profile.put("000004.log", &bytes);
        assert_eq!(profile.title(), some("完整"), "{what}");
    }
}

#[test]
fn tables() {
    let mut dice = Dice(2);
    let fill: Vec<Change> = (0..400).map(|index| other(&format!("query-{index}"), [format!("相同的开头 {index}").into_bytes(), dice.bytes(20)].concat(), 100 + index)).collect();
    for compressed in [true, false] {
        let profile = Profile::new();
        let newer = if compressed { one("表中新", 50) } else { plain(&[remote("session_a", "表中新")], 50) };
        let bytes = table_of(&[fill.clone(), vec![one("表中旧", 5), newer]].concat(), compressed, 4096);
        profile.put("000005.ldb", &bytes);
        assert!(bytes.len() > 3 * 4096);
        assert_eq!(profile.title(), some("表中新"), "有数个数据块，同一键取序号最大的");
        profile.put("000003.ldb", &table_of(&[one("另一表", 60)], compressed, 4096));
        assert_eq!(profile.title(), some("另一表"), "有数个文件时取序号最大的，与文件名无关");
        profile.put("000006.log", &Log::of(&[other("unrelated", vec![1], 600)]));
        assert_eq!(profile.title(), some("另一表"), "日志中没有时取自表");
        profile.put("000006.log", &Log::of(&[one("日志", 700)]));
        assert_eq!(profile.title(), some("日志"), "日志中的比表中的新");
        profile.put("000006.log", &Log::of(&[removal(700)]));
        assert!(profile.read().is_empty(), "日志中已删除时不再采用表中的旧内容");
        profile.remove("000006.log");
        profile.put("000003.ldb", &table_of(&[removal(60)], compressed, 4096));
        assert!(profile.read().is_empty(), "表中已删除时不再采用较早的内容");
    }
}

#[test]
fn updates() {
    let (profile, start) = (Profile::new(), now());
    let after = |seconds: i64| start + seconds * 1000;
    let log = |changes: &[Change], age: f64| profile.put_aged("000004.log", &Log::of(changes), age);
    log(&[one("原名", 1)], 0.0);
    let mut cache = profile.cache();
    let mut read = |now: Millis| cache.entries(now).remove("session_a").map(|entry| (entry.title, entry.state)).unwrap();
    assert_eq!(read(start), ("原名".into(), Some(Activity::Busy)));
    let renamed = || list(&[remote("session_a", "改名").status("idle")], 2);
    log(&[one("原名", 1), renamed()], 0.0);
    assert_eq!(read(after(5)).0, "原名", "十秒以内不重复查看");
    assert_eq!(read(after(10)).0, "改名");
    assert_eq!(read(after(915)), ("改名".into(), None), "十五分钟未更新时状态为空，名称仍在");
    log(&[renamed(), other("unrelated", vec![1], 3)], -920.0);
    assert_eq!(read(after(926)), ("改名".into(), Some(Activity::Idle)), "恢复更新后重新给出状态");
    log(&[one("再次改名", 3)], 0.0);
    assert_eq!(read(after(-3600)).0, "再次改名", "系统时间调回后照常更新");
    log(&[renamed()], 1000.0);
    let found = &profile.read()["session_a"];
    assert_eq!((found.title.as_str(), found.state), ("改名", None), "启动时缓存已较旧：只有名称");
}

/// Windows 上写入方关闭文件之前，修改时间可能没有更新：见到内容增加即算更新过
#[test]
fn growing_files_count_as_fresh() {
    let (profile, start) = (Profile::new(), now());
    profile.put_aged("000004.log", &Log::of(&[one("甲", 1)]), 5000.0);
    let mut cache = profile.cache();
    assert_eq!(cache.entries(start)["session_a"].state, None);
    profile.put_aged("000004.log", &Log::of(&[one("甲", 1), one("乙", 2)]), 5000.0);
    let found = cache.entries(start + 11_000);
    assert_eq!((found["session_a"].title.as_str(), found["session_a"].state), ("乙", Some(Activity::Busy)));
}

#[test]
fn tables_being_written() {
    let (profile, start) = (Profile::new(), now());
    let after = |steps: i64| start + steps * 11_000;
    let full = table_with(&[one("新表", 9)]);
    profile.put("000003.ldb", &table_with(&[one("旧表", 2)]));
    profile.put("000005.ldb", &full[..full.len() / 2]);
    let mut cache = profile.cache();
    assert_eq!(cache.entries(start)["session_a"].title, "旧表", "尚未写完的表暂不采用");
    profile.put("000005.ldb", &full);
    assert_eq!(cache.entries(after(1))["session_a"].title, "新表", "该表写完后采用");
    profile.remove("000003.ldb");
    profile.remove("000005.ldb");
    assert_eq!(cache.entries(after(2))["session_a"].title, "新表", "文件暂时读不到时沿用已知的名称");
}

/// 文件没有变化时不重复读取：改写内容而保持大小与修改时间不变，读到新内容即说明又读了一次
#[test]
fn unchanged_files_are_not_read_again() {
    let (profile, start) = (Profile::new(), now());
    let (hidden, shown) = (Log::of(&[Change { key: key(5, "react-query-cachf", 1), ..one("甲", 1) }]), Log::of(&[one("甲", 1)]));
    profile.put_aged("000004.log", &hidden, 60.0);
    let path = profile.path("000004.log");
    let time = fs::metadata(&path).unwrap().modified().unwrap();
    let mut cache = profile.cache();
    assert!(cache.entries(start).is_empty());
    profile.put("000004.log", &shown);
    fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
    assert_eq!(hidden.len(), shown.len());
    assert!(cache.entries(start + 11_000).is_empty());
    assert_eq!(profile.title(), some("甲"));
}

/// 列出文件之后、读取之前，日志可能已合并为表并删除，也可能一时不能共享；以没有读取权限与失效的链接代替
#[cfg(unix)]
#[test]
fn files_that_cannot_be_read() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    // 以 root 运行时权限不起作用
    let probe = Place::new();
    write(&probe.join("x"), "x");
    fs::set_permissions(probe.join("x"), fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(probe.join("x")).is_ok() {
        return;
    }
    let (profile, start) = (Profile::new(), now());
    let after = |steps: i64| start + steps * 11_000;
    let allow = |name: &str, mode: u32| fs::set_permissions(profile.path(name), fs::Permissions::from_mode(mode)).unwrap();
    let mut cache = profile.cache();
    let mut read = |now: Millis| cache.entries(now).remove("session_a").map(|entry| entry.title);
    profile.put("000003.ldb", &table_with(&[one("旧名", 2)]));
    profile.put("000004.log", &Log::of(&[one("新名", 9)]));
    read(start);
    profile.put("000004.log", &Log::of(&[one("新名", 9), one("再次改名", 10)]));
    allow("000004.log", 0);
    assert_eq!(read(after(1)), some("新名"), "日志一时读不到时，不退回到表中的旧名称");
    allow("000004.log", 0o600);
    assert_eq!(read(after(2)), some("再次改名"), "日志恢复可读后，即使没有变化也会再读");
    profile.remove("000004.log");
    symlink(profile.path("missing"), profile.path("000004.log")).unwrap();
    assert_eq!(read(after(3)), some("再次改名"), "日志在列出后消失时，不退回到表中的旧名称");

    let profile = Profile::new();
    profile.put("000003.ldb", &table_with(&[one("旧名", 2)]));
    let allow = |mode: u32| fs::set_permissions(profile.path("000003.ldb"), fs::Permissions::from_mode(mode)).unwrap();
    allow(0);
    let mut cache = profile.cache();
    assert!(cache.entries(start).is_empty());
    allow(0o600);
    assert_eq!(cache.entries(after(1))["session_a"].title, "旧名", "表恢复可读后会再读");
}

#[test]
fn sessions_that_disappear() {
    let (profile, start) = (Profile::new(), now());
    let mut cache = profile.cache();
    let full = || list(&[remote("session_a", "甲"), remote("session_b", "乙").life("archived"), remote("session_c", "丙")], 1);
    let short = || list(&[remote("session_c", "丙").status("idle").updated("2026-12-02T08:00:00.000000Z")], 2);
    profile.put("000004.log", &Log::of(&[full()]));
    assert_eq!(cache.entries(start)["session_a"].state, Some(Activity::Busy));
    profile.put("000004.log", &Log::of(&[full(), short()]));
    let left = cache.entries(start + 11_000);
    assert_eq!((left["session_a"].title.as_str(), left["session_a"].state, left["session_b"].archived, left["session_c"].state), ("甲", None, true, Some(Activity::Idle)), "不再列于其中的会话只保留名称与是否归档");
    profile.put("000004.log", &Log::of(&[full(), short(), removal(3)]));
    let last = cache.entries(start + 22_000);
    assert_eq!((last["session_c"].title.as_str(), last["session_c"].state, last.len()), ("丙", None, 3), "缓存已删除后只保留名称，不再给出状态");
}

#[test]
fn values_kept_in_separate_files() {
    let profile = Profile::new();
    let pointer = |size: usize, sequence: u64| Change { key: key(0x1A, NAME, 1), value: Some([varint(300), vec![0xFF, 0x11, 0x01], varint(size), varint(0)].concat()), sequence };
    let content = |title: &str| v8(&client(&[remote("session_a", title)]));
    let (whole, packed) = (content("另存为文件"), [vec![0xFF, 0x11, 0x02], pack(&content("另存且压缩"))].concat());
    profile.blob("1a/00/1", &whole, 0.0);
    profile.blob("1a/00/2", &packed, 0.0);
    profile.put("000004.log", &Log::of(&[pointer(whole.len(), 1)]));
    assert_eq!(profile.title(), some("另存为文件"));
    profile.put("000004.log", &Log::of(&[pointer(packed.len(), 2)]));
    assert_eq!(profile.title(), some("另存且压缩"));
    let (first, second) = (content("甲甲"), content("乙乙"));
    assert_eq!(first.len(), second.len());
    profile.blob("1a/00/3", &first, 5.0);
    profile.blob("1a/01/104", &second, 100.0);
    profile.blob("5/00/1", &second, 0.0);
    profile.put("000004.log", &Log::of(&[pointer(first.len(), 3)]));
    assert_eq!(profile.title(), some("甲甲"), "大小相同时取最近写入的，且不取其他库的文件");
    let (mut cache, start) = (profile.cache(), now());
    cache.entries(start);
    profile.put("000004.log", &Log::of(&[pointer(12_345, 4)]));
    assert_eq!(cache.entries(start + 11_000)["session_a"].title, "甲甲", "找不到该文件时沿用已知的名称");
    assert!(profile.read().is_empty());
}

#[test]
fn several_profiles() {
    let (first, second) = (Profile::new(), Profile::new());
    first.put("000004.log", &Log::of(&[list(&[remote("session_a", "较新").updated("2026-12-02T00:00:00Z"), remote("session_b", "只在此处")], 1)]));
    second.put("000004.log", &Log::of(&[list(&[remote("session_a", "较旧"), remote("session_c", "另一处")], 9)]));
    for folders in [[&first, &second], [&second, &first]] {
        let mut cache = DesktopCache::new(folders.map(|profile| profile.0.to_path_buf()).into());
        assert_eq!(titles(&cache.entries(now())), [("session_a", "较新"), ("session_b", "只在此处"), ("session_c", "另一处")]);
    }
}

// ───────────── 损坏的内容与耗时 ─────────────

#[test]
fn damaged_files() {
    let mut dice = Dice(3);
    let all: Vec<Remote> = (0..6).map(|index| remote(&format!("session_{index}"), &if index % 2 == 0 { format!("标题 {index}") } else { format!("title {index}") })).collect();
    let content = v8(&client(&all));
    let packed = pack(&content);
    let mut log = Log::default();
    log.batch(1, &[other("filler", dice.bytes(32_700), 0)]);
    log.batch(2, &[list(&all, 0), other("after", dice.bytes(40), 0)]);
    let few: Vec<Change> = (0..20).map(|index| other(&format!("q{index}"), dice.bytes(12), index)).chain([list(&all, 50), plain(&all, 40)]).collect();
    type Read = fn(&[u8]) -> Option<Item>;
    let files: [(Read, Vec<u8>); 4] =
        [(super::log, log.0), (super::log, Log::of(&[list(&all, 2)])), (super::table, table_of(&few, true, 600)), (super::table, table_of(&few, false, 600))];
    let cache = Cache::new(Path::new("不存在"));
    let count = |read: Read, bytes: &[u8]| read(bytes).and_then(|item| cache.open(&item)).map_or(0, |value| sessions(&value).len());

    let mut harm = |bytes: &[u8]| {
        let mut bytes = bytes.to_vec();
        for _ in 0..dice.pick(1, 5) {
            if bytes.is_empty() {
                break;
            }
            let at = dice.pick(0, bytes.len());
            match dice.pick(0, 7) {
                0 => bytes.truncate(at),
                1 => bytes[at] = [0, 0x7F, 0x80, 0xFF][dice.pick(0, 4)],
                2 => bytes[at] ^= 1 << dice.pick(0, 8),
                3 => {
                    let size = dice.pick(1, 13);
                    let more = dice.bytes(size);
                    bytes.splice(at..at, more);
                }
                4 => drop(bytes.drain(at..(at + dice.pick(1, 13)).min(bytes.len()))),
                5 => (at..(at + 10).min(bytes.len())).for_each(|index| bytes[index] = 0xFF),
                _ => bytes[at] = dice.next() as u8,
            }
        }
        bytes
    };
    let (mut intact, mut lost) = (0, 0);
    for (read, bytes) in &files {
        assert_eq!(count(*read, bytes), 6, "未损坏时可以读出");
        for _ in 0..1500 {
            if count(*read, &harm(bytes)) == 6 { intact += 1 } else { lost += 1 }
        }
        // 页脚与末尾的几块最易越界，逐字节截断与改写
        for cut in 1..=bytes.len().min(120) {
            count(*read, &bytes[..bytes.len() - cut]);
            let mut changed = bytes.clone();
            changed[bytes.len() - cut] = 0xFF;
            count(*read, &changed);
        }
    }
    assert!(intact > 100 && lost > 100, "仍可读出 {intact} 次，读不出 {lost} 次");
    for _ in 0..4000 {
        snappy(&harm(&packed));
        sessions(&harm(&content));
    }
    for _ in 0..2000 {
        let size = dice.pick(0, 201);
        let noise = dice.bytes(size);
        snappy(&noise);
        sessions(&noise);
    }

    // 页脚所指的索引块恰好止于文件末尾、超出末尾，或起于末尾；标识不符
    let sound = &files[3].1;
    let body = sound.len() - 48;
    for (at, size) in [(0, sound.len()), (10, sound.len() - 10), (sound.len() - 1, 1), (sound.len() - 1, 0), (sound.len(), 0), (body, usize::MAX - body), (usize::MAX, usize::MAX)] {
        let handles = [vec![0, 0], varint(at), varint(size)].concat();
        let footer = [&sound[..body], &handles, &vec![0; 40 - handles.len()], &MAGIC].concat();
        assert_eq!(count(super::table, &footer), 0, "{at} 起 {size} 字节");
    }
    let mut marked = sound.clone();
    *marked.last_mut().unwrap() = 0;
    assert_eq!(count(super::table, &marked), 0, "页脚标识不符的表不采用");
}

/// 日志至多约 4 MB；其中会话列表写入数十次，其余为别的内容。未经优化的构建较慢，限度放宽
#[test]
fn reading_is_quick() {
    let (mut dice, mut log) = (Dice(4), Log::default());
    let noise = other("noise", dice.bytes(60_000), 0);
    let many: Vec<Remote> = (0..200).map(|index| remote(&format!("session_{index}"), &format!("会话 {index}")).updated(&format!("2026-12-01T08:00:00.{}Z", 100_000 + index))).collect();
    let sessions = list(&many, 0);
    for index in 0..60 {
        log.batch(index, std::slice::from_ref(if index % 2 == 0 { &sessions } else { &noise }));
    }
    while log.0.len() < 4 << 20 {
        log.batch(100, std::slice::from_ref(&noise));
    }
    let profile = Profile::new();
    profile.put("000004.log", &log.0);
    let (mut cache, start) = (profile.cache(), Instant::now());
    assert_eq!(cache.entries(now()).len(), 200);
    let first = start.elapsed();
    let start = Instant::now();
    for step in 1..=50 {
        cache.entries(now() + step * 11_000);
    }
    let still = start.elapsed() / 50;
    println!("4 MB 日志：首次 {first:?}，无变化 {still:?}");
    assert!(first < Duration::from_secs(5) && still < Duration::from_millis(100));
}
