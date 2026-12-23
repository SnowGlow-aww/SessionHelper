//! 由核心库读取的各工具的会话，见 core/src/live。进程信息在此提供，核心库只读取文件。

use super::process::Table;
use super::{last_component, model_use, title, wait_reason, Source};
use crate::contract::{Activity, Agent, Millis, ProcessKey, Session, Tool, ToolOptions};
use crate::sys::{ProcessInfo, Processes, Read, System};
use crate::{i18n, recorded, t};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use usage_core::live::{self, Live, State, Waiting};

/// 标识与 [`Tool`] 的对应
pub const TOOLS: [(&str, Tool); 13] = [
    ("gemini", Tool::Gemini),
    ("grokbuild", Tool::Grokbuild),
    ("opencode", Tool::Opencode),
    ("pi", Tool::Pi),
    ("mcode", Tool::Mcode),
    ("kimi", Tool::Kimi),
    ("dsh", Tool::Dsh),
    ("omp", Tool::Omp),
    ("copilot", Tool::Copilot),
    ("workbuddy", Tool::Workbuddy),
    ("codebuddy", Tool::Codebuddy),
    ("zcode", Tool::Zcode),
    ("qoder", Tool::Qoder),
];

/// 本机有数据的工具
pub fn found() -> Vec<(&'static str, Tool)> {
    let found = live::found(&std::env::home_dir().unwrap_or_default());
    TOOLS.into_iter().filter(|(id, _)| found.contains(id)).collect()
}

/// 已关闭的工具；全部关闭时为 `None`
pub fn off(options: &ToolOptions) -> Option<Vec<String>> {
    let options = serde_json::to_value(options).unwrap_or_default();
    let off: Vec<String> = TOOLS.iter().filter(|(id, _)| options[id] == false).map(|(id, _)| id.to_string()).collect();
    (off.len() < TOOLS.len()).then_some(off)
}

pub struct SharedSource {
    processes: Arc<dyn Processes>,
    home: PathBuf,
    off: Vec<String>,
    live: Live,
}

impl SharedSource {
    pub fn new(system: &System, home: PathBuf, off: Vec<String>) -> Self {
        SharedSource { processes: system.processes.clone(), home, off, live: Live::default() }
    }
}

impl Source for SharedSource {
    fn sessions(&mut self, table: &Table, now: Millis) -> Vec<Session> {
        let host = Host { processes: &*self.processes, table };
        let found = self.live.scan(&host, &self.home, &self.off, now);
        found.into_iter().filter_map(|session| Some(convert(session, table)?)).collect()
    }
}

struct Host<'a> {
    processes: &'a dyn Processes,
    table: &'a Table,
}

impl Host<'_> {
    fn read<T: Default>(&self, pid: u32, read: impl FnOnce(ProcessKey) -> Read<T>) -> T {
        match self.table.get(pid).map(|info| read(info.key)) {
            Some(Read::Value(value)) => value,
            _ => T::default(),
        }
    }
}

impl live::Host for Host<'_> {
    fn processes(&self) -> Vec<live::Process> {
        self.table.all().iter().map(|info| live::Process { pid: info.key.pid, parent: info.parent, name: info.name.clone(), started: info.started_at }).collect()
    }

    fn arguments(&self, pid: u32) -> Vec<String> {
        self.read(pid, |key| self.processes.arguments(key))
    }

    fn environment(&self, pid: u32, names: &[&str]) -> HashMap<String, String> {
        self.read(pid, |key| self.processes.environment(key, names))
    }

    fn folder(&self, pid: u32) -> Option<PathBuf> {
        Some(self.read(pid, |key| self.processes.folder(key))).filter(|folder| folder != Path::new(""))
    }

    fn holders(&self, files: &[PathBuf], among: &[u32]) -> HashMap<PathBuf, Vec<u32>> {
        let among: Vec<&ProcessInfo> = among.iter().filter_map(|pid| self.table.get(*pid)).collect();
        let mut result: HashMap<PathBuf, Vec<u32>> = HashMap::new();
        let mut unknown = false;
        for info in &among {
            let Read::Value(open) = self.processes.writable(info.key) else {
                unknown = true;
                continue;
            };
            for file in files {
                // 内核记录的路径不含符号链接
                if open.contains(file) || file.canonicalize().is_ok_and(|real| open.contains(&real)) {
                    result.entry(file.clone()).or_default().push(info.key.pid);
                }
            }
        }
        // Windows 上读不到进程打开了哪些文件，改由文件反查
        if unknown && result.is_empty() {
            for (file, keys) in self.processes.holders(files) {
                let pids: Vec<u32> = keys.iter().filter(|key| among.iter().any(|info| info.key == **key)).map(|key| key.pid).collect();
                if !pids.is_empty() {
                    result.insert(file, pids);
                }
            }
        }
        result
    }
}

/// 所属进程已不在时为 `None`
fn convert(session: live::Session, table: &Table) -> Option<Session> {
    let tool = TOOLS.iter().find(|(id, _)| *id == session.tool)?.1;
    let process = table.get(session.pid)?.key;
    let state = match session.state {
        State::Busy => Activity::Busy,
        State::Waiting => Activity::Waiting,
        State::Background => Activity::Background,
        State::Idle => Activity::Idle,
    };
    let waiting = session.waiting.filter(|_| state == Activity::Waiting).map(|reason| match reason {
        Waiting::Permission => "permission",
        Waiting::Question => "question",
        Waiting::Other => "other",
    });
    let name = session.title.as_deref().and_then(title).or_else(|| last_component(session.folder.as_deref()?)).unwrap_or_else(|| recorded!("未命名会话"));
    Some(Session {
        id: session.id,
        tool,
        pid: session.pid,
        name: i18n::recorded(&name),
        raw_name: name,
        state,
        label: super::label(state),
        state_since: session.since,
        usage: model_use(session.model, session.effort),
        ultracode: false,
        commands: if state == Activity::Background { session.commands } else { 0 },
        services: 0,
        reason: wait_reason(state, waiting),
        openable: false,
        workflows: vec![],
        agents: session.agents.into_iter().map(agent).collect(),
        cloud: vec![],
        process: Some(process),
        link: None,
        waiting_for: waiting.map(str::to_string),
    })
}

fn agent(agent: live::Agent) -> Agent {
    let short: String = agent.id.chars().take(8).collect();
    Agent {
        title: agent.title.as_deref().and_then(title).or(agent.kind).unwrap_or_else(|| t!("代理 {0}", short)),
        id: agent.id,
        phase: None,
        usage: model_use(agent.model, agent.effort),
        started_at: agent.started,
        last_activity: agent.active,
        parent: agent.parent,
        depth: agent.depth,
    }
}
