//! 干预记录 `interventions.jsonl`，格式与 macOS 版相同，随备份互通。

use crate::contract::{InterventionKind, Millis, ProcessKey};
use crate::settings::APPLE_EPOCH;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

/// 数据文件夹中的名称
pub const NAME: &str = "interventions.jsonl";

/// 一次已执行的干预。文件中 `date` 为自 2001 年起的秒数、`id` 为大写 UUID、`starts` 为数字，见 DESIGN.md 第 4.2 节
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub id: String,
    pub at: Millis,
    pub kind: InterventionKind,
    /// 会话名称与原因均为中文原文，显示时以 `i18n::recorded` 译出
    pub session: String,
    pub process: String,
    pub pids: Vec<u32>,
    pub starts: Vec<u64>,
    pub memory: u64,
    pub reason: String,
    pub automatic: bool,
}

impl Record {
    pub fn keys(&self) -> Vec<ProcessKey> {
        self.pids.iter().zip(&self.starts).map(|(pid, started)| ProcessKey { pid: *pid, started: *started }).collect()
    }
}

/// 文件中的写法
#[derive(Serialize, Deserialize)]
struct Line {
    id: String,
    date: f64,
    kind: InterventionKind,
    session: String,
    process: String,
    pids: Vec<u32>,
    starts: Vec<u64>,
    memory: u64,
    reason: String,
    automatic: bool,
}

pub struct Log {
    pub path: PathBuf,
}

impl Log {
    /// 最近的 count 条，新的在前；读不出的略去
    pub fn recent(&self, count: usize) -> Vec<Record> {
        let data = std::fs::read(&self.path).unwrap_or_default();
        data.split(|byte| *byte == b'\n').rev().filter(|line| !line.is_empty()).take(count).filter_map(|line| serde_json::from_slice(line).ok()).map(read).collect()
    }

    pub fn append(&self, record: &Record) -> std::io::Result<()> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut options = OpenOptions::new();
        options.read(true).append(true).create(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&self.path)?;
        let mut text = serde_json::to_string(&write(record))?;
        text.push('\n');
        // 上次写到一半时中断的，不与新的一条连在一起
        let mut last = [b'\n'];
        if file.seek(SeekFrom::End(0))? > 0 {
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
        }
        if last != [b'\n'] {
            text.insert(0, '\n');
        }
        file.write_all(text.as_bytes())
    }
}

fn read(line: Line) -> Record {
    let Line { id, date, kind, session, process, pids, starts, memory, reason, automatic } = line;
    Record { id, at: ((date + APPLE_EPOCH) * 1000.0).round() as Millis, kind, session, process, pids, starts, memory, reason, automatic }
}

fn write(record: &Record) -> Line {
    let Record { id, at, kind, session, process, pids, starts, memory, reason, automatic } = record.clone();
    Line { id: id.to_uppercase(), date: at as f64 / 1000.0 - APPLE_EPOCH, kind, session, process, pids, starts, memory, reason, automatic }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(process: &str) -> Record {
        Record {
            id: "0E984725-C51C-4BF4-9960-E1C80E27ABA0".into(),
            at: 1_797_976_509_617,
            kind: InterventionKind::LowerPriority,
            session: "s".into(),
            process: process.into(),
            pids: vec![1, 2],
            starts: vec![134_000_000_000_000_001, 2],
            memory: 3,
            reason: "r".into(),
            automatic: true,
        }
    }

    #[test]
    fn records_are_read_back_newest_first() {
        let folder = std::env::temp_dir().join(format!("sessions-helper-log-{}", uuid::Uuid::new_v4()));
        let log = Log { path: folder.join("inner").join(NAME) };
        assert!(log.recent(5).is_empty());
        for name in ["p0", "p1", "p2"] {
            log.append(&record(name)).unwrap();
        }
        assert_eq!(log.recent(2), [record("p2"), record("p1")], "干预记录可读回，新的在前");
        // 写到一半的一行只影响自己
        OpenOptions::new().append(true).open(&log.path).unwrap().write_all(b"{\"id\":\"").unwrap();
        log.append(&record("p3")).unwrap();
        assert_eq!(log.recent(10).iter().map(|record| record.process.as_str()).collect::<Vec<_>>(), ["p3", "p2", "p1", "p0"]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// 由 macOS 版写出的一行
    #[test]
    fn same_format_as_the_original() {
        let folder = std::env::temp_dir().join(format!("sessions-helper-log-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let line = r#"{"automatic":true,"date":819669309.617,"id":"0E984725-C51C-4BF4-9960-E1C80E27ABA0","kind":"lowerPriority","memory":3,"pids":[1,2],"process":"p","reason":"r","session":"s","starts":[134000000000000001,2]}"#;
        let log = Log { path: folder.join(NAME) };
        std::fs::write(&log.path, line).unwrap();
        assert_eq!(log.recent(1), [record("p")]);
        let written = serde_json::to_value(write(&record("p"))).unwrap();
        let given: serde_json::Value = serde_json::from_str(line).unwrap();
        for (key, value) in given.as_object().unwrap() {
            match key.as_str() {
                "date" => assert!((written["date"].as_f64().unwrap() - value.as_f64().unwrap()).abs() < 1e-3),
                _ => assert_eq!(&written[key], value, "{key}"),
            }
        }
        assert_eq!(written.as_object().unwrap().len(), given.as_object().unwrap().len());
        assert_eq!(log.recent(1)[0].keys()[0], ProcessKey { pid: 1, started: 134_000_000_000_000_001 });
        std::fs::remove_dir_all(folder).unwrap();
    }
}
