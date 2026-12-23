//! 一次扫描所见的进程，以及由此识别会话执行的命令。规则见 DESIGN.md 第 8.1 节。

use crate::contract::Millis;
use crate::sys::{ProcessInfo, Processes, Read};
use std::collections::HashMap;

/// 本用户的全部进程。每次扫描只向系统查询一次，由各来源共用
#[derive(Default)]
pub struct Table {
    list: Vec<ProcessInfo>,
    index: HashMap<u32, usize>,
    children: HashMap<u32, Vec<usize>>,
}

impl Table {
    pub fn new(list: Vec<ProcessInfo>) -> Self {
        let index = list.iter().enumerate().map(|(at, info)| (info.key.pid, at)).collect();
        let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
        for (at, info) in list.iter().enumerate() {
            if let Some(parent) = info.parent.filter(|parent| *parent != info.key.pid) {
                children.entry(parent).or_default().push(at);
            }
        }
        Table { list, index, children }
    }

    pub fn all(&self) -> &[ProcessInfo] {
        &self.list
    }

    pub fn get(&self, pid: u32) -> Option<&ProcessInfo> {
        self.index.get(&pid).map(|at| &self.list[*at])
    }

    pub fn children(&self, pid: u32) -> impl Iterator<Item = &ProcessInfo> {
        self.children.get(&pid).into_iter().flatten().map(|at| &self.list[*at])
    }

    /// 名称（小写）符合条件的
    pub fn named(&self, matches: impl Fn(&str) -> bool) -> Vec<ProcessInfo> {
        self.list.iter().filter(|info| matches(&info.name.to_lowercase())).cloned().collect()
    }

    /// 自身与各级下级进程，至多 200 个
    pub fn family(&self, pid: u32) -> Vec<u32> {
        let (mut family, mut at) = (vec![pid], 0);
        while at < family.len() && family.len() < 200 {
            for child in self.children(family[at]) {
                if !family.contains(&child.key.pid) {
                    family.push(child.key.pid);
                }
            }
            at += 1;
        }
        family
    }
}

/// 启动后的片刻，参数可能还是上级的：先复制自身，再换成别的程序。此时的判断不能沿用
pub const SETTLED: Millis = 2000;

/// Claude Code 的直接下级是否为会话执行的命令：参数中有环境快照或命令的收尾标记；没有的（PowerShell，或以 exec 换成了其他程序）凭环境变量中的标记。
/// 钩子也带有该标记，但很短，因此已运行三秒以上的才算；读不到环境的一律不算。`None` 为尚不能确定，须下次再看。
pub fn is_command(processes: &dyn Processes, info: &ProcessInfo, now: Millis) -> Option<bool> {
    const MARKS: [&str; 3] = ["shell-snapshots/snapshot-", "shell-snapshots\\snapshot-", "__CLAUDE_CC_RETURN_TO"];
    if let Read::Value(arguments) = processes.arguments(info.key) {
        if arguments.iter().any(|argument| MARKS.iter().any(|mark| argument.contains(mark))) {
            return Some(true);
        }
    }
    let age = now - info.started_at;
    // 命令总有独立的进程会话；Windows 没有这一项
    let apart = info.group.is_none_or(|group| i64::from(group) == i64::from(info.key.pid));
    let marked = apart
        && match processes.environment(info.key, &["CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_CHILD_SESSION"]) {
            Read::Value(found) => found.contains_key("CLAUDE_CODE_SESSION_ID") && found.contains_key("CLAUDE_CODE_CHILD_SESSION"),
            _ => false,
        };
    match marked {
        true => (age >= 3000).then_some(true),
        false => (age >= SETTLED).then_some(false),
    }
}

/// 参数中某一选项的值，写作 `--名称 值` 或 `--名称=值`，一个连字符亦可；重复时取最后一个
pub fn option(arguments: &[String], name: &str) -> Option<String> {
    let mut found = None;
    for (at, argument) in arguments.iter().enumerate() {
        let Some(rest) = argument.strip_prefix("--").or_else(|| argument.strip_prefix('-')).and_then(|rest| rest.strip_prefix(name)) else { continue };
        if rest.is_empty() {
            found = arguments.get(at + 1).cloned().or(found);
        } else if let Some(value) = rest.strip_prefix('=') {
            found = Some(value.into());
        }
    }
    found
}
