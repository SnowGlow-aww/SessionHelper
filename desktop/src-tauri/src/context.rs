//! 各部分的实例、它们的连接，以及状态通道。
//!
//! [`App`] 由 Tauri 以 `State<'_, App>` 传给命令，复制它只增加引用计数。它不含窗口：窗口、托盘的动作与事件的转发都在 `shell/`，
//! 因此测试可以直接以 [`App::demo`] 建立，不需要 Tauri。

use crate::alerts::Alerts;
use crate::backup::Backups;
use crate::contract::*;
use crate::files::Paths;
use crate::icons::Icons;
use crate::phone::Phone;
use crate::settings::{Store, UiStore};
use crate::shell::Shell;
use crate::sources::Sessions;
use crate::sys::System;
use crate::t;
use crate::themes::Themes;
use crate::updates::Updates;
use crate::usage::Usage;
use crate::watch::Monitor;
use std::ops::Deref;
use std::sync::{Arc, Weak};
use tokio::sync::watch;

/// 命令的返回：失败时页面收到 `ErrorInfo`，其 message 可直接显示
pub type Reply<T> = Result<T, ErrorInfo>;

impl ErrorInfo {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        ErrorInfo { code, message: message.into() }
    }

    pub fn not_found() -> Self {
        Self::new(ErrorCode::NotFound, t!("没有找到此项，请刷新后再试"))
    }

    pub fn busy() -> Self {
        Self::new(ErrorCode::Busy, t!("正在进行同类操作，请稍候"))
    }

    pub fn unsupported() -> Self {
        Self::new(ErrorCode::Unsupported, t!("本系统不支持此操作"))
    }
}

impl From<std::io::Error> for ErrorInfo {
    fn from(error: std::io::Error) -> Self {
        let code = if error.kind() == std::io::ErrorKind::PermissionDenied { ErrorCode::Denied } else { ErrorCode::Io };
        Self::new(code, error.to_string())
    }
}

/// 一份状态的唯一持有者。更新后，`shell` 转发到窗口，其他部分直接订阅；内容与上次相同时不发出。
pub struct State<T>(watch::Sender<Arc<T>>);

/// 状态中的版本号，由 [`State`] 维护；没有的不必实现
pub trait Revised {
    fn revision(&self) -> Option<u32> {
        None
    }
    fn revise(&mut self, _revision: u32) {}
}

impl<T> State<T> {
    pub fn new(value: T) -> Self {
        State(watch::channel(Arc::new(value)).0)
    }

    pub fn get(&self) -> Arc<T> {
        self.0.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<Arc<T>> {
        self.0.subscribe()
    }
}

impl<T: PartialEq + Revised> State<T> {
    /// 返回内容是否改变。value 中的版本号不必填写
    pub fn set(&self, mut value: T) -> bool {
        self.0.send_if_modified(|current| {
            let revision = current.revision();
            // 比较时不计版本号
            if let Some(revision) = revision {
                value.revise(revision);
            }
            if **current == value {
                return false;
            }
            if let Some(revision) = revision {
                value.revise(revision.wrapping_add(1));
            }
            *current = Arc::new(value);
            true
        })
    }

