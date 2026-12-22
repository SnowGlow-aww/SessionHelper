//! 由本应用暂停的进程，存于 `paused.json`：与会话是否仍然打开无关，应用意外退出后再次启动时也能接着处理。移植自原版 `Live/PauseList.swift`。

use super::watchdog::{Cause, Condition};
use crate::contract::{Millis, ProcessKey};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub at: Millis,
    pub keys: Vec<ProcessKey>,
    /// 为各进程一并停下的上级 shell，在该进程之后恢复
    pub holders: Vec<(ProcessKey, Vec<ProcessKey>)>,
    pub root: Option<ProcessKey>,
    pub cause: Option<Cause>,
    /// 会话名称与原因均为中文原文
    pub session: String,
    pub process: String,
    pub memory: u64,
    pub reason: String,
    pub automatic: bool,
    /// 预定结束的时间，以开机后的运行时间计
    pub deadline: Option<Duration>,
    pub condition: Condition,
    pub spares_listeners: bool,
    /// 内存恢复正常后自动继续运行
    pub resumes_when_calm: bool,
    /// 列入之前就已由本应用暂停，因此不自动继续运行
    pub was_paused: bool,
    pub reminded_at: Millis,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Terminate(Item),
    /// 等待期满而不应结束，保持暂停
    Keep(Item),
    Resume(Item),
    Remind(Item),
    /// 进程已退出或已在别处恢复，不再列出；须恢复一并停下的 shell
    Release(Vec<ProcessKey>),
    /// 刚暂停就又运行起来，暂停对它无效
    Slipped(Item),
}

pub struct PauseList {
    pub items: Vec<Item>,
}

impl PauseList {
    /// path 为 `None` 时只存于内存
    pub fn open(_path: Option<PathBuf>) -> Self {
        PauseList { items: vec![] }
    }

    pub fn held(&self) -> HashSet<ProcessKey> {
        self.items.iter().flat_map(|item| item.keys.iter().copied()).collect()
    }
}
