//! 性能：各会话的占用、异常的判断与干预。移植自 macOS 版，见 DESIGN.md 第 8.1、8.2 节。
//!
//! [`attribution`] 把进程归入会话并得出占用 → [`watchdog`] 判断异常、给出决定 → [`monitor`] 执行并记录，暂停的列入 [`pauses`]。

pub mod attribution;
pub mod control;
pub mod log;
pub mod monitor;
pub mod pauses;
pub mod watchdog;

pub use monitor::Monitor;

use crate::contract::PerformanceRow;
use crate::sys::Load;

/// 最近一次采样，供手机与托盘取用。与 `PerformanceState` 不同，各行列出全部进程（此时 others 为 0），名称为中文原文：显示时以
/// `i18n::recorded` 译出，因此应答手机时可用其自己的语言
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// 取得两次采样后为真；此前没有 CPU 与 GPU
    pub measured: bool,
    pub load: Load,
    pub cores: u32,
    pub rows: Vec<PerformanceRow>,
}
