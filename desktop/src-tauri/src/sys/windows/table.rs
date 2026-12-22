//! 解析 `NtQuerySystemInformation(SystemProcessInformation)` 的内容：一次调用得到全部进程，含启动时间、CPU、内存与各线程的状态。
//!
//! 微软公布的结构略去了大半字段，因此按偏移读取。以下偏移（64 位）自 Windows Vista 起没有变过，`tests/windows/` 以公开的接口逐项核对。
//! 不调用系统接口，任何系统上都能以构造的内容测试。

use crate::contract::{Millis, ProcessKey};
use crate::sys::ProcessInfo;
use std::collections::{HashMap, HashSet};

/// FILETIME 自 1601 年起，与 Unix 时间相差的秒数
pub const EPOCH: i64 = 11_644_473_600;

/// 一个进程，尚未区分是谁的
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: ProcessKey,
    /// 建立它的进程。对方退出后编号不变，且可能已归他人
    pub creator: u32,
    pub name: String,
    /// 用户与系统时间之和（100 纳秒）
    pub cpu: u64,
    pub private: u64,
    pub committed: u64,
    pub priority: i32,
    pub session: u32,
    /// 为零的已经结束，只是还有句柄没有关闭
    pub threads: u32,
    /// 全部线程都被暂停
    pub suspended: bool,
}

const HEADER: usize = 0x100;
const THREAD: usize = 0x50;

fn read<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..at.checked_add(N)?)?.try_into().ok()
}

pub fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    read(data, at).map(u16::from_le_bytes)
}

pub fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    read(data, at).map(u32::from_le_bytes)
}

pub fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    read(data, at).map(u64::from_le_bytes)
}

/// UTF-16 文字，长度以字节计
pub fn wide(data: &[u8], at: usize, bytes: usize) -> Option<Vec<u16>> {
    Some(data.get(at..at.checked_add(bytes)?)?.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect())
}

/// data 之中的 UNICODE_STRING（64 位）。base 为 data 当初所在的地址，文字的指针据此换算；指向别处的为 `None`
pub fn text_at(data: &[u8], at: usize, base: u64) -> Option<Vec<u16>> {
    let (bytes, address) = (usize::from(u16_at(data, at)?), u64_at(data, at + 8)?);
    if bytes == 0 {
        return Some(vec![]);
    }
    wide(data, usize::try_from(address.checked_sub(base)?).ok()?, bytes)
}

pub fn parse(data: &[u8], base: u64) -> Vec<Entry> {
    let (mut entries, mut at) = (vec![], 0);
    while let Some(entry) = entry(data, at, base) {
        entries.push(entry);
        match u32_at(data, at) {
            Some(next) if next > 0 => at += next as usize,
            _ => break,
        }
    }
    entries
}

fn entry(data: &[u8], at: usize, base: u64) -> Option<Entry> {
    let threads = u32_at(data, at + 0x04)?;
    // 等待原因 5 与 12 都是被暂停
    let suspended = |index: usize| {
        let thread = at + HEADER + index * THREAD;
        u32_at(data, thread + 0x44) == Some(5) && matches!(u32_at(data, thread + 0x48), Some(5 | 12))
    };
    Some(Entry {
        key: ProcessKey { pid: u64_at(data, at + 0x50)? as u32, started: u64_at(data, at + 0x20)? },
        creator: u64_at(data, at + 0x58)? as u32,
        name: String::from_utf16_lossy(&text_at(data, at + 0x38, base).unwrap_or_default()),
        cpu: u64_at(data, at + 0x28)?.saturating_add(u64_at(data, at + 0x30)?),
        private: u64_at(data, at + 0x08)?,
        committed: u64_at(data, at + 0xC8)?,
        priority: u32_at(data, at + 0x48)? as i32,
        session: u32_at(data, at + 0x64)?,
        threads,
        suspended: threads > 0 && (0..threads as usize).all(suspended),
    })
}

/// 去掉 .exe，不分大小写
pub fn bare(name: &str) -> &str {
    match name.len().checked_sub(4) {
        Some(at) if name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".exe") => &name[..at],
        _ => name,
    }
}

