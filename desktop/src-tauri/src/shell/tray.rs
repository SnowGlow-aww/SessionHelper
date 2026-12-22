//! 托盘的内容：由各状态与 `settings.menuBar` 拼成，规则与原版 `MenuBar.swift` 相同；各系统取其能显示的部分。

use crate::context::App;
use crate::contract::*;
use crate::sys::{TrayContent, TrayMark};
use crate::usage::format;
use crate::{t, tc};
use std::time::Duration;

/// 悬停提示的长度上限：Windows 为 127 个 UTF-16 单元
const TOOLTIP: usize = 127;
/// 菜单中至多列出的会话
const SESSIONS: usize = 8;
/// 菜单中名称的长度上限（字符）
const NAME: usize = 40;

/// 拼写托盘内容所用的数值。没有取得的为 `None`，不显示
#[derive(Clone, Debug, Default, PartialEq)]
struct Values {
    waiting: u32,
    running: u32,
    agents: u32,
    workflows: u32,
    paused: u32,
    cpu: Option<f64>,
    memory: Option<u64>,
    gpu: Option<f64>,
    cost: Option<String>,
    tokens: Option<String>,
}

/// 各状态改变后重新拼写，内容不变时不更新。今日用量随日期改变，因此另外每分钟核对一次
pub fn start(app: &App) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let (mut sessions, mut sample, mut performance) = (app.sessions.state(), app.monitor.sample(), app.monitor.state());
        let (mut usage, mut settings) = (app.usage.status(), app.settings.watch());
        let mut shown = None;
        loop {
            let next = content(&app);
            if shown.as_ref() != Some(&next) {
                app.system.tray.update(next.clone());
                shown = Some(next);
            }
            let changed = tokio::select! {
                changed = sessions.changed() => changed,
                changed = sample.changed() => changed,
                changed = performance.changed() => changed,
                changed = usage.changed() => changed,
                changed = settings.changed() => changed,
                _ = tokio::time::sleep(Duration::from_secs(60)) => Ok(()),
            };
            if changed.is_err() {
                return;
            }
            // 几份状态常接连改变，合为一次
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    });
}

/// 有进程被暂停时始终标明，不受显示项目的设置影响；等待处理的数量为零时不显示
pub fn content(app: &App) -> TrayContent {
    let options = app.settings.get().app.menu_bar.clone();
    let shows = |items: &[MenuItem]| options.items.iter().any(|item| items.contains(item));
    let sessions = app.sessions.state().borrow().clone();
    let summary = &sessions.summary;
    let sample = app.monitor.sample().borrow().clone();
    let total = |field: fn(&Figures) -> f64| sample.measured.then(|| sample.rows.iter().map(|row| field(&row.figures)).sum::<f64>());
    // 本机取不到 GPU 的占用时，各行都没有
    let gpu = sample.rows.iter().any(|row| row.figures.gpu.is_some());
    let today = shows(&[MenuItem::TodayCost, MenuItem::TodayTokens]).then(|| app.usage.today()).flatten();
    let values = Values {
        waiting: summary.waiting.len() as u32,
        running: summary.running,
        agents: summary.agents,
        workflows: summary.workflows,
        paused: app.monitor.state().borrow().paused.len() as u32,
        cpu: total(|figures| figures.cpu),
        memory: Some(sample.rows.iter().map(|row| row.figures.memory).sum()),
        gpu: total(|figures| figures.gpu.unwrap_or_default()).filter(|_| gpu),
        cost: today.map(|today| format::short(today.cost, &app.usage.status().borrow().money)),
        tokens: today.map(|today| format::tokens(today.tokens)),
    };
    compose(&values, &options, &sessions.sessions)
}

fn compose(values: &Values, options: &MenuBar, sessions: &[Session]) -> TrayContent {
    let mut parts: Vec<(String, String)> = vec![];
    if values.paused > 0 {
        parts.push((tc!("已暂停", "托盘"), values.paused.to_string()));
    }
    for item in &options.items {
        let Some((title, text, zero)) = entry(*item, values) else { continue };
        if !(zero && (options.hide_zero || *item == MenuItem::Waiting)) {
            parts.push((title, text));
        }
    }
    let shown = |item: MenuItem, count: u32| if options.items.contains(&item) { count } else { 0 };
    let (waiting, running) = (shown(MenuItem::Waiting, values.waiting), shown(MenuItem::Sessions, values.running));
    TrayContent {
        mark: if values.paused > 0 { TrayMark::Paused } else if waiting > 0 { TrayMark::Waiting } else { TrayMark::Normal },
        count: if waiting > 0 { waiting } else { running },
        label: label(&parts, options.style),
        tooltip: tooltip(&parts),
        lines: lines(values, sessions),
    }
}

