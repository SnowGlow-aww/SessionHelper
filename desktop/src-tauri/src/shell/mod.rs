//! 外壳：生命周期、窗口、面板、托盘内容、事件的转发与命令行。由“shell”部分实现，见 DESIGN.md 第 2.3、3.3、5.3、8.6 节。
//!
//! 现为可用的骨架：能打开两个窗口、转发状态、正常退出；面板的定位、托盘的内容与截图尚未实现。

pub mod cli;
mod forward;
pub mod shot;
pub mod tray;
mod windows;

pub use windows::{MAIN, PANEL};

use crate::alerts::Meaning;
use crate::context::{App, State};
use crate::contract::*;
use crate::sys::{Area, ShellEvent, System};
use std::sync::{Arc, OnceLock};
use tauri::AppHandle;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

pub struct Shell {
    info: State<AppInfo>,
    navigation: State<Navigation>,
    panel: State<PanelState>,
    /// 建立 Tauri 应用之后才有
    handle: OnceLock<AppHandle>,
    /// 演示：窗口照常建立，但不显示，也不取得焦点
    quiet: bool,
}

impl Shell {
    pub fn new(system: &System, demo: bool) -> Arc<Self> {
        let info = if demo { crate::demo::app_info() } else { info(system) };
        Arc::new(Shell {
            info: State::new(info),
            navigation: State::new(Navigation { page: MainPage::Usage, session: None, request: 0 }),
            panel: State::new(PanelState { visible: demo, page: None, limit: 900 }),
            handle: OnceLock::new(),
            quiet: demo,
        })
    }

    /// 版本、平台、设备名称与本机此刻的能力
    pub fn info(&self) -> watch::Receiver<Arc<AppInfo>> {
        self.info.watch()
    }

    pub fn navigation(&self) -> watch::Receiver<Arc<Navigation>> {
        self.navigation.watch()
    }

    pub fn panel(&self) -> watch::Receiver<Arc<PanelState>> {
        self.panel.watch()
    }

    /// 在 Tauri 的 setup 中调用一次：转发各状态，并处理系统一侧发生的事
    pub fn attach(self: &Arc<Self>, app: &App, handle: AppHandle, mut events: UnboundedReceiver<ShellEvent>) {
        let _ = self.handle.set(handle.clone());
        forward::start(app, &handle);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(event) = events.recv().await {
                app.shell.handle(&app, event);
            }
        });
    }

    /// 打开主窗口并换到指定的页；page 为 `None` 时为上次所在的设置页。session 为用量页只看的会话
    pub fn open_main(&self, app: &App, page: Option<MainPage>, session: Option<String>) {
        let page = page.unwrap_or(match app.ui.get().window_page {
            MainPage::Usage | MainPage::Pricing => MainPage::Theme,
            page => page,
        });
        self.navigation.change(|state| *state = Navigation { page, session, request: state.request + 1 });
        self.with(|handle| windows::open_main(handle, self.quiet));
    }

    /// 打开或收起面板。near 为托盘图标的位置，没有时由窗口管理器放置
    pub fn toggle_panel(&self, near: Option<Area>) {
        if self.panel.get().visible {
            return self.hide_panel();
        }
        self.with(|handle| windows::open_panel(handle, near, self.quiet));
        self.panel.change(|state| state.visible = true);
    }

    pub fn hide_panel(&self) {
        self.panel.change(|state| state.visible = false);
        self.with(|handle| windows::hide(handle, PANEL));
    }

    /// 内容的高度改变（CSS 像素）；面板首次调用后才显示
    pub fn resize_panel(&self, app: &App, height: u32) {
        let width = app.settings.get().app.panel.width.max(0) as u32;
        self.with(|handle| windows::resize_panel(handle, width, height));
    }

    /// 页面首次绘制完成：主窗口此时才显示，以免出现白屏
    pub fn ready(&self, label: &str) {
        if self.quiet {
            eprintln!("页面已就绪：{label}"); // 不译
            #[cfg(debug_assertions)]
            self.with(|handle| windows::describe(handle, label));
        } else if label == MAIN {
            self.with(|handle| windows::show(handle, MAIN));
        }
    }

    /// 演示时一并建立两个窗口，供核对页面能否载入
    pub fn open_all(&self) {
        self.with(|handle| {
            windows::open_main(handle, self.quiet);
            windows::open_panel(handle, None, self.quiet);
        });
    }

    fn handle(&self, app: &App, event: ShellEvent) {
        match event {
            ShellEvent::TogglePanel { near } => self.toggle_panel(near),
            ShellEvent::OpenMain(page) => self.open_main(app, page, None),
            ShellEvent::OpenSession(id) => {
                if let Some(link) = app.sessions.link(&id) {
                    self.open_link(&link);
                }
            }
            ShellEvent::Activated(token) => match app.alerts.activated(&token) {
                Some(Meaning::Link(link)) => self.open_link(&link),
                Some(Meaning::Control { action, keys, session, process }) => app.monitor.act(action, &keys, &session, &process),
                Some(Meaning::Performance) => {
                    self.panel.change(|state| state.page = Some(PanelPage::Performance));
                    self.toggle_panel(None);
                }
                None => self.open_main(app, None, None),
            },
            ShellEvent::Changed => {
                self.info.set(info(&app.system));
                app.settings.set_languages(app.system.host.languages());
                app.themes.refresh();
            }
            ShellEvent::Quit => self.quit(app),
            ShellEvent::Ending(ending) => {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    app.stop();
                    ending.finish();
                });
            }
        }
    }

    /// 用系统打开一个已核对过的链接
    pub fn open_link(&self, link: &str) {
        self.with(|handle| {
            use tauri_plugin_opener::OpenerExt;
            if let Err(error) = handle.opener().open_url(link, None::<&str>) {
                log::warn!("{error}");
            }
        });
    }

    /// 恢复已暂停的进程、停止手机服务后退出
    pub fn quit(&self, app: &App) {
        let app = app.clone();
        self.with(move |handle| {
            let handle = handle.clone();
            tauri::async_runtime::spawn_blocking(move || {
                app.stop();
                handle.exit(0);
            });
        });
    }

    /// 恢复备份之后重新启动
    pub fn restart(&self, app: &App) {
        let app = app.clone();
        self.with(move |handle| {
            let handle = handle.clone();
            tauri::async_runtime::spawn_blocking(move || {
                app.stop();
                handle.request_restart();
            });
        });
    }

    fn with(&self, work: impl FnOnce(&AppHandle)) {
        if let Some(handle) = self.handle.get() {
            work(handle);
        }
    }
}

fn info(system: &System) -> AppInfo {
    let (control, host) = (system.control.abilities(), &system.host);
    let schemes = [(Tool::Claude, "claude"), (Tool::Codex, "codex"), (Tool::Antigravity, "antigravity")];
    AppInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        platform: if cfg!(windows) { Platform::Windows } else if cfg!(target_os = "linux") { Platform::Linux } else { Platform::Other },
        device: host.device(),
        cores: std::thread::available_parallelism().map_or(1, |count| count.get() as u32),
        memory: host.load().memory,
        demo: false,
        abilities: Abilities {
            tray: system.tray.kind(),
            pause: control.pause,
            intervene: control.intervene,
            graceful: control.graceful,
            gpu: system.processes.gpu().is_some(),
            frontmost: host.frontmost().is_some(),
            cloud: true,
            links: schemes.into_iter().filter(|(_, scheme)| host.can_open(scheme)).map(|(tool, _)| tool).collect(),
        },
    }
}
