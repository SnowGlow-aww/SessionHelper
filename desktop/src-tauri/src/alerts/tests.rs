//! 通知的发出、撤回与发往手机。对应原版 `tests/push.swift` 中由通知发出的各项，另核对 token、按钮与文字。

use super::*;
use crate::contract::{Activity, ModelUse, Response, Session, UsageSettings, WaitReason};
use crate::settings::{defaults, usage_defaults};
use crate::sys::demo::Machine;
use crate::watch::pauses;
use crate::watch::watchdog::{Condition, Finding};
use chrono::Timelike;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const GB: u64 = 1 << 30;

#[derive(Default)]
struct FakePhone {
    reaches: AtomicBool,
    sent: Mutex<Vec<PushMessage>>,
}

impl Relay for FakePhone {
    fn reaches(&self) -> bool {
        self.reaches.load(Ordering::Relaxed)
    }
    fn send(&self, message: PushMessage) {
        if self.reaches() {
            self.sent.lock().unwrap().push(message);
        }
    }
}

struct Scene {
    machine: Arc<Machine>,
    settings: Arc<Store>,
    phone: Arc<FakePhone>,
    alerts: Arc<Alerts>,
}

/// 系统中禁止了本应用的通知
struct Refusing(Arc<Machine>);

impl crate::sys::Notifications for Refusing {
    fn state(&self) -> crate::contract::NotifyState {
        crate::contract::NotifyState { permission: Permission::Denied, ..self.0.state() }
    }
    fn post(&self, _note: Note) {}
    fn withdraw(&self, _ids: &[String]) {}
    fn open_settings(&self) {}
    fn play(&self, _sound: &str) {}
}

impl Scene {
    fn new() -> Self {
        let machine = Machine::new();
        let usage: UsageSettings = usage_defaults();
        let settings = Arc::new(Store::memory(defaults(), usage));
        let (phone, alerts) = (Arc::<FakePhone>::default(), Alerts::start(&machine.clone().system(), settings.clone()));
        alerts.connect(phone.clone());
        Scene { machine, settings, phone, alerts }
    }

    fn set(&self, change: impl FnOnce(&mut crate::contract::AppSettings)) {
        self.settings.update(|app, _| change(app)).unwrap();
    }

    fn reach(&self, reaches: bool) {
        self.phone.reaches.store(reaches, Ordering::Relaxed);
    }

    fn waiting(&self, id: &str) {
        self.alerts.receive(&Snapshot { sessions: vec![session(id, Activity::Waiting)], hidden: vec![] });
    }

    fn notes(&self) -> Vec<Note> {
        std::mem::take(&mut self.machine.notes.lock().unwrap())
    }

    fn sent(&self) -> Vec<PushMessage> {
        std::mem::take(&mut self.phone.sent.lock().unwrap())
    }

    /// 免打扰时段自本小时起共两小时
    fn quiet(&self, on: bool) {
        let hour = chrono::Local::now().hour() as i32;
        self.set(|app| (app.alerts.quiet_hours, app.alerts.quiet_from, app.alerts.quiet_to) = (on, hour * 60, (hour + 2) % 24 * 60));
    }
}

static BEGAN: std::sync::LazyLock<Millis> = std::sync::LazyLock::new(|| crate::demo::now() - 60_000);

fn session(id: &str, state: Activity) -> Session {
    Session {
        id: id.into(),
        tool: Tool::Claude,
        pid: 1,
        name: "会话甲".into(),
        raw_name: "会话甲".into(),
        state,
        label: String::new(),
        state_since: Some(*BEGAN),
        usage: ModelUse { model: None, effort: None, model_name: "—".into(), effort_name: "—".into(), color: 0 },
        ultracode: false,
        commands: 0,
        services: 0,
        reason: Some(WaitReason::Question),
        openable: true,
        workflows: vec![],
        agents: vec![],
        cloud: vec![],
        process: None,
        link: Some("claude://resume?session=abc".into()),
        waiting_for: Some("input needed".into()),
    }
}

fn key(pid: u32) -> ProcessKey {
    ProcessKey { pid, started: 134_000_000_000_000_000 + u64::from(pid) }
}

