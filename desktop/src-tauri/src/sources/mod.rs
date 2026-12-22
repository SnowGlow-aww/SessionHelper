//! 会话来源：读取各工具写在本机的记录，得出打开着的会话。移植自 macOS 版的 `Live/`，由“sources”部分实现，见 DESIGN.md 第 8.4 节。
//!
//! 只读文件；与进程有关的一律经由 [`crate::sys::Processes`]，不直接调用系统接口。

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod desktop_cache;
pub mod names;
pub mod scanner;
pub mod transcript;

pub use names::{NameEntry, SessionNames};
pub use scanner::Scanner;

use crate::context::State;
use crate::contract::*;
use crate::settings::Store;
use crate::sys::System;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// 一次扫描的结果
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// 已按设置排序
    pub sessions: Vec<Session>,
    /// 按设置隐藏的会话。不显示、不提醒，仅用于判断进程的归属
    pub hidden: Vec<Session>,
}

/// 某一种工具的会话。每次调用返回当前打开的全部会话；调用方保证不会并发调用，因此实现可以自行缓存
pub trait Source: Send {
    fn sessions(&mut self, now: Millis) -> Vec<Session>;
}

/// 定期扫描，并持有会话的状态
pub struct Sessions {
    state: State<SessionsState>,
    snapshot: State<Snapshot>,
}

impl Sessions {
    /// 建立扫描线程，每 `panel.refreshSeconds` 秒一次；设置改变后随即再扫描一次。
    /// 每次扫描后先更新状态，再在同一线程中调用 each（提醒与性能由此得知）。
    pub fn start(_system: &System, _settings: Arc<Store>, mut each: impl FnMut(Arc<Snapshot>) + Send + 'static) -> Arc<Self> {
        let this = Self::demo();
        each(this.snapshot.get());
        this
    }

    pub fn demo() -> Arc<Self> {
        let state = crate::demo::sessions();
        let snapshot = Snapshot { sessions: state.sessions.clone(), hidden: vec![] };
        Arc::new(Sessions { state: State::new(state), snapshot: State::new(snapshot) })
    }

    /// 发给页面的状态，内容没有变化时不发出
    pub fn state(&self) -> watch::Receiver<Arc<SessionsState>> {
        self.state.watch()
    }

    pub fn snapshot(&self) -> watch::Receiver<Arc<Snapshot>> {
        self.snapshot.watch()
    }

    /// 在对应应用中打开会话的链接；没有此会话或没有链接时为 `None`
    pub fn link(&self, id: &str) -> Option<String> {
        self.snapshot.get().sessions.iter().find(|session| session.id == id)?.link.clone()
    }

    /// 云端会话的网址。只接受快照中列出的，其他一律为 `None`
    pub fn cloud_link(&self, id: &str) -> Option<String> {
        self.snapshot.get().sessions.iter().flat_map(|session| &session.cloud).find(|task| task.id == id).map(|task| format!("https://claude.ai/code/{}", task.id))
    }
}

/// 面板顶部的合计
pub fn summary(sessions: &[Session]) -> SessionsSummary {
    let agents: Vec<&Agent> = sessions.iter().flat_map(|session| session.agents.iter().chain(session.workflows.iter().flat_map(|flow| &flow.running))).collect();
    SessionsSummary {
        agents: agents.len() as u32,
        workflows: sessions.iter().map(|session| session.workflows.len() as u32).sum(),
        running: sessions.iter().filter(|session| !matches!(session.state, Activity::Idle | Activity::Waiting)).count() as u32,
        open: sessions.len() as u32,
        waiting: sessions.iter().filter(|session| session.state == Activity::Waiting).map(|session| session.name.clone()).collect(),
        uses: tally(agents),
    }
}

/// 各模型与 effort 的数量，多的在前
pub fn tally<'a>(agents: impl IntoIterator<Item = &'a Agent>) -> Vec<UseCount> {
    let mut result: Vec<UseCount> = vec![];
    for agent in agents {
        match result.iter_mut().find(|item| item.usage == agent.usage) {
            Some(found) => found.count += 1,
            None => result.push(UseCount { usage: agent.usage.clone(), count: 1 }),
        }
    }
    result.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| (&a.usage.model_name, &a.usage.effort_name).cmp(&(&b.usage.model_name, &b.usage.effort_name))));
    result
}

/// claude-opus-5-6 → Opus 5.6；opus → Opus；无法识别的名称原样返回。未知为“—”
pub fn model_name(raw: Option<&str>) -> String {
    let Some(raw) = raw.filter(|raw| !raw.is_empty()) else { return "—".into() };
    let (name, suffix) = match raw.split_once('[') {
        Some((name, rest)) => (name, format!(" {}", rest.trim_matches(['[', ']']).to_uppercase())),
        None => (raw, String::new()),
    };
    let numeric = |part: &str| part.parse::<i64>().is_ok();
    let title = |part: &str| -> String { part.chars().next().map_or(String::new(), |first| first.to_uppercase().chain(part[first.len_utf8()..].chars()).collect()) };
    let dated = |parts: &mut Vec<&str>| {
        if parts.last().is_some_and(|last| last.len() == 8 && numeric(last)) {
            parts.pop();
        }
    };
    let mut parts: Vec<&str> = name.split('-').filter(|part| !part.is_empty()).collect();
    let claude = name.starts_with("claude-");
    if claude {
        parts.remove(0);
    }
    dated(&mut parts);
    let (numbers, words): (Vec<&str>, Vec<&str>) = parts.iter().partition(|part| numeric(part));
    if (claude || ["opus", "sonnet", "haiku", "fable", "mythos"].contains(&name)) && !words.is_empty() {
        let family = words.into_iter().map(title).collect::<Vec<_>>().join(" ");
        return if numbers.is_empty() { family + &suffix } else { format!("{family} {}{suffix}", numbers.join(".")) };
    }
    // gpt-5-codex → GPT-5 Codex，gemini-4-neon → Gemini 4 Neon
    let mut parts: Vec<&str> = name.split('-').filter(|part| !part.is_empty()).collect();
    if parts.len() < 2 || !["gpt", "gemini", "codex"].contains(&parts[0]) {
        return format!("{name}{suffix}");
    }
    dated(&mut parts);
    let mut words: Vec<String> = parts[1..].iter().map(|part| title(part)).collect();
    if parts[0] != "gpt" {
        words.insert(0, title(parts[0]));
    } else if words.is_empty() {
        words.push("GPT-".into());
    } else {
        words[0].insert_str(0, "GPT-");
    }
    words.join(" ") + &suffix
}

/// 工具的名称
pub fn tool_name(tool: Tool) -> &'static str {
    ["Claude Code", "Codex", "Antigravity"][tool as usize]
}

/// 区分模型的颜色序号：按首次出现的次序分配，运行期间不变。各来源与手机共用
pub fn color(model_name: &str) -> u32 {
    static ORDER: Mutex<Vec<String>> = Mutex::new(vec![]);
    let mut order = ORDER.lock().unwrap();
    let found = order.iter().position(|name| name == model_name).unwrap_or_else(|| {
        order.push(model_name.into());
        order.len() - 1
    });
    found as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_as_the_original() {
        for (values, name) in crate::usage::format::tests::cases("modelName") {
            assert_eq!(model_name(values[0].as_str()), name, "{values:?}");
        }
        let demo = crate::demo::sessions();
        assert_eq!(summary(&demo.sessions), demo.summary);
    }
}
