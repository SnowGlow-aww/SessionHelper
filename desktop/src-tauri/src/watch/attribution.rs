//! 把进程归入会话，并得出各进程的占用。规则见 DESIGN.md 第 8.1 节。

use crate::contract::ProcessKey;
use crate::sys::System;
use std::collections::HashMap;

/// 一个会话进程
#[derive(Clone, Debug, PartialEq)]
pub struct Root {
    pub key: ProcessKey,
    pub session: String,
    /// 能够区分命令与 MCP 服务。目前只有 Claude Code 可以；其他工具的进程一律不视为命令，因而不会自动干预
    pub has_commands: bool,
}

/// 一个进程在采样间隔内的占用
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub key: ProcessKey,
    pub name: String,
    pub parent: Option<u32>,
    /// 百分比，以一个核心为 100
    pub cpu: f64,
    /// 自身与已回收的子进程合计的 CPU；由大量短命子进程完成工作的脚本，自身几乎不占用 CPU
    pub activity: f64,
    pub memory: u64,
    pub committed: u64,
    /// 取不到时为 `None`
    pub gpu: Option<f64>,
    pub is_command: bool,
    pub orphaned: bool,
    pub listening: bool,
    pub paused: bool,
    pub lowered: bool,
}

/// 一个会话进程及其启动的全部进程。cpu 含两次采样之间已结束的进程
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub cpu: f64,
    pub memory: u64,
    pub committed: u64,
    pub gpu: Option<f64>,
    pub processes: Vec<Usage>,
}

/// 相邻两次采样之差得出 CPU 与 GPU，因此首次只有内存。归属逐次记住，不能每次从头推断
pub struct Sampler {}

impl Sampler {
    pub fn new(_system: &System) -> Self {
        Sampler {}
    }

    /// 键为会话进程；`None` 为已关闭的会话所遗留的进程
    pub fn sample(&mut self, _roots: &[Root]) -> HashMap<Option<ProcessKey>, Group> {
        HashMap::new()
    }
}