pub fn unix_millis(filetime: u64) -> Millis {
    (filetime / 10_000) as i64 - EPOCH * 1000
}

/// 界面页面所在的进程，由网页引擎建立
const PAGE: &str = "msedgewebview2.exe";

/// 列出 mine 认定为本用户的进程。own 为本应用自己，连同其界面的页面都不列出；held 为本应用正暂停着的
pub fn infos(entries: &[Entry], own: u32, held: &HashSet<ProcessKey>, mut mine: impl FnMut(&Entry) -> bool) -> Vec<ProcessInfo> {
    let alive: HashMap<u32, &Entry> = entries.iter().filter(|entry| entry.threads > 0).map(|entry| (entry.key.pid, entry)).collect();
    // 上级退出后其编号可能已归他人，因此只采信更早启动的
    let parent = |entry: &Entry| alive.get(&entry.creator).copied().filter(|parent| parent.key.pid != 0 && parent.key.pid != entry.key.pid && parent.key.started <= entry.key.started);
    let page = |entry: &Entry| {
        let mut current = entry;
        for _ in 0..8 {
            if !current.name.eq_ignore_ascii_case(PAGE) {
                return false;
            }
            match parent(current) {
                Some(parent) if parent.key.pid == own => return true,
                Some(parent) => current = parent,
                None => return false,
            }
        }
        false
    };
    let mine = entries.iter().filter(|entry| entry.threads > 0 && entry.key.pid != own && !page(entry) && mine(entry));
    mine.map(|entry| {
        let parent = parent(entry).map(|parent| parent.key.pid);
        let cpu = entry.cpu.saturating_mul(100);
        ProcessInfo {
            key: entry.key,
            parent,
            group: None,
            name: bare(&entry.name).to_string(),
            started_at: unix_millis(entry.key.started),
            cpu,
            cpu_total: cpu,
            memory: entry.private,
            committed: entry.committed,
            paused: entry.suspended || held.contains(&entry.key),
            // 优先级类“正常”的基准为 8，“低于正常”为 6，“空闲”为 4
            lowered: entry.priority < 8,
            orphaned: parent.is_none(),
        }
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 0x7000_0000;

    struct Fake {
        pid: u32,
        creator: u32,
        started: u64,
        name: &'static str,
        priority: u32,
        /// 各线程的状态与等待原因
        threads: &'static [(u32, u32)],
    }

    const NODE: Fake = Fake { pid: 0, creator: 0, started: 0, name: "node.exe", priority: 8, threads: &[(5, 6), (2, 0)] };

    fn put(data: &mut [u8], at: usize, bytes: &[u8]) {
        data[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// 与系统所给的排列相同：表头、各线程、名称，各项之间按 8 字节对齐
    fn table(items: &[Fake]) -> Vec<u8> {
        let mut data = vec![];
        for (index, item) in items.iter().enumerate() {
            let at = data.len();
            let name: Vec<u8> = item.name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let text = at + HEADER + item.threads.len() * THREAD;
            data.resize((text + name.len()).next_multiple_of(8), 0);
            let next = if index + 1 < items.len() { data.len() - at } else { 0 };
            put(&mut data, at, &(next as u32).to_le_bytes());
            put(&mut data, at + 4, &(item.threads.len() as u32).to_le_bytes());
            put(&mut data, at + 0x08, &1000u64.to_le_bytes());
            put(&mut data, at + 0x20, &item.started.to_le_bytes());
            put(&mut data, at + 0x28, &30u64.to_le_bytes());
            put(&mut data, at + 0x30, &12u64.to_le_bytes());
            put(&mut data, at + 0x38, &(name.len() as u16).to_le_bytes());
            put(&mut data, at + 0x40, &(BASE + text as u64).to_le_bytes());
            put(&mut data, at + 0x48, &item.priority.to_le_bytes());
            put(&mut data, at + 0x50, &u64::from(item.pid).to_le_bytes());
            put(&mut data, at + 0x58, &u64::from(item.creator).to_le_bytes());
            put(&mut data, at + 0x64, &3u32.to_le_bytes());
            put(&mut data, at + 0xC8, &2000u64.to_le_bytes());
            for (index, (state, reason)) in item.threads.iter().enumerate() {
                let thread = at + HEADER + index * THREAD;
                put(&mut data, thread + 0x44, &state.to_le_bytes());
                put(&mut data, thread + 0x48, &reason.to_le_bytes());
            }
            put(&mut data, text, &name);
        }
        data
    }

    #[test]
    fn reads_every_entry() {
        let data = table(&[Fake { pid: 8, started: 50, ..NODE }, Fake { pid: 12, creator: 8, started: 60, name: "整理.exe", threads: &[(5, 5), (5, 12)], ..NODE }]);
        let entries = parse(&data, BASE);
        assert_eq!(entries.len(), 2);
        let first = Entry { key: ProcessKey { pid: 8, started: 50 }, creator: 0, name: "node.exe".into(), cpu: 42, private: 1000, committed: 2000, priority: 8, session: 3, threads: 2, suspended: false };
        assert_eq!(entries[0], first);
        assert!(entries[1].suspended && entries[1].name == "整理.exe");
    }

    #[test]
    fn damaged_content_is_not_followed() {
        let data = table(&[Fake { pid: 8, started: 50, ..NODE }]);
        for length in 0..data.len() {
            parse(&data[..length], BASE);
        }
        assert_eq!(parse(&data, BASE + (1 << 40))[0].name, "", "名称指向别处");
        assert!(parse(&[], BASE).is_empty());
    }

    #[test]
    fn parents_are_checked() {
        let entries = parse(
            &table(&[
                Fake { pid: 10, creator: 4, started: 100, name: "claude.exe", ..NODE },
                Fake { pid: 11, creator: 10, started: 200, name: "bash.exe", threads: &[], ..NODE },
                Fake { pid: 12, creator: 11, started: 210, name: "Node.EXE", priority: 6, ..NODE },
                Fake { pid: 13, creator: 10, started: 220, ..NODE },
                Fake { pid: 14, creator: 13, started: 90, ..NODE },
                Fake { pid: 20, creator: 1, started: 300, name: "other.exe", ..NODE },
            ]),
            BASE,
        );
        let held = HashSet::from([ProcessKey { pid: 13, started: 220 }]);
        let list = infos(&entries, 99, &held, |entry| entry.key.pid != 20);
        let find = |pid: u32| list.iter().find(|info| info.key.pid == pid).unwrap();
        assert_eq!(list.iter().map(|info| info.key.pid).collect::<Vec<_>>(), [10, 12, 13, 14], "已结束的与他人的不列出");
        assert_eq!((find(12).parent, find(12).orphaned, find(12).name.as_str(), find(12).lowered), (None, true, "Node", true), "上级已结束");
        assert_eq!((find(13).parent, find(13).orphaned, find(13).paused, find(13).lowered), (Some(10), false, true, false));
        assert_eq!((find(14).parent, find(14).paused), (None, false), "编号已归他人");
        assert_eq!((find(13).cpu, find(13).cpu_total, find(13).memory, find(13).committed), (4200, 4200, 1000, 2000));
    }

    #[test]
    fn own_pages_are_left_out() {
        let page = |pid, creator, started| Fake { pid, creator, started, name: "msedgewebview2.exe", ..NODE };
        let entries = parse(&table(&[Fake { pid: 5, started: 1, name: "sessions-helper.exe", ..NODE }, page(6, 5, 2), page(7, 6, 3), Fake { pid: 8, creator: 5, started: 4, ..NODE }, page(9, 8, 5), page(30, 77, 6)]), BASE);
        let pids: Vec<u32> = infos(&entries, 5, &HashSet::new(), |_| true).iter().map(|info| info.key.pid).collect();
        assert_eq!(pids, [8, 9, 30]);
    }

    #[test]
    fn names_and_times() {
        assert_eq!(["claude.exe", "Claude.EXE", ".exe", "a.exec", "整理"].map(bare), ["claude", "Claude", "", "a.exec", "整理"]);
        assert_eq!(unix_millis(116_444_736_000_000_000), 0);
        assert_eq!(unix_millis(116_444_736_000_000_000 + 12_345_678), 1234);
    }
}
