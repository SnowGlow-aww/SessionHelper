//! 以一条专用的会话总线与虚构的桌面服务核对托盘、通知、空闲时间与对比度。没有真实的面板与通知服务，因此只能核对往来的内容。

use super::{run_apart, within, Running, SOON};
use sessions_helper::contract::{GlassBlock, Permission, TrayKind};
use sessions_helper::sys::linux;
use sessions_helper::sys::{Area, Note, ShellEvent, TrayContent, TrayMark};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Value};
use zbus::Connection;

/// 专用的会话总线。没有安装 dbus-daemon 时略过；CI 中必须有
fn with_bus(name: &str, desktop: &str) {
    let started = Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address"]).stdout(Stdio::piped()).spawn();
    let mut daemon = match started {
        Ok(daemon) => daemon,
        Err(error) if std::env::var_os("CI").is_none() => return println!("略过：没有 dbus-daemon（{error}）"),
        Err(error) => panic!("dbus-daemon：{error}"),
    };
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let _daemon = Running(daemon);
    run_apart(name, &[("DBUS_SESSION_BUS_ADDRESS", Some(address.trim())), ("XDG_CURRENT_DESKTOP", Some(desktop)), ("WAYLAND_DISPLAY", Some("wayland-test")), ("DISPLAY", None)]);
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
}

/// 至多等候片刻
fn next(events: &mut UnboundedReceiver<ShellEvent>) -> ShellEvent {
    let mut found = None;
    assert!(within(SOON, || { found = events.try_recv().ok(); found.is_some() }), "没有等到事件");
    found.unwrap()
}

// MARK: 托盘

#[derive(Default)]
struct Watcher(Arc<Mutex<Vec<String>>>);

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: String) {
        self.0.lock().unwrap().push(service);
    }
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
}

const WATCHER: &str = "org.kde.StatusNotifierWatcher";

#[test]
fn trays_in_kde() {
    with_bus("bus::tray", "KDE");
}

#[test]
fn trays_in_gnome() {
    with_bus("bus::tray", "ubuntu:GNOME");
}

#[test]
#[ignore = "由以上两项启动"]
fn tray() {
    let runtime = runtime();
    let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
    let system = linux::system(events);
    let expected = if std::env::var("XDG_CURRENT_DESKTOP").unwrap() == "KDE" { TrayKind::Click } else { TrayKind::Menu };
    // 面板尚未启动
    assert_eq!(system.tray.kind(), TrayKind::None);
    let content = TrayContent { mark: TrayMark::Waiting, count: 2, label: "2 等待".into(), tooltip: "Sessions Helper\n等待处理 2".into(), lines: vec![(Some("s1".into()), "修复 a_b".into())] };
    system.tray.update(content.clone());

    let items = Arc::<Mutex<Vec<String>>>::default();
    let panel = runtime.block_on(async {
        let panel = Connection::session().await.unwrap();
        panel.object_server().at("/StatusNotifierWatcher", Watcher(items.clone())).await.unwrap();
        panel.request_name(WATCHER).await.unwrap();
        panel
    });
    // 面板启动后图标随即出现
    assert_eq!(next(&mut received), ShellEvent::Changed);
    assert_eq!(system.tray.kind(), expected);
    assert!(within(SOON, || !items.lock().unwrap().is_empty()));
    let item = items.lock().unwrap()[0].clone();
    let get = |name: &'static str| -> OwnedValue {
        runtime.block_on(async { panel.call_method(Some(item.as_str()), "/StatusNotifierItem", Some("org.freedesktop.DBus.Properties"), "Get", &("org.kde.StatusNotifierItem", name)).await.unwrap().body().deserialize().unwrap() })
    };
    assert_eq!(String::try_from(get("XAyatanaLabel")).unwrap(), "2 等待");
    assert_eq!(String::try_from(get("Id")).unwrap(), "sessions-helper");
    system.tray.update(TrayContent { label: "3".into(), ..content });
    assert!(within(SOON, || String::try_from(get("XAyatanaLabel")).unwrap() == "3"));

    runtime.block_on(async { panel.call_method(Some(item.as_str()), "/StatusNotifierItem", Some("org.kde.StatusNotifierItem"), "Activate", &(1200i32, 8i32)).await.unwrap() });
    assert_eq!(next(&mut received), ShellEvent::TogglePanel { near: Some(Area { x: 1200.0, y: 8.0, width: 0.0, height: 0.0 }) });

    // 面板退出后回到没有托盘
    runtime.block_on(async { panel.release_name(WATCHER).await.unwrap() });
    assert_eq!(next(&mut received), ShellEvent::Changed);
    assert_eq!(system.tray.kind(), TrayKind::None);
}

// MARK: 通知

