//! 根据连续采样判断异常，并给出应当采取的干预。只作判断，不执行。移植自原版 `Live/Watchdog.swift`。

use super::attribution::Group;
use crate::contract::{ProcessKey, Watch};
use crate::sys::Load;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::Duration;

/// 时长以运行时间计（休眠期间不计），内存以字节计
#[derive(Clone, Debug, PartialEq)]
pub enum Finding {
    /// 持续增长：起始与当前占用、历时、按目前速度多久后用尽可用内存
    Leak { from: u64, to: u64, span: Duration, exhausted_in: Option<Duration> },
    Leftovers { count: u32, memory: u64 },
    Limit { total: u64, limit: u64 },
    SessionLimit { memory: u64, limit: u64 },
    Shortage { percent: u32, swap: u64 },
    Cpu { percent: f64, cores: u32, span: Duration },
    Gpu { percent: f64, span: Duration },
    /// 结束占用最多的进程后，内存仍然告急
    Elsewhere,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    /// 会话名称的中文原文
    pub session: Option<String>,
    pub process: Option<String>,
    pub root: Option<ProcessKey>,
    pub finding: Finding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation { LowerPriority, Pause, Terminate }

/// 结束进程的前提。先暂停、等待片刻后再结束时，届时须仍然成立
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Condition { #[default] Always, Tight, Critical }

/// 据以处理的设置
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cause { Leak, Leftover, Shortage, SessionLimit, Cpu, Gpu }

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub operation: Operation,
    pub cause: Cause,
    pub root: ProcessKey,
    pub session: String,
    pub process: String,
    pub targets: Vec<ProcessKey>,
    pub memory: u64,
    /// 中文原文，以 `recorded!` 写成
    pub reason: String,
    pub condition: Condition,
    /// 正在监听端口的不结束
    pub spares_listeners: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub notices: Vec<Notice>,
    pub actions: Vec<Action>,
    /// 系统内存吃紧或会话超过上限；系统内存告急
    pub tight: bool,
    pub critical: bool,
    /// 内存状况已恢复正常一分钟以上
    pub calm: bool,
    /// 情况紧急，应缩短采样间隔
    pub urgent: bool,
}

/// 参与判断的一组。会话名称为中文原文
pub struct Watched {
    pub root: ProcessKey,
    pub session: String,
    pub group: Group,
}

#[derive(Default)]
pub struct Watchdog {}

impl Watchdog {
    /// uptime 为开机后的运行时间；held 为已暂停的进程
    pub fn evaluate(&mut self, _groups: &[Watched], _load: &Load, _cores: u32, _options: &Watch, _uptime: Duration, _held: &HashSet<ProcessKey>) -> Outcome {
        Outcome::default()
    }

    /// 用户选择继续运行的，此后不再干预
    pub fn exempt(&mut self, _keys: &[ProcessKey]) {}

    /// 没有执行的决定，重新开始判断
    pub fn release(&mut self, _keys: &[ProcessKey]) {}

    /// 暂停对其无效的，不再尝试暂停
    pub fn cannot_pause(&mut self, _keys: &[ProcessKey]) {}
}
