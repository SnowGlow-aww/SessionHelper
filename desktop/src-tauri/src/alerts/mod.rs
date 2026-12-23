//! 提醒：何时通知、通知的文字，以及同时发给手机。移植自原版 `Live/Alerts.swift`、`Notifier.swift`。
//!
//! 系统的通知由 [`crate::sys::Notifications`] 发出；其中只出现一次性的 token，含义存于 [`tokens`]。

pub mod notes;
pub mod tokens;
pub mod tracker;

use crate::contract::{InterventionKind, Language, MainPage, Millis, Permission, ProcessAction, ProcessKey, SettingsState, Tool};
use crate::settings::{in_quiet_hours, Store};
use crate::sources::Snapshot;
use crate::sys::{Note, System};
use crate::watch::{log::Record, pauses::Item, watchdog::Notice};
use crate::{i18n, t};
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use tracker::AlertTracker;

/// 发给手机的一条通知，内容与电脑上的一致
#[derive(Clone, Debug, PartialEq)]
pub struct PushMessage {
    pub title: String,
    pub subtitle: Option<String>,
    pub body: String,
    /// 相同的取代先前的
    pub tag: String,
    /// 点按后打开的会话
    pub session: Option<String>,
    /// 以上文字所用的语言
    pub language: Language,
}

/// 把通知送往手机，由 `phone::Phone` 实现
pub trait Relay: Send + Sync {
    /// 此刻发出的通知是否会送往手机：已开启、有订阅，且符合 `phone.notify`
    fn reaches(&self) -> bool;
    /// 不阻塞；失败时不影响电脑上的通知
    fn send(&self, message: PushMessage);
}

/// 用户点按通知或其中按钮的含义，由 `shell` 执行
#[derive(Clone, Debug, PartialEq)]
pub enum Meaning {
    /// 打开会话在对应应用中的链接，或下载页
    Link(String),
    /// 打开面板的性能页
    Performance,
    /// 打开主窗口的一页
    Page(MainPage),
    /// 转交 `Monitor::act`。session 为中文原文
    Control { action: ProcessAction, keys: Vec<ProcessKey>, session: String, process: String },
}

pub struct Alerts {
    relay: OnceLock<Arc<dyn Relay>>,
    /// 演示时没有
    live: Option<Live>,
}

struct Live {
    system: System,
    settings: Arc<Store>,
    turn: Mutex<Turn>,
}

#[derive(Default)]
struct Turn {
    tracker: AlertTracker,
    /// 已在电脑上提醒、尚未送往手机的“需要操作”，键为会话
    held: BTreeMap<String, PushMessage>,
}

/// 通知的用途，决定点按后的动作与是否附按钮
enum Purpose<'a> {
    /// 附会话的链接
    Session(Option<&'a str>),
    Performance,
    /// 已暂停：附“继续运行”与“结束进程”
    Paused { keys: Vec<ProcessKey>, session: &'a str, process: &'a str },
    /// 其他，点按后的动作由调用方给出
    Other(Option<Meaning>),
}

impl Alerts {
    pub fn start(system: &System, settings: Arc<Store>) -> Arc<Self> {
        Arc::new(Alerts { relay: OnceLock::new(), live: Some(Live { system: system.clone(), settings, turn: Mutex::default() }) })
    }

    /// 不发出任何通知
    pub fn demo() -> Arc<Self> {
        Arc::new(Alerts { relay: OnceLock::new(), live: None })
    }

    /// 建立手机服务后调用一次
    pub fn connect(&self, relay: Arc<dyn Relay>) {
        let _ = self.relay.set(relay);
    }

    fn reaches_phone(&self) -> bool {
        self.relay.get().is_some_and(|relay| relay.reaches())
    }

    /// 每次扫描会话后调用：发出应当发出的提醒，撤回已处理的
    pub fn receive(&self, snapshot: &Snapshot) {
        self.receive_at(snapshot, crate::demo::now());
    }

    fn receive_at(&self, snapshot: &Snapshot, now: Millis) {
        let Some(live) = &self.live else { return };
        let settings = live.settings.get();
        let (options, host) = (&settings.app.alerts, &live.system.host);
        // 各项查询都可能稍费时间，用到时才取，一次扫描中只取一次
        let (front, away, phone, allowed) = (OnceCell::new(), OnceCell::new(), OnceCell::new(), OnceCell::new());
        let reaches = || *phone.get_or_init(|| self.reaches_phone());
        // 对应应用在前台时不提醒。用户已离开而通知能送达手机时除外：离开前打开的应用仍在前台
        let is_watched = |tool: Tool| options.skip_when_frontmost && *front.get_or_init(|| host.frontmost()) == Some(Some(tool)) && !(*away.get_or_init(|| host.away()) && reaches());
        let can_notify = || *allowed.get_or_init(|| live.system.notifications.state().permission != Permission::Denied);
        let quiet = in_quiet_hours(options, now);

        let mut turn = live.turn.lock().unwrap();
        let update = turn.tracker.update(snapshot, &settings.app, now, |session| (can_notify() || reaches()) && !quiet && !is_watched(session.tool));
        for id in &update.resolved {
            turn.held.remove(id);
        }
        // 当时人还在电脑前、只在电脑上提醒的，离开后仍未处理的，补发到手机
        let late = if !quiet && !turn.held.is_empty() && reaches() { std::mem::take(&mut turn.held) } else { BTreeMap::new() };
        drop(turn);
        if let Some(relay) = self.relay.get() {
            late.into_values().for_each(|message| relay.send(message));
        }
        if !update.resolved.is_empty() {
            live.system.notifications.withdraw(&update.resolved.iter().map(|id| notes::action_id(id)).collect::<Vec<_>>());
        }
        for alert in update.alerts.iter().filter(|alert| !is_watched(alert.session.tool)) {
            let note = i18n::with(settings.language, || notes::session(alert, &settings.app));
            self.send(live, &settings, note, Purpose::Session(alert.session.link.as_deref()), false, now);
        }
    }