type Hints = HashMap<String, OwnedValue>;

#[derive(Clone, Debug, Default)]
struct Shown {
    replaces: u32,
    title: String,
    body: String,
    actions: Vec<String>,
    sound: Option<String>,
    quiet: bool,
    urgency: u8,
    closed: bool,
}

#[derive(Clone, Default)]
struct Center {
    shown: Arc<Mutex<Vec<Shown>>>,
    plain: Arc<Mutex<bool>>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Center {
    fn get_capabilities(&self) -> Vec<String> {
        if *self.plain.lock().unwrap() { vec!["body".into()] } else { ["actions", "body", "body-markup", "sound"].map(String::from).to_vec() }
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(&self, _name: String, replaces: u32, _icon: String, title: String, body: String, actions: Vec<String>, hints: Hints, _limit: i32) -> u32 {
        let text = |name: &str| hints.get(name).and_then(|value| String::try_from(value.try_clone().ok()?).ok());
        let mut shown = self.shown.lock().unwrap();
        let quiet = hints.get("suppress-sound").is_some_and(|value| matches!(**value, Value::Bool(true)));
        let urgency = hints.get("urgency").map_or(0, |value| if let Value::U8(value) = **value { value } else { 0 });
        shown.push(Shown { replaces, title, body, actions, sound: text("sound-name"), quiet, urgency, closed: false });
        if replaces > 0 { replaces } else { shown.len() as u32 }
    }

    fn close_notification(&self, number: u32) {
        self.shown.lock().unwrap()[number as usize - 1].closed = true;
    }

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, number: u32, action: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(emitter: &SignalEmitter<'_>, number: u32, token: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn notification_closed(emitter: &SignalEmitter<'_>, number: u32, reason: u32) -> zbus::Result<()>;
}

#[test]
fn notifies() {
    with_bus("bus::notifications", "KDE");
}

#[test]
#[ignore = "由上一项启动"]
fn notifications() {
    let runtime = runtime();
    let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
    let system = linux::system(events);
    assert_eq!(system.notifications.state().permission, Permission::Unknown);
    let center = Center::default();
    let server = runtime.block_on(async {
        let server = Connection::session().await.unwrap();
        server.object_server().at("/org/freedesktop/Notifications", center.clone()).await.unwrap();
        server.request_name("org.freedesktop.Notifications").await.unwrap();
        server
    });
    assert_eq!(system.notifications.state().permission, Permission::Granted);
    let emitter = SignalEmitter::new(&server, "/org/freedesktop/Notifications").unwrap();
    let shown = |count: usize| {
        assert!(within(SOON, || center.shown.lock().unwrap().len() >= count), "没有收到第 {count} 条");
        std::thread::sleep(Duration::from_millis(100));
        center.shown.lock().unwrap()[count - 1].clone()
    };

    let note = Note {
        id: "action-1".into(),
        title: "修复 <登录>".into(),
        subtitle: Some("Claude Code".into()),
        body: "等待 a & b".into(),
        sound: "default".into(),
        urgent: true,
        open: Some("token-open".into()),
        buttons: vec![("继续运行".into(), "token-resume".into()), ("结束进程".into(), "token-end".into())],
        ..Note::default()
    };
    system.notifications.post(note.clone());
    let first = shown(1);
    assert_eq!((first.title.as_str(), first.body.as_str(), first.urgency, first.sound.as_deref()), ("修复 <登录>", "Claude Code\n等待 a &amp; b", 2, Some("message-new-instant")));
    assert_eq!((first.actions[0].as_str(), &first.actions[2..]), ("default", &["token-resume", "继续运行", "token-end", "结束进程"].map(String::from)[..]));
    // 相同标识的取代先前的；不出声的写明
    system.notifications.post(Note { sound: String::new(), urgent: false, ..note.clone() });
    let second = shown(2);
    assert_eq!((second.replaces, second.quiet, second.sound, second.urgency), (1, true, None, 1));

    // 按钮以 token 为名，每条只能用一次；不认识的动作不理会
    runtime.block_on(async {
        Center::action_invoked(&emitter, 1, "token-forged").await.unwrap();
        Center::action_invoked(&emitter, 77, "default").await.unwrap();
        Center::activation_token(&emitter, 1, "wayland-token").await.unwrap();
        Center::action_invoked(&emitter, 1, "token-end").await.unwrap();
        Center::action_invoked(&emitter, 1, "default").await.unwrap();
    });
    assert_eq!(next(&mut received), ShellEvent::Activated("token-end".into()));
    std::thread::sleep(Duration::from_millis(200));
    assert!(received.try_recv().is_err());

    // 撤回；已由用户关闭的不再撤回，也不再取代
    system.notifications.post(Note { id: "action-2".into(), ..note.clone() });
    shown(3);
    system.notifications.withdraw(&["action-2".into(), "unknown".into()]);
    assert!(within(SOON, || center.shown.lock().unwrap()[2].closed));
    system.notifications.post(Note { id: "action-3".into(), ..note.clone() });
    shown(4);
    runtime.block_on(async { Center::notification_closed(&emitter, 4, 2).await.unwrap() });
    std::thread::sleep(Duration::from_millis(200));
    *center.plain.lock().unwrap() = true;
    system.notifications.post(Note { id: "action-3".into(), sound: "bell".into(), ..note });
    let last = shown(5);
    // 不支持按钮与标记的服务：略去按钮，正文不转义
    assert_eq!((last.replaces, last.actions.len(), last.body.as_str(), last.sound.as_deref()), (0, 0, "Claude Code\n等待 a & b", Some("bell")));
}

// MARK: 空闲、锁定与对比度

struct IdleMonitor;

#[zbus::interface(name = "org.gnome.Mutter.IdleMonitor")]
impl IdleMonitor {
    fn get_idletime(&self) -> u64 {
        321_000
    }
}

struct ScreenSaver;

#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    fn get_active(&self) -> bool {
        true
    }
}