fn record(kind: InterventionKind) -> Record {
    Record {
        id: "R1".into(),
        at: 0,
        kind,
        session: "已关闭的会话".into(),
        process: "node".into(),
        pids: vec![5, 6],
        starts: vec![key(5).started, key(6).started],
        memory: 6 * GB,
        reason: "系统内存告急，该进程占用最多；10 秒后结束，可选择继续运行".into(),
        automatic: true,
    }
}

fn notice(session: Option<&str>, root: Option<u32>, finding: Finding) -> Notice {
    Notice { session: session.map(String::from), process: None, root: root.map(key), finding }
}

#[test]
fn waiting_sessions() {
    let s = Scene::new();
    s.waiting("s-1");
    s.waiting("s-1");
    let notes = s.notes();
    assert_eq!(notes.len(), 1, "只提醒一次");
    assert_eq!((notes[0].id.as_str(), notes[0].group.as_str(), notes[0].title.as_str(), notes[0].body.as_str()), ("action-s-1", "s-1", "会话甲", "有提问等待回答，请前往 Claude Code 处理。"));
    let token = notes[0].open.clone().unwrap();
    assert!(!format!("{:?}", notes[0]).contains("claude://"), "通知中不出现链接");
    assert_eq!(s.alerts.activated(&token), Some(Meaning::Link("claude://resume?session=abc".into())));
    assert_eq!(s.alerts.activated(&token), None);
    s.alerts.receive(&Snapshot { sessions: vec![session("s-1", Activity::Busy)], hidden: vec![] });
    assert_eq!(*s.machine.withdrawn.lock().unwrap(), ["action-s-1"], "处理后撤回");
}

#[test]
fn messages_reach_the_phone() {
    let mut s = Scene::new();
    let system = System { notifications: Arc::new(Refusing(s.machine.clone())), ..s.machine.clone().system() };
    let alerts = std::mem::replace(&mut s.alerts, Alerts::start(&system, s.settings.clone()));
    s.alerts.connect(s.phone.clone());
    s.waiting("s-1");
    s.reach(true);
    s.waiting("s-1");
    s.waiting("s-1");
    let sent = s.sent();
    assert_eq!(sent.len(), 1, "电脑上未允许通知时暂缓；手机能收到需要操作的提醒，且只有一次");
    assert!(sent[0].title == "会话甲" && sent[0].body.contains("请前往") && sent[0].tag == "action-s-1" && sent[0].session.as_deref() == Some("s-1") && sent[0].language == Language::Chinese);
    s.alerts = alerts;
    s.alerts.notice(&notice(Some("会话乙"), Some(7), Finding::SessionLimit { memory: 8 * GB, limit: 4 * GB }));
    let sent = s.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].title.as_str(), sent[0].subtitle.as_deref(), sent[0].tag.as_str(), &sent[0].session), ("会话内存超过上限", Some("会话乙"), "session-limit-7", &None), "性能的通知同样发送");

    s.quiet(true);
    s.alerts.plain("backup", "自动备份失败".into(), "磁盘已满".into(), false);
    assert!(s.sent().is_empty(), "免打扰时段内不发");
    s.notes();
    s.alerts.plain("phone", "已添加手机".into(), "新手机".into(), true);
    assert!(s.sent().len() == 1 && s.notes()[0].sound.is_empty(), "免打扰时段内，添加手机仍然告知，只是不出声");
    s.quiet(false);
    s.alerts.plain("phone", "已添加手机".into(), "新手机".into(), true);
    assert_eq!(s.notes()[0].sound, "default");
}

#[test]
fn applications_in_front() {
    let s = Scene::new();
    s.set(|app| app.alerts.skip_when_frontmost = true);
    *s.machine.frontmost.lock().unwrap() = Some(Some(Tool::Claude));
    s.reach(true);
    s.waiting("s-2");
    assert!(s.sent().is_empty() && s.notes().is_empty(), "对应应用在前台时不提醒");
    *s.machine.locked.lock().unwrap() = Some(true);
    s.waiting("s-2");
    assert_eq!(s.sent().len(), 1, "离开后它仍在前台，照常发到手机");
    // 送不到手机的，离开也不改变
    s.reach(false);
    s.waiting("s-3");
    assert!(s.notes().iter().all(|note| note.id != "action-s-3"));
    // 前台是别的应用，或无从得知（Wayland）
    for front in [Some(Some(Tool::Codex)), Some(None), None] {
        *s.machine.frontmost.lock().unwrap() = front;
        s.notes();
        let id = format!("s-{front:?}");
        s.waiting(&id);
        assert_eq!(s.notes().len(), 1, "{front:?}");
    }
}

