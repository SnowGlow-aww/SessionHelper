//! 汇总各工具的会话。

use super::antigravity::AntigravitySource;
use super::claude::ClaudeSource;
use super::codex::CodexSource;
use super::process::Table;
use super::shared::{self, SharedSource};
use super::{running, Snapshot, Source};
use crate::contract::{Activity, AppSettings, Millis, Session, SessionOrder, ToolOptions};
use crate::sys::System;
use crate::{files, i18n, settings};
use std::cmp::Reverse;

/// 各来源依 `settings.tools` 建立，该项改变时重新建立
pub struct Scanner {
    system: System,
    tools: Option<ToolOptions>,
    sources: Vec<Box<dyn Source>>,
}

impl Scanner {
    pub fn new(system: &System) -> Self {
        Scanner { system: system.clone(), tools: None, sources: vec![] }
    }

    /// 扫描一次。隐藏的会话按 `raw_name` 匹配
    pub fn scan(&mut self, settings: &AppSettings, now: Millis) -> Snapshot {
        if self.tools.as_ref() != Some(&settings.tools) {
            self.sources = sources(&self.system, &settings.tools);
            self.tools = Some(settings.tools.clone());
        }
        let table = if self.sources.is_empty() { Table::default() } else { Table::new(self.system.processes.list()) };
        let all = self.sources.iter_mut().flat_map(|source| source.sessions(&table, now)).collect();
        arrange(all, settings)
    }
}

fn sources(system: &System, tools: &ToolOptions) -> Vec<Box<dyn Source>> {
    let mut sources: Vec<Box<dyn Source>> = vec![];
    if tools.claude {
        let folder = (!tools.claude_folder.is_empty()).then(|| files::expand(&tools.claude_folder, &std::env::home_dir().unwrap_or_default()));
        sources.push(Box::new(ClaudeSource::new(system, folder)));
    }
    if tools.codex {
        sources.push(Box::new(CodexSource::new(system)));
    }
    if tools.antigravity {
        sources.push(Box::new(AntigravitySource::new(system)));
    }
    if let Some(off) = shared::off(tools) {
        sources.push(Box::new(SharedSource::new(system, std::env::home_dir().unwrap_or_default(), off)));
    }
    sources
}

/// 分出隐藏的，其余按设置排序
pub(super) fn arrange(all: Vec<Session>, settings: &AppSettings) -> Snapshot {
    let (hidden, mut sessions): (Vec<Session>, Vec<Session>) = all.into_iter().partition(|session| settings::matches(&session.raw_name, &settings.sessions.hidden));
    sort(&mut sessions, settings.sessions.order);
    Snapshot { sessions, hidden }
}

/// 次序相同时按名称（[`crate::i18n::compare`]），再按 id
pub fn sort(sessions: &mut [Session], order: SessionOrder) {
    let agents = |session: &Session| session.agents.len() + session.workflows.iter().map(|flow| running(&flow.agents).count()).sum::<usize>();
    sessions.sort_by(|a, b| {
        let first = match order {
            SessionOrder::State => (a.state == Activity::Idle).cmp(&(b.state == Activity::Idle)),
            SessionOrder::Agents => agents(b).cmp(&agents(a)),
            SessionOrder::Recent => Reverse(a.state_since).cmp(&Reverse(b.state_since)),
            SessionOrder::Name => std::cmp::Ordering::Equal,
        };
        first.then_with(|| i18n::compare(&a.name, &b.name)).then_with(|| a.id.cmp(&b.id))
    });
}