struct Portal(Arc<Mutex<u32>>);

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl Portal {
    fn read_one(&self, group: &str, name: &str) -> zbus::fdo::Result<OwnedValue> {
        match (group, name) {
            ("org.freedesktop.appearance", "contrast") => Ok(OwnedValue::from(*self.0.lock().unwrap())),
            _ => Err(zbus::fdo::Error::Failed("没有此项".into())),
        }
    }

    #[zbus(signal)]
    async fn setting_changed(emitter: &SignalEmitter<'_>, group: &str, name: &str, value: Value<'_>) -> zbus::Result<()>;
}

#[test]
fn follows_the_desktop() {
    with_bus("bus::desktop", "KDE");
}

#[test]
#[ignore = "由上一项启动"]
fn desktop() {
    let runtime = runtime();
    let contrast = Arc::new(Mutex::new(0));
    let server = runtime.block_on(async {
        let server = Connection::session().await.unwrap();
        server.object_server().at("/org/gnome/Mutter/IdleMonitor/Core", IdleMonitor).await.unwrap();
        server.object_server().at("/org/freedesktop/ScreenSaver", ScreenSaver).await.unwrap();
        server.object_server().at("/org/freedesktop/portal/desktop", Portal(contrast.clone())).await.unwrap();
        for name in ["org.gnome.Mutter.IdleMonitor", "org.freedesktop.ScreenSaver", "org.freedesktop.portal.Desktop"] {
            server.request_name(name).await.unwrap();
        }
        server
    });
    let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
    let system = linux::system(events);
    assert_eq!((system.host.idle(), system.host.locked()), (Some(Duration::from_secs(321)), Some(true)));
    assert!(system.host.away());
    // Wayland 下无从得知前台的应用
    assert_eq!((system.host.glass_block(), system.host.frontmost()), (None, None));
    std::thread::sleep(Duration::from_millis(300));
    *contrast.lock().unwrap() = 1;
    let emitter = SignalEmitter::new(&server, "/org/freedesktop/portal/desktop").unwrap();
    runtime.block_on(async { Portal::setting_changed(&emitter, "org.freedesktop.appearance", "contrast", Value::U32(1)).await.unwrap() });
    assert_eq!(next(&mut received), ShellEvent::Changed);
    assert_eq!(system.host.glass_block(), Some(GlassBlock::Contrast));
}

// MARK: X11

/// 以虚拟的 X 服务器核对协议。没有安装 Xvfb 时略过；CI 中必须有
#[test]
fn talks_to_x11() {
    let server = match Command::new("Xvfb").args([":97", "-screen", "0", "640x480x24", "-nolisten", "tcp"]).stderr(Stdio::null()).spawn() {
        Ok(server) => Running(server),
        Err(error) if std::env::var_os("CI").is_none() => return println!("略过：没有 Xvfb（{error}）"),
        Err(error) => panic!("Xvfb：{error}"),
    };
    let mut client = None;
    assert!(within(Duration::from_secs(10), || { client = linux::x11::Client::connect(":97", std::path::Path::new("/nowhere"), None, "localhost").ok(); client.is_some() }));
    let mut client = client.unwrap();
    assert_eq!(client.active().unwrap(), None);
    let before = client.idle().unwrap().expect("Xvfb 应有 MIT-SCREEN-SAVER");
    std::thread::sleep(Duration::from_millis(300));
    assert!(client.idle().unwrap().unwrap() > before);
    drop(server);
    assert!(within(SOON, || client.idle().is_err()));
}