/// 人还在电脑前时只在电脑上提醒，离开后仍未处理的才补发；已处理的不补发
#[test]
fn unhandled_alerts_follow_to_the_phone() {
    let s = Scene::new();
    s.waiting("s-3");
    assert!(s.sent().is_empty() && s.notes().len() == 1);
    s.reach(true);
    s.waiting("s-3");
    s.waiting("s-3");
    assert_eq!(s.sent().iter().map(|message| message.tag.as_str()).collect::<Vec<_>>(), ["action-s-3"]);
    s.reach(false);
    s.waiting("s-4");
    s.alerts.receive(&Snapshot { sessions: vec![session("s-4", Activity::Busy)], hidden: vec![] });
    s.reach(true);
    s.alerts.receive(&Snapshot { sessions: vec![session("s-4", Activity::Busy)], hidden: vec![] });
    assert!(s.sent().is_empty());
    // 免打扰时段结束之后才补发
    s.reach(false);
    s.waiting("s-5");
    s.quiet(true);
    s.reach(true);
    s.waiting("s-5");
    assert!(s.sent().is_empty());
    s.quiet(false);
    s.waiting("s-5");
    assert_eq!(s.sent().len(), 1);
}

#[test]
fn quiet_hours_let_urgent_ones_through() {
    let s = Scene::new();
    s.quiet(true);
    s.waiting("s-1");
    s.alerts.notice(&notice(None, None, Finding::Limit { total: 9 * GB, limit: 8 * GB }));
    assert!(s.notes().is_empty());
    s.alerts.notice(&notice(None, None, Finding::Shortage { percent: 91, swap: GB }));
    s.alerts.intervention(&record(InterventionKind::Pause));
    assert_eq!(s.notes().len(), 2, "内存告急与自动干预仍然通知");
    s.set(|app| app.alerts.urgent_in_quiet_hours = false);
    s.alerts.intervention(&record(InterventionKind::Pause));
    assert!(s.notes().is_empty());
    s.quiet(false);
    s.waiting("s-1");
    assert_eq!(s.notes().len(), 1, "免打扰时段内暂缓的，结束后仍在等待时再提醒");
}

#[test]
fn paused_processes_can_be_controlled() {
    let s = Scene::new();
    s.alerts.intervention(&record(InterventionKind::Pause));
    let note = s.notes().remove(0);
    assert_eq!((note.title.as_str(), note.body.as_str(), note.urgent), ("已暂停 node（2 个进程） · 已关闭的会话", "系统内存告急，该进程占用最多；10 秒后结束，可选择继续运行。涉及内存 6.0 GB。", true));
    assert_eq!(note.buttons.iter().map(|(title, _)| title.as_str()).collect::<Vec<_>>(), ["继续运行", "结束进程"]);
    let meaning = |action| Meaning::Control { action, keys: vec![key(5), key(6)], session: "已关闭的会话".into(), process: "node".into() };
    assert_eq!(s.alerts.activated(&note.buttons[0].1), Some(meaning(ProcessAction::Resume)));
    assert_eq!(s.alerts.activated(&note.buttons[1].1), Some(meaning(ProcessAction::Terminate)));
    assert_eq!(s.alerts.activated(note.open.as_ref().unwrap()), Some(Meaning::Performance));
    assert_eq!(s.alerts.activated("0"), None);

    s.alerts.intervention(&record(InterventionKind::Terminate));
    assert!(s.notes()[0].buttons.is_empty(), "已结束的没有按钮");
    let item = pauses::Item {
        id: "P1".into(),
        at: 0,
        keys: vec![key(5)],
        holders: vec![],
        root: None,
        cause: None,
        session: "s".into(),
        process: "node".into(),
        memory: 1,
        reason: "手动操作".into(),
        automatic: true,
        deadline: None,
        condition: Condition::Always,
        spares_listeners: true,
        resumes_when_calm: false,
        was_paused: false,
        reminded_at: 0,
    };
    s.alerts.remind(&item, "仍处于暂停状态。");
    s.alerts.slipped(&item);
    let notes = s.notes();
    assert_eq!((notes[0].title.as_str(), notes[0].body.as_str(), notes[0].buttons.len()), ("node 已暂停 · s", "仍处于暂停状态。", 2));
    assert_eq!((notes[1].title.as_str(), notes[1].body.as_str(), notes[1].buttons.len()), ("未能暂停 node · s", "该进程暂停后随即又继续运行，之后不再尝试暂停。手动操作。", 0));
    assert_eq!(notes[0].id, notes[1].id, "同一进程的后来取代先前");
}

