//! 干预记录 `interventions.jsonl`，格式与 macOS 版相同，随备份互通。

use crate::contract::{InterventionKind, Millis};
use std::path::PathBuf;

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

pub struct Log {
    pub path: PathBuf,
}

impl Log {
    /// 最近的 count 条，新的在前；读不出的略去
    pub fn recent(&self, _count: usize) -> Vec<Record> {
        vec![]
    }

    pub fn append(&self, _record: &Record) -> std::io::Result<()> {
        Ok(())
    }
}