/// 一项的简称、数值，与是否为零
fn entry(item: MenuItem, values: &Values) -> Option<(String, String, bool)> {
    let count = |title: String, count: u32| Some((title, count.to_string(), count == 0));
    match item {
        MenuItem::Waiting => count(tc!("等待处理", "简短"), values.waiting),
        MenuItem::Sessions => count(tc!("会话", "托盘"), values.running),
        MenuItem::Agents => count(tc!("代理", "托盘"), values.agents),
        MenuItem::Workflows => count(tc!("workflow", "托盘"), values.workflows),
        MenuItem::Cpu => values.cpu.map(|cpu| ("CPU".into(), format::percent(cpu), cpu < 0.5)),
        MenuItem::Memory => values.memory.map(|memory| (tc!("内存", "托盘"), format::memory(memory), memory == 0)),
        MenuItem::Gpu => values.gpu.map(|gpu| ("GPU".into(), format::percent(gpu), gpu < 0.5)),
        MenuItem::TodayCost => values.cost.clone().map(|cost| (tc!("今日", "托盘"), cost, false)),
        MenuItem::TodayTokens => values.tokens.clone().map(|tokens| (tc!("今日 Token", "托盘"), tokens.clone(), tokens == "0")),
    }
}

/// 图标旁的文字。各桌面的字体未必有合适的符号，因此“图标与数值”以简称代替图标
fn label(parts: &[(String, String)], style: MenuStyle) -> String {
    let text = parts.iter().map(|(title, value)| if style == MenuStyle::IconAndValue { format!("{title} {value}") } else { value.clone() });
    text.collect::<Vec<_>>().join("  ")
}

/// 首行为应用名，其余各项以“·”隔开；超出长度的略去后面的项
fn tooltip(parts: &[(String, String)]) -> String {
    let mut text = String::from("Sessions Helper\n");
    if parts.is_empty() {
        return text + &t!("当前没有运行中的会话");
    }
    let length = |text: &str| text.encode_utf16().count();
    for (index, (title, value)) in parts.iter().enumerate() {
        let part = format!("{}{title} {value}", if index == 0 { "" } else { " · " });
        if length(&text) + length(&part) > TOOLTIP {
            break;
        }
        text += &part;
    }
    text
}

/// 菜单开头的状态行：先列等待处理的，再列运行中的；能打开的才可点按
fn lines(values: &Values, sessions: &[Session]) -> Vec<(Option<String>, String)> {
    let waiting = sessions.iter().filter(|session| session.state == Activity::Waiting);
    let running = sessions.iter().filter(|session| !matches!(session.state, Activity::Waiting | Activity::Idle));
    let active: Vec<&Session> = waiting.chain(running).collect();
    let mut lines: Vec<(Option<String>, String)> = vec![];
    if values.paused > 0 {
        lines.push((None, t!("已暂停的进程 {0} 项", values.paused)));
    }
    // 名称可能含换行，菜单中一行一项
    let line = |session: &Session| format!("{} · {}", shorten(&session.name.split_whitespace().collect::<Vec<_>>().join(" ")), session.label);
    lines.extend(active.iter().take(SESSIONS).map(|session| (session.openable.then(|| session.id.clone()), line(session))));
    if active.len() > SESSIONS {
        lines.push((None, t!("另有 {0} 个会话", active.len() - SESSIONS)));
    }
    if active.is_empty() {
        lines.push((None, t!("当前没有运行中的会话")));
    }
    if values.agents > 0 {
        let agents = t!("{0} 个代理运行中", values.agents);
        lines.push((None, if values.workflows > 0 { format!("{agents} · {}", t!("{0} 个 workflow", values.workflows)) } else { agents }));
    }
    lines
}