/// 与原版的文字相同，两种语言
#[test]
fn wording() {
    let settings = defaults();
    let minutes = |count: u64| Duration::from_secs(count * 60);
    let say = |notice: Notice| notes::performance(&notice, &settings, true);
    let leak = |exhausted_in| Notice { session: Some("s".into()), process: Some("node".into()), root: Some(key(7)), finding: Finding::Leak { from: GB, to: 3 * GB, span: Duration::from_secs(290), exhausted_in } };
    let note = say(leak(Some(minutes(12))));
    assert_eq!((note.title.as_str(), note.subtitle.as_deref(), note.id.as_str()), ("疑似内存泄漏", Some("s"), "leak-7-node"));
    assert_eq!(note.body, "node 的内存在 5 分钟内由 1.0 GB 增至 3.0 GB，仍在增长，约 12 分钟后用尽可用内存。");
    assert_eq!(say(leak(Some(minutes(60)))).body, "node 的内存在 5 分钟内由 1.0 GB 增至 3.0 GB，仍在增长。");
    assert_eq!(say(leak(Some(Duration::from_secs(20)))).body, "node 的内存在 5 分钟内由 1.0 GB 增至 3.0 GB，仍在增长，约 1 分钟后用尽可用内存。");
    assert_eq!(say(Notice { finding: Finding::Leftovers { count: 3, memory: 2 * GB }, ..leak(None) }).body, "node 共 3 个进程已闲置 10 分钟以上，占用 2.0 GB。");
    assert_eq!(say(notice(None, None, Finding::Shortage { percent: 88, swap: GB })).body, "内存压力持续偏高，目前为 88%，已使用交换空间 1.0 GB。");
    let cpu = Finding::Cpu { percent: 1290.7, cores: 14, span: Duration::from_secs(310) };
    assert_eq!(say(notice(None, None, cpu.clone())).body, "会话占用处理器 1290%（共 14 核），已持续 5 分钟。");
    let mut lowering = settings.clone();
    lowering.watch.cpu = Response::LowerPriority;
    assert!(notes::performance(&notice(None, None, cpu.clone()), &lowering, true).body.ends_with("正在降低占用较多的命令的优先级。"));
    assert!(!notes::performance(&notice(None, None, cpu), &lowering, false).body.contains("正在降低"), "不能干预的电脑上不这样说");
    assert!(say(notice(None, None, Finding::Elsewhere)).urgent);

    i18n::with(Language::English, || {
        let note = say(leak(None));
        let cjk = |text: &str| text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c));
        assert!(!cjk(&note.title) && !cjk(&note.body), "{note:?}");
        let note = notes::intervention(&record(InterventionKind::Pause), &settings);
        assert!(note.title.ends_with("Closed sessions") && !cjk(&note.title) && note.body.contains("it ends in 10 seconds unless you resume it"), "{note:?}");
    });
}

/// 通知的文字随设置中的语言，不受应答手机时的语言影响
#[test]
fn written_in_the_language_of_the_application() {
    let s = Scene::new();
    s.set(|app| app.appearance.language = crate::contract::LanguageChoice::English);
    s.reach(true);
    s.alerts.test();
    s.waiting("s-1");
    let notes = s.notes();
    assert_eq!((notes[0].title.as_str(), notes[1].body.contains("Open Claude Code")), ("Test Notification", true));
    let sent = s.sent();
    assert!(sent.len() == 1 && sent[0].language == Language::English, "试发的只在电脑上显示");
}
