//! 会话来源：读取各工具写在本机的记录，得出打开着的会话。移植自 macOS 版的 `Live/`，由“sources”部分实现，见 DESIGN.md 第 8.4 节。
//!
//! 只读文件；与进程有关的一律经由 [`crate::sys::Processes`]，不直接调用系统接口（只有 Windows 上取文件编号除外，标准库没有提供）。
//!
//! 各来源：`claude`（对话记录与 journal 在 `claude/records`，云端会话在 `desktop_cache`）、`codex`（记录在 `codex/rollout`）、
//! `antigravity`（对话数据库在 `antigravity/conversation`）；其余工具由核心库读取（`shared`），与 macOS 版共用。
//! 共用 `transcript`（文件与 jsonl）与 `sqlite`，两者在核心库中；另有 `protobuf`、`leveldb`、`process`（一次扫描所见的进程）。

pub mod antigravity;
pub mod claude;
pub mod codex;
mod desktop_cache;
mod leveldb;
pub mod names;
pub mod process;
mod protobuf;
pub mod scanner;
pub mod shared;

pub use names::{NameEntry, SessionNames};
pub use scanner::Scanner;

use crate::context::State;
use crate::contract::*;
use crate::settings::Store;
use crate::sys::System;
use crate::t;
use process::Table;
// 与核心库共用
use usage_core::live::{sqlite, transcript};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// 一次扫描的结果
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// 已按设置排序
    pub sessions: Vec<Session>,
    /// 按设置隐藏的会话。不显示、不提醒，仅用于判断进程的归属
    pub hidden: Vec<Session>,
}

/// 某一种工具的会话。每次调用返回当前打开的全部会话；table 为本轮所见的进程。调用方保证不会并发调用，因此实现可以自行缓存
pub trait Source: Send {
    fn sessions(&mut self, table: &Table, now: Millis) -> Vec<Session>;
}

/// 以启动时间核对记录时另留的余量：Linux 的启动时间由开机时刻推算，有约一秒误差
const DRIFT: Millis = if cfg!(target_os = "linux") { 1000 } else { 0 };

/// 定期扫描，并持有会话的状态
pub struct Sessions {
    state: State<SessionsState>,
    snapshot: State<Snapshot>,
}

impl Sessions {
    /// 建立扫描线程，每 `panel.refreshSeconds` 秒一次；设置改变后随即再扫描一次。
    /// 每次扫描后先更新状态，再在同一线程中调用 each（提醒与性能由此得知）。返回值释放后线程随之结束。
    pub fn start(system: &System, settings: Arc<Store>, mut each: impl FnMut(Arc<Snapshot>) + Send + 'static) -> Arc<Self> {
        let empty = SessionsState { revision: 0, loaded: false, summary: summary(&[]), sessions: vec![] };
        let this = Arc::new(Sessions { state: State::new(empty), snapshot: State::new(Snapshot::default()) });
        let (weak, system) = (Arc::downgrade(&this), system.clone());
        let work = move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("无法建立计时器"); // 不译
            let mut scanner = Scanner::new(&system);
            let mut changes = settings.watch();
            loop {
                let now = changes.borrow_and_update().clone();
                let Some(this) = weak.upgrade() else { return };
                // 记录出自其他程序，内容无法预料：万一出错，只放弃这一次的结果，不使扫描从此停止
                match catch_unwind(AssertUnwindSafe(|| scanner.scan(&now.app, crate::demo::now()))) {
                    Ok(snapshot) => {
                        this.state.set(SessionsState { revision: 0, loaded: true, summary: summary(&snapshot.sessions), sessions: snapshot.sessions.clone() });
                        this.snapshot.set(snapshot);
                        each(this.snapshot.get());
                    }
                    Err(_) => {
                        log::error!("扫描会话时出错，稍后重试"); // 不译
                        scanner = Scanner::new(&system);
                    }
                }
                drop(this);
                let wait = Duration::from_secs(now.app.panel.refresh_seconds.max(1) as u64);
                let _ = runtime.block_on(async { tokio::time::timeout(wait, changes.changed()).await });
            }
        };
        std::thread::Builder::new().name("sessions".into()).spawn(work).expect("无法建立扫描线程"); // 不译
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
    let agents: Vec<&Agent> = sessions.iter().flat_map(|session| session.agents.iter().chain(session.workflows.iter().flat_map(|flow| running(&flow.agents)))).collect();
    SessionsSummary {
        agents: agents.len() as u32,
        workflows: sessions.iter().map(|session| session.workflows.len() as u32).sum(),
        running: sessions.iter().filter(|session| !matches!(session.state, Activity::Idle | Activity::Waiting)).count() as u32,
        open: sessions.len() as u32,
        waiting: sessions.iter().filter(|session| session.state == Activity::Waiting).map(|session| session.name.clone()).collect(),
        uses: tally(agents),
    }
}

/// 其中正在运行的
pub fn running(agents: &[Agent]) -> impl Iterator<Item = &Agent> {
    agents.iter().filter(|agent| agent.outcome.is_none())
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

/// 一个模型与 effort 的组合；`None` 为未知
fn model_use(model: Option<String>, effort: Option<String>) -> ModelUse {
    let name = model_name(model.as_deref());
    ModelUse { color: color(&name), model_name: name, effort_name: effort.clone().unwrap_or_else(|| "—".into()), model, effort }
}

/// 状态的文字；`Other` 另以工具给出的原文代替
fn label(state: Activity) -> String {
    match state {
        Activity::Busy | Activity::Other => t!("运行中"),
        Activity::Waiting => t!("等待处理"),
        Activity::Background => t!("后台运行中"),
        Activity::Idle => t!("空闲"),
    }
}

/// 由工具给出的原文得出等待处理的原因；不在等待时为 `None`
fn wait_reason(state: Activity, raw: Option<&str>) -> Option<WaitReason> {
    let raw = raw.unwrap_or_default().to_lowercase();
    let mentions = |words: &[&str]| words.iter().any(|word| raw.contains(word));
    (state == Activity::Waiting).then(|| match () {
        _ if mentions(&["input", "question"]) => WaitReason::Question,
        _ if mentions(&["permission", "approv", "sandbox request", "worker request"]) => WaitReason::Permission,
        _ => WaitReason::Other,
    })
}

/// 会话名称取自标题或首条消息；后者可能很长，也可能带有程序附加的标记
fn title(raw: &str) -> Option<String> {
    let mut text = raw;
    if let Some((_, rest)) = text.split_once("<USER_REQUEST>") {
        text = rest.split_once("</USER_REQUEST>").map_or(rest, |(inner, _)| inner);
    }
    let line = text.split(['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}']).map(str::trim).find(|line| !line.is_empty())?;
    match line.char_indices().nth(80) {
        Some((end, _)) => Some(format!("{}…", &line[..end])),
        None => Some(line.into()),
    }
}

/// 路径的末段，`/` 与 `\` 都识别；根目录没有名称
fn last_component(path: &str) -> Option<String> {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|name| !name.is_empty()).map(str::to_string)
}

/// 工具的名称
pub fn tool_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Claude => "Claude Code",
        Tool::Codex => "Codex",
        Tool::Antigravity => "Antigravity",
        Tool::Opencode => "OpenCode",
        Tool::Pi => "Pi",
        Tool::Dsh => "DeepSeek Harness",
        Tool::Ftai => "FtAi",
        Tool::Grokbuild => "Grok Build",
    }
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
mod tests;