    /// 在现有内容上更改
    pub fn change(&self, edit: impl FnOnce(&mut T)) -> bool
    where
        T: Clone,
    {
        let mut value = (*self.get()).clone();
        edit(&mut value);
        self.set(value)
    }
}

macro_rules! revised {
    ($($name:ty),*) => { $(impl Revised for $name {
        fn revision(&self) -> Option<u32> { Some(self.revision) }
        fn revise(&mut self, revision: u32) { self.revision = revision; }
    })* };
}
macro_rules! plain {
    ($($name:ty),*) => { $(impl Revised for $name {})* };
}
revised!(SettingsState, SessionsState, PerformanceState);
// UsageStatus 的版本号只在须重新取数时改变，由 usage 自己维护
plain!(UsageStatus, AppInfo, Navigation, PanelState, ThemeState, Vec<ToolIcon>, CatalogState, PhoneState, BackupState, UpdateState, crate::sources::Snapshot, crate::watch::Sample);

#[derive(Clone)]
pub struct App(Arc<Parts>);

/// 供各部分反过来引用，不使整个应用无法释放
#[derive(Clone)]
pub struct WeakApp(Weak<Parts>);

pub struct Parts {
    /// 演示：不读写数据目录、不扫描、不监听端口、不发通知
    pub demo: bool,
    pub paths: Paths,
    pub system: System,
    pub settings: Arc<Store>,
    pub ui: UiStore,
    pub themes: Arc<Themes>,
    pub icons: Arc<Icons>,
    pub usage: Arc<Usage>,
    pub alerts: Arc<Alerts>,
    pub monitor: Arc<Monitor>,
    pub sessions: Arc<Sessions>,
    pub phone: Arc<Phone>,
    pub backup: Arc<Backups>,
    pub updates: Arc<Updates>,
    pub shell: Arc<Shell>,
}

impl Deref for App {
    type Target = Parts;
    fn deref(&self) -> &Parts {
        &self.0
    }
}

impl WeakApp {
    pub fn upgrade(&self) -> Option<App> {
        self.0.upgrade().map(App)
    }
}

impl App {
    /// 依次建立各部分。次序不可变（DESIGN.md 第 2.3 节）：换入待恢复的备份 → 读设置 → 打开用量数据库 → 恢复上次留下的暂停清单 → 扫描与采样 → 手机服务。
    /// 单实例的检查在此之前；托盘图标在 `shell` 首次更新内容时出现。
    pub fn start(system: System, paths: Paths) -> Self {
        crate::backup::finish_restore(&paths);
        let settings = Arc::new(Store::open(&paths.data, system.host.languages()));
        let ui = UiStore::open(&paths.data);
        let usage = Usage::start(&paths, settings.clone());
        Self::build(false, paths, system, settings, ui, usage)
    }

    /// 演示与测试：内容固定，不读写磁盘，也不启动任何线程。
    pub fn demo(system: System) -> Self {
        let settings = Arc::new(Store::memory(crate::demo::settings().app, crate::demo::settings().usage));
        Self::build(true, Paths::demo(), system, settings.clone(), UiStore::memory(), Usage::demo(settings))
    }

    fn build(demo: bool, paths: Paths, system: System, settings: Arc<Store>, ui: UiStore, usage: Arc<Usage>) -> Self {
        let themes = Themes::start(&system, settings.clone());
        let icons = Icons::start(&system, settings.clone());
        let alerts = if demo { Alerts::demo() } else { Alerts::start(&system, settings.clone()) };
        let monitor = if demo { Monitor::demo() } else { Monitor::start(&system, settings.clone(), alerts.clone(), &paths) };
        let sessions = if demo {
            Sessions::demo()
        } else {
            let (alerts, monitor) = (alerts.clone(), monitor.clone());
            // 先提醒、后采样，与原版的次序相同
            Sessions::start(&system, settings.clone(), move |snapshot| {
                alerts.receive(&snapshot);
                monitor.receive(snapshot);
            })
        };
        let phone = if demo { Phone::demo() } else { Phone::open(&paths) };
        let backup = if demo { Backups::demo() } else { Backups::start(&system, &paths, settings.clone(), usage.clone(), alerts.clone()) };
        let updates = if demo { Updates::demo() } else { Updates::open(&paths, settings.clone(), alerts.clone()) };
        let shell = Shell::new(&system, demo);
        alerts.connect(phone.clone());
        let app = App(Arc::new(Parts { demo, paths, system, settings, ui, themes, icons, usage, alerts, monitor, sessions, phone, backup, updates, shell }));
        if !demo {
            app.phone.run(app.downgrade());
            app.updates.run(app.downgrade());
        }
        app
    }

    pub fn downgrade(&self) -> WeakApp {
        WeakApp(Arc::downgrade(&self.0))
    }

    /// 退出之前依次停止：看护（恢复全部已暂停的进程）→ 手机服务。返回后才可退出，因此可能阻塞数百毫秒。
    pub fn stop(&self) {
        self.monitor.shutdown();
        self.phone.stop();
        self.updates.settle();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_content_is_not_sent() {
        let state = State::new(crate::demo::sessions());
        let (mut watch, first) = (state.watch(), state.get().revision);
        watch.mark_unchanged();
        let same = SessionsState { revision: 99, ..(*state.get()).clone() };
        assert!(!state.set(same) && !watch.has_changed().unwrap());
        assert!(state.change(|value| value.sessions.clear()) && watch.has_changed().unwrap());
        assert_eq!(state.get().revision, first + 1);
    }
}