    /// 性能预警
    pub fn notice(&self, notice: &Notice) {
        self.compose(Purpose::Performance, |settings, live| notes::performance(notice, &settings.app, live.system.control.abilities().intervene));
    }

    /// 已执行的自动干预；暂停的附“继续运行”与“结束进程”
    pub fn intervention(&self, record: &Record) {
        let purpose = if record.kind == InterventionKind::Pause { Purpose::Paused { keys: record.keys(), session: &record.session, process: &record.process } } else { Purpose::Performance };
        self.compose(purpose, |settings, _| notes::intervention(record, &settings.app));
    }

    /// 仍处于暂停状态；text 为说明，已译
    pub fn remind(&self, item: &Item, text: &str) {
        self.compose(Purpose::Paused { keys: item.keys.clone(), session: &item.session, process: &item.process }, |settings, _| notes::remind(item, text, &settings.app));
    }

    /// 暂停没有生效
    pub fn slipped(&self, item: &Item) {
        self.compose(Purpose::Performance, |settings, _| notes::slipped(item, &settings.app));
    }

    /// 其他通知，如自动备份失败、已添加手机。文字已译；always 为免打扰时段内也发出，只是不出声
    pub fn plain(&self, id: &str, title: String, body: String, always: bool) {
        self.simple(id, title, body, always, None);
    }

    /// 与 [`Alerts::plain`] 相同，另写明点按后的动作
    pub fn leading(&self, id: &str, title: String, body: String, to: Meaning) {
        self.simple(id, title, body, false, Some(to));
    }

    fn simple(&self, id: &str, title: String, body: String, always: bool, to: Option<Meaning>) {
        let Some(live) = &self.live else { return };
        let (settings, now) = (live.settings.get(), crate::demo::now());
        let silent = always && in_quiet_hours(&settings.app.alerts, now);
        let sound = if silent { String::new() } else { settings.app.alerts.performance_sound.clone() };
        self.send(live, &settings, Note { id: id.into(), title, body, sound, ..Note::default() }, Purpose::Other(to), always, now);
    }

    /// 试发一条，只在电脑上显示
    pub fn test(&self) {
        let Some(live) = &self.live else { return };
        let settings = live.settings.get();
        let (title, body) = i18n::with(settings.language, || (t!("测试通知"), t!("Sessions Helper 的通知可以正常显示。")));
        live.system.notifications.post(Note { id: "test".into(), title, body, sound: settings.app.alerts.waiting_sound.clone(), ..Note::default() });
    }

    /// 取出 token 的含义；每个只能用一次，不认识或已过期的为 `None`
    pub fn activated(&self, token: &str) -> Option<Meaning> {
        tokens::take(token)
    }

    fn compose(&self, purpose: Purpose, write: impl FnOnce(&SettingsState, &Live) -> Note) {
        let Some(live) = &self.live else { return };
        let settings = live.settings.get();
        let note = i18n::with(settings.language, || write(&settings, live));
        self.send(live, &settings, note, purpose, false, crate::demo::now());
    }

    fn send(&self, live: &Live, settings: &SettingsState, mut note: Note, purpose: Purpose, always: bool, now: Millis) {
        let options = &settings.app.alerts;
        if !always && in_quiet_hours(options, now) && !(note.urgent && options.urgent_in_quiet_hours) {
            return;
        }
        let session = Some(note.group.clone()).filter(|group| !group.is_empty());
        let message = PushMessage { title: note.title.clone(), subtitle: note.subtitle.clone(), body: note.body.clone(), tag: note.id.clone(), session: session.clone(), language: settings.language };
        // 即使电脑上未允许通知，也照常发往手机
        if let Some(session) = session.filter(|session| note.id == notes::action_id(session) && !self.reaches_phone()) {
            live.turn.lock().unwrap().held.insert(session, message.clone());
        }
        if let Some(relay) = self.relay.get() {
            relay.send(message);
        }
        match purpose {
            Purpose::Session(link) => note.open = link.map(|link| tokens::issue(Meaning::Link(link.into()))),
            Purpose::Performance => note.open = Some(tokens::issue(Meaning::Performance)),
            Purpose::Paused { keys, session, process } => {
                note.open = Some(tokens::issue(Meaning::Performance));
                let control = |action| tokens::issue(Meaning::Control { action, keys: keys.clone(), session: session.into(), process: process.into() });
                let titles = i18n::with(settings.language, || (t!("继续运行"), t!("结束进程")));
                note.buttons = vec![(titles.0, control(ProcessAction::Resume)), (titles.1, control(ProcessAction::Terminate))];
            }
            Purpose::Other(to) => {
                note.page = to.as_ref().and_then(|to| if let Meaning::Link(link) = to { Some(link.clone()) } else { None });
                note.open = to.map(tokens::issue);
            }
        }
        live.system.notifications.post(note);
    }
}

#[cfg(test)]
mod tests;