fn shorten(name: &str) -> String {
    if name.chars().count() <= NAME { name.into() } else { name.chars().take(NAME - 1).chain(['…']).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;
    use crate::sys::demo::Machine;

    fn options(items: &[MenuItem]) -> MenuBar {
        MenuBar { items: items.to_vec(), style: MenuStyle::IconAndValue, hide_zero: true, symbols: Default::default() }
    }

    fn values() -> Values {
        Values { waiting: 2, running: 5, agents: 12, workflows: 0, paused: 0, cpu: Some(123.4), memory: Some(3 << 30), gpu: Some(0.2), cost: Some("$12.3".into()), tokens: Some("4.5M".into()) }
    }

    const ALL: [MenuItem; 9] = [MenuItem::Waiting, MenuItem::Sessions, MenuItem::Agents, MenuItem::Workflows, MenuItem::Cpu, MenuItem::Memory, MenuItem::Gpu, MenuItem::TodayCost, MenuItem::TodayTokens];

    #[test]
    fn the_chosen_items_are_shown() {
        let content = compose(&values(), &options(&ALL), &[]);
        assert_eq!(content.label, "等待处理 2  会话 5  代理 12  CPU 123%  内存 3.0 GB  今日 $12.3  今日 Token 4.5M", "为零的不显示");
        assert_eq!((content.mark, content.count), (TrayMark::Waiting, 2));
        assert_eq!(content.tooltip, "Sessions Helper\n等待处理 2 · 会话 5 · 代理 12 · CPU 123% · 内存 3.0 GB · 今日 $12.3 · 今日 Token 4.5M");
        let mut plain = options(&ALL);
        plain.style = MenuStyle::ValueOnly;
        plain.hide_zero = false;
        assert_eq!(compose(&values(), &plain, &[]).label, "2  5  12  0  123%  3.0 GB  <1%  $12.3  4.5M");
        // 等待处理的数量为零时没有意义，始终不显示
        let calm = compose(&Values { waiting: 0, running: 0, ..values() }, &plain, &[]);
        assert_eq!((calm.mark, calm.count, calm.label.as_str()), (TrayMark::Normal, 0, "0  12  0  123%  3.0 GB  <1%  $12.3  4.5M"));
        // 没有选择的项不影响图标
        let quiet = compose(&values(), &options(&[MenuItem::Agents]), &[]);
        assert_eq!((quiet.mark, quiet.count, quiet.label.as_str()), (TrayMark::Normal, 0, "代理 12"));
        assert_eq!(compose(&values(), &options(&[MenuItem::Sessions]), &[]).count, 5);
    }

    #[test]
    fn paused_processes_are_always_marked() {
        let content = compose(&Values { paused: 3, ..values() }, &options(&[]), &[]);
        assert_eq!((content.mark, content.count, content.label.as_str()), (TrayMark::Paused, 0, "已暂停 3"));
        assert_eq!(content.lines[0], (None, "已暂停的进程 3 项".into()));
        assert_eq!(compose(&Values::default(), &options(&ALL), &[]).tooltip, "Sessions Helper\n当前没有运行中的会话");
    }

    /// Windows 的提示至多 127 个 UTF-16 单元，超出的系统会从中截断
    #[test]
    fn the_tooltip_is_bounded() {
        for language in [Language::Chinese, Language::English] {
            i18n::with(language, || {
                let long = Values { paused: 100, waiting: 100, running: 100, agents: 1000, workflows: 100, cpu: Some(12345.0), memory: Some(300 << 30), gpu: Some(100.0), cost: Some("NT$123,456.78".into()), tokens: Some("123.4B".into()) };
                let text = compose(&long, &options(&ALL), &[]).tooltip;
                assert!(text.encode_utf16().count() <= TOOLTIP && text.contains("CPU"), "{text}");
            });
        }
    }

    #[test]
    fn active_sessions_are_listed() {
        let app = App::demo(Machine::demo().system());
        let state = app.sessions.state().borrow().clone();
        let content = content(&app);
        assert_eq!(content.count as usize, state.summary.waiting.len());
        let first = state.sessions.iter().find(|session| session.state == Activity::Waiting).unwrap();
        assert!(content.lines.iter().any(|(id, text)| *id == first.openable.then(|| first.id.clone()) && *text == format!("{} · {}", first.name, first.label)), "{:?}", content.lines);
        assert!(!content.lines.iter().any(|(_, text)| text.contains("空闲")));

        let mut many = vec![state.sessions.iter().find(|session| session.state == Activity::Busy).unwrap().clone(); 12];
        many[11].state = Activity::Waiting;
        many[11].name = format!("很长的\n名称{}", "长".repeat(60));
        many[11].openable = false;
        let lines = compose(&values(), &options(&ALL), &many).lines;
        assert_eq!(lines.len(), 10, "八个会话、其余的数量与代理的数量");
        assert!(lines[0].0.is_none() && lines[0].1.starts_with("很长的 名称") && lines[0].1.contains('…'), "等待处理的在前，不能打开的不可点按");
        assert_eq!((lines[8].1.as_str(), lines[9].1.as_str()), ("另有 4 个会话", "12 个代理运行中"));
    }
}
