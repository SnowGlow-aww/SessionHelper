//! 外壳：生命周期、窗口、面板、托盘内容、事件的转发与命令行。见 DESIGN.md 第 2.3、3.3、5.3、8.6 节。

pub mod cli;
mod forward;
pub mod instance;
mod place;
mod request;
pub mod shot;
pub mod tray;
mod windows;

pub use windows::{MAIN, PANEL};

use crate::alerts::Meaning;
use crate::context::{App, State};
use crate::contract::*;
use crate::files;
use crate::sys::{Area, ShellEvent, System};
use crate::t;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Window, WindowEvent};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_window_state::StateFlags;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

/// 记住主窗口的大小与位置。不记住是否可见：否则窗口在页面绘制之前就会显示
pub const REMEMBERED: StateFlags = StateFlags::SIZE.union(StateFlags::POSITION).union(StateFlags::MAXIMIZED);
/// 记下只需说明一次的事
const NOTES: &str = "shell.json";
/// 面板因失去焦点而收起后，这段时间内的点按不再打开：点按图标会先使面板失去焦点，随即又触发一次点按
const REOPEN: Duration = Duration::from_millis(200);

/// 面板的打开过程：定位而不显示 → 页面绘制并告知高度 → 显示
#[derive(Default)]
struct Flow {
    /// 图标的位置；上一次的留作没有给出位置时使用
    near: Option<Area>,
    /// 页面最近告知的高度（CSS 像素）；尚未告知时为零
    height: u32,
    shown: bool,
    /// 显示之后已取得过焦点。没有取得的，失去焦点一说无从谈起，不收起
    focused: bool,
    hidden_at: Option<Instant>,
    /// 每次打开加一，过时的等待据此作罢
    turn: u64,
}

pub struct Shell {
    info: State<AppInfo>,
    navigation: State<Navigation>,
    panel: State<PanelState>,
    /// 主窗口可见；已关闭、最小化时为假
    main: watch::Sender<bool>,
    /// 首次绘制已完成的窗口
    ready: watch::Sender<Vec<String>>,
    flow: Mutex<Flow>,
    /// 建立窗口依次进行，以免接连两次要求时建立两个
    creating: tokio::sync::Mutex<()>,
    /// 各部分已停止
    ended: Mutex<bool>,
    /// 数据文件夹的使用权，保持到进程退出
    lock: OnceLock<instance::Lock>,
    /// 建立 Tauri 应用之后才有
    handle: OnceLock<AppHandle>,
    /// 本机能否得知 GPU 的占用；得知之前视为可以
    gpu: OnceLock<bool>,
    /// 演示：窗口照常建立，但不显示，也不取得焦点
    quiet: bool,
    /// 截图时页面地址中的参数。此时窗口须显示，网页引擎才会绘制
    shot: Mutex<Option<String>>,
    /// 正在建立的主窗口以最小化显示，不取得焦点
    minimized: AtomicBool,
}

impl Shell {
    pub fn new(system: &System, demo: bool) -> Arc<Self> {
        let info = if demo { crate::demo::app_info() } else { info(system, true) };
        Arc::new(Shell {
            info: State::new(info),
            navigation: State::new(Navigation { page: MainPage::Usage, session: None, request: 0 }),
            panel: State::new(PanelState { visible: demo, page: None, limit: 900 }),
            main: watch::Sender::new(false),
            ready: watch::Sender::new(vec![]),
            flow: Mutex::default(),
            creating: tokio::sync::Mutex::default(),
            ended: Mutex::new(false),
            lock: OnceLock::new(),
            handle: OnceLock::new(),
            gpu: OnceLock::new(),
            quiet: demo,
            shot: Mutex::default(),
            minimized: AtomicBool::new(false),
        })
    }

    /// 版本、平台、设备名称与本机此刻的能力
    pub fn info(&self) -> watch::Receiver<Arc<AppInfo>> {
        self.info.watch()
    }

    /// 重新得出设备名称与本机的能力。会阻塞
    fn refresh(&self, app: &App) {
        let gpu = *self.gpu.get_or_init(|| app.system.processes.gpu().is_some());
        self.info.set(info(&app.system, gpu));
    }

    pub fn navigation(&self) -> watch::Receiver<Arc<Navigation>> {
        self.navigation.watch()
    }

    pub fn panel(&self) -> watch::Receiver<Arc<PanelState>> {
        self.panel.watch()
    }

    /// 开着面板或主窗口
    pub fn occupied(&self) -> bool {
        self.panel.get().visible || engaged(self.info.get().abilities.tray, self.has_main(), *self.main.borrow())
    }

    /// 没有托盘而主窗口已最小化：这是仅有的入口，自动更新之后须保留
    pub fn lingers(&self) -> bool {
        self.info.get().abilities.tray == TrayKind::None && self.has_main()
    }

    fn has_main(&self) -> bool {
        self.with(|handle| handle.get_webview_window(MAIN).is_some()).unwrap_or(*self.main.borrow())
    }

    /// 尚未建立 Tauri 应用时（测试）没有
    pub fn application(&self) -> Option<AppHandle> {
        self.handle.get().cloned()
    }

    pub fn main_visible(&self) -> watch::Receiver<bool> {
        self.main.subscribe()
    }

    /// 在 Tauri 的 setup 中调用一次：转发各状态，拼写托盘的内容，并处理系统一侧发生的事。lock 为数据文件夹的使用权
    pub fn attach(self: &Arc<Self>, app: &App, handle: AppHandle, mut events: UnboundedReceiver<ShellEvent>, lock: Option<instance::Lock>) {
        let _ = self.handle.set(handle.clone());
        lock.map(|lock| self.lock.set(lock));
        forward::start(app, &handle);
        tray::start(app);
        if !self.quiet {
            request::listen(app);
            // Windows 上首次查询 GPU 须建立计数器，约一秒，因此不在主线程进行
            let target = app.clone();
            tauri::async_runtime::spawn_blocking(move || target.shell.refresh(&target));
            let app = app.clone();
            // 通知中的链接。已在运行时由单实例插件转来
            handle.deep_link().on_open_url(move |event| {
                for link in event.urls() {
                    if let Some(token) = token(link.as_str()) {
                        app.shell.handle(&app, ShellEvent::Activated(token));
                    }
                }
            });
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(event) = events.recv().await {
                app.shell.handle(&app, event);
            }
        });
    }

    // ───────────── 主窗口 ─────────────

    /// 打开主窗口并换到指定的页；page 为 `None` 时为上次所在的设置页。session 为用量页只看的会话
    pub fn open_main(&self, app: &App, page: Option<MainPage>, session: Option<String>) {
        let page = page.unwrap_or(match app.ui.get().window_page {
            MainPage::Usage | MainPage::Pricing => MainPage::Theme,
            page => page,
        });
        self.navigation.change(|state| *state = Navigation { page, session, request: state.request + 1 });
        self.bring_main(app);
    }

    /// 唤出主窗口，不换页；尚未打开的，打开上次所在的页
    pub fn summon(&self, app: &App) {
        if self.with(|handle| handle.get_webview_window(MAIN).is_none()).unwrap_or(true) {
            return self.open_main(app, Some(app.ui.get().window_page), None);
        }
        self.bring_main(app);
    }

    /// 自动更新之后，恢复先前已最小化的主窗口
    pub fn linger(&self, app: &App) {
        self.summon(app);
        self.minimized.store(true, Ordering::Release);
    }

    fn bring_main(&self, app: &App) {
        self.minimized.store(false, Ordering::Release);
        let app = app.clone();
        self.with(|handle| {
            let handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                let _one = app.shell.creating.lock().await;
                if handle.get_webview_window(MAIN).is_none() {
                    return app.shell.create(&app, &handle, MAIN);
                }
                // 尚在载入的，由 ready 显示
                if !app.shell.quiet && app.shell.ready.borrow().iter().any(|label| label == MAIN) {
                    windows::show(&handle, MAIN);
                    app.shell.main.send_replace(true);
                }
            });
        });
    }

    /// 演示时一并建立两个窗口，供核对页面能否载入
    pub fn open_all(&self, app: &App) {
        self.summon(app);
        self.open_panel(app, None, None);
    }

    fn create(&self, app: &App, handle: &AppHandle, label: &'static str) {
        self.ready.send_modify(|ready| ready.retain(|name| name != label));
        let (settings, theme, shot) = (app.settings.get(), app.themes.state().borrow().clone(), self.shot.lock().unwrap().clone());
        let near = self.flow.lock().unwrap().near.filter(|_| label == PANEL);
        let look = windows::Look { theme: &theme, panel: &settings.app.panel, quiet: self.quiet, shot: shot.as_deref() };
        match windows::create(handle, label, &look, near) {
            Ok(window) => windows::paint(&window, &theme),
            Err(error) => {
                log::error!("{label}: {error}");
                if label == PANEL {
                    self.hide_panel();
                }
            }
        }
    }

    // ───────────── 面板 ─────────────

    /// 点按托盘图标：打开或收起面板。near 为图标的位置，没有时由窗口管理器放置
    pub fn toggle_panel(&self, app: &App, near: Option<Area>) {
        if self.panel.get().visible {
            return self.hide_panel();
        }
        if self.flow.lock().unwrap().hidden_at.is_some_and(|at| at.elapsed() < REOPEN) {
            return;
        }
        self.open_panel(app, near, None);
    }

    /// 打开面板；已经打开的，换到指定的页
    pub fn open_panel(&self, app: &App, near: Option<Area>, page: Option<PanelPage>) {
        let options = app.settings.get().app.panel.clone();
        let page = place::panel_page(&options, page);
        let near = near.or_else(|| self.flow.lock().unwrap().near.filter(|_| cfg!(windows)));
        let limit = self.with(|handle| place::panel_limit(windows::screen(handle, near).as_ref())).unwrap_or(900);
        let turn = {
            let mut flow = self.flow.lock().unwrap();
            flow.near = near;
            if !self.panel.get().visible {
                (flow.shown, flow.focused) = (false, false);
                flow.turn += 1;
            }
            flow.turn
        };
        self.panel.change(|state| *state = PanelState { visible: true, page, limit });
        let app = app.clone();
        self.with(|handle| {
            let handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                let one = app.shell.creating.lock().await;
                if handle.get_webview_window(PANEL).is_none() {
                    return app.shell.create(&app, &handle, PANEL);
                }
                drop(one);
                if app.shell.flow.lock().unwrap().shown {
                    // 原已打开，只是换页
                    return windows::show(&handle, PANEL);
                }
                // 页面随即告知高度；没有告知的（高度不变），以先前的高度显示
                tokio::time::sleep(Duration::from_millis(250)).await;
                // 尚在载入的，由 ready 处理
                if app.shell.ready.borrow().iter().any(|label| label == PANEL) {
                    app.shell.reveal_panel(&app, turn);
                }
            });
        });
    }

    pub fn hide_panel(&self) {
        {
            let mut flow = self.flow.lock().unwrap();
            if flow.shown {
                flow.hidden_at = Some(Instant::now());
            }
            (flow.shown, flow.focused) = (false, false);
        }
        self.panel.change(|state| (state.visible, state.page) = (false, None));
        if !self.quiet {
            self.with(|handle| windows::hide(handle, PANEL));
        }
    }

    /// 内容的高度改变（CSS 像素）；打开后首次告知时才显示面板
    pub fn resize_panel(&self, app: &App, height: u32) {
        let (turn, shown) = {
            let mut flow = self.flow.lock().unwrap();
            flow.height = height;
            (flow.turn, flow.shown)
        };
        if shown || self.quiet || !self.panel.get().visible {
            self.refit_panel(app);
        } else {
            self.reveal_panel(app, turn);
        }
    }

    /// 按内容的高度与设置的宽度调整大小与位置。隐藏时同样进行，下次打开即为合适的大小
    pub fn refit_panel(&self, app: &App) {
        let (near, height) = {
            let flow = self.flow.lock().unwrap();
            (flow.near, if flow.height > 0 { flow.height } else { 620 })
        };
        let options = app.settings.get().app.panel.clone();
        self.with(|handle| windows::arrange_panel(handle, &options, height, near));
    }

    /// 显示面板。turn 不是当前这一次，或已经显示、收起的，不作处理
    fn reveal_panel(&self, app: &App, turn: u64) {
        {
            let mut flow = self.flow.lock().unwrap();
            if self.quiet || flow.turn != turn || flow.shown || !self.panel.get().visible {
                return;
            }
            flow.shown = true;
        }
        self.refit_panel(app);
        let near = self.flow.lock().unwrap().near;
        self.with(|handle| {
            if let Some(window) = handle.get_webview_window(PANEL) {
                windows::attach(&window, near);
            }
            windows::show(handle, PANEL);
        });
        // 显示期间又收起了的，以后者为准
        if !self.panel.get().visible {
            self.with(|handle| windows::hide(handle, PANEL));
        }
    }

    // ───────────── 窗口的事件 ─────────────

    /// 页面首次绘制完成：窗口此时才显示，以免出现白屏
    pub fn ready(&self, app: &App, label: &str) {
        // 页面在开发时会告知两次
        self.ready.send_if_modified(|ready| {
            let first = !ready.iter().any(|name| name == label);
            if first {
                ready.push(label.to_string());
            }
            first
        });
        if self.quiet {
            self.main.send_if_modified(|main| label == MAIN && !std::mem::replace(main, true));
            if self.shot.lock().unwrap().is_none() {
                eprintln!("页面已就绪：{label}"); // 不译
                #[cfg(debug_assertions)]
                self.with(|handle| windows::describe(handle, label));
            }
        } else if label == MAIN && self.minimized.swap(false, Ordering::AcqRel) {
            self.with(windows::tuck);
        } else if label == MAIN {
            self.with(|handle| windows::show(handle, MAIN));
            self.main.send_replace(true);
        } else {
            let (app, turn) = (app.clone(), self.flow.lock().unwrap().turn);
            tauri::async_runtime::spawn(async move {
                // 页面应随即告知高度；没有告知的不使面板一直不出现
                tokio::time::sleep(Duration::from_millis(600)).await;
                app.shell.reveal_panel(&app, turn);
            });
        }
    }

    /// 在主线程调用
    pub fn window_event(&self, app: &App, window: &Window, event: &WindowEvent) {
        match (window.label(), event) {
            (PANEL, WindowEvent::Focused(true)) => self.flow.lock().unwrap().focused = true,
            // 失去焦点即收起
            (PANEL, WindowEvent::Focused(false)) if !self.quiet => {
                let leaves = { let flow = self.flow.lock().unwrap(); flow.shown && flow.focused };
                if leaves {
                    self.hide_panel();
                }
            }
            // 移到另一块缩放不同的屏幕后，大小随之改变
            (PANEL, WindowEvent::ScaleFactorChanged { .. }) => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move { app.shell.refit_panel(&app) });
            }
            (PANEL, WindowEvent::CloseRequested { api, .. }) if !self.quiet => {
                api.prevent_close();
                self.hide_panel();
            }
            (MAIN, WindowEvent::CloseRequested { api, .. }) if !self.quiet => {
                if self.info.get().abilities.tray == TrayKind::None {
                    // 没有托盘时关闭窗口便再也看不到应用，因此改为最小化
                    api.prevent_close();
                    let _ = window.minimize();
                    self.main.send_replace(false);
                }
                self.introduce(app);
            }
            (MAIN, WindowEvent::Focused(true) | WindowEvent::Resized(_)) if self.ready.borrow().iter().any(|label| label == MAIN) => {
                let (minimized, focused) = (window.is_minimized().unwrap_or(false), matches!(event, WindowEvent::Focused(_)));
                let tray = self.info.get().abilities.tray;
                self.main.send_if_modified(|main| {
                    let shown = shown(tray, *main, minimized, focused);
                    std::mem::replace(main, shown) != shown
                });
            }
            (_, WindowEvent::ThemeChanged(_)) => {
                let (handle, theme) = (window.app_handle().clone(), app.themes.state().borrow().clone());
                tauri::async_runtime::spawn(async move { windows::tint(&handle, &theme) });
            }
            (label, WindowEvent::Destroyed) => {
                // 页面没有机会自行告知
                app.usage.set_viewer(label, false);
                self.ready.send_modify(|ready| ready.retain(|name| name != label));
                if label == MAIN {
                    self.main.send_replace(false);
                } else {
                    app.monitor.set_visible(false);
                }
            }
            _ => {}
        }
    }

    /// 首次关闭主窗口时说明应用仍在运行，以及从哪里打开
    fn introduce(&self, app: &App) {
        let path = app.paths.data.join(NOTES);
        if files::object(&path).is_some_and(|notes| notes.contains_key("introduced")) {
            return;
        }
        let body = match self.info.get().abilities.tray {
            TrayKind::Click if cfg!(windows) => t!("点按通知区域中的图标可打开面板。图标若收在隐藏的图标中，可将其拖到任务栏上。"),
            TrayKind::Click => t!("点按托盘中的图标可打开面板。"),
            TrayKind::Menu => t!("可从顶栏图标的菜单打开面板。"),
            TrayKind::None => t!("桌面没有显示托盘图标，因此窗口已最小化。GNOME 安装 AppIndicator 扩展后，图标会出现在顶栏。"),
        };
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            app.alerts.plain("shell", t!("Sessions Helper 仍在运行"), body, false);
            if let Err(error) = files::replace(&path, format!("{:#}\n", json!({ "introduced": true })).as_bytes()) {
                log::warn!("{NOTES}: {error}");
            }
        });
    }

    // ───────────── 系统一侧发生的事 ─────────────

    fn handle(&self, app: &App, event: ShellEvent) {
        match event {
            ShellEvent::TogglePanel { near } => self.toggle_panel(app, near),
            ShellEvent::OpenMain(Some(page)) => self.open_main(app, Some(page), None),
            // 以留下的一份运行而已重新安装的，随即换用安装的一份；尚不能退出的，在设置中说明
            ShellEvent::OpenMain(None) => match app.updates.renewed(true).then(|| app.updates.install(app, false)) {
                Some(Ok(0)) => {}
                Some(_) => self.open_main(app, Some(MainPage::General), None),
                None => self.summon(app),
            },
            ShellEvent::OpenSession(id) => match app.sessions.link(&id) {
                Some(link) => self.open_link(&link),
                None => self.open_panel(app, None, Some(PanelPage::Sessions)),
            },
            ShellEvent::Activated(token) => match app.alerts.activated(&token) {
                Some(Meaning::Link(link)) => self.open_link(&link),
                Some(Meaning::Control { action, keys, session, process }) => {
                    let app = app.clone();
                    tauri::async_runtime::spawn_blocking(move || app.monitor.act(action, &keys, &session, &process));
                }
                Some(Meaning::Performance) => self.open_panel(app, None, Some(PanelPage::Performance)),
                Some(Meaning::Page(page)) => self.open_main(app, Some(page), None),
                None => self.summon(app),
            },
            ShellEvent::Changed => {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    app.shell.refresh(&app);
                    app.settings.set_languages(app.system.host.languages());
                    app.themes.refresh();
                });
            }
            ShellEvent::Quit => self.quit(app),
            ShellEvent::Ending(ending) => {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    app.shell.end(&app);
                    ending.finish();
                    // 各部分都已停止，因此关机随后被取消的，也不再留在后台
                    app.shell.with(|handle| handle.exit(0));
                });
            }
        }
    }

    /// 用系统打开一个已核对过的链接
    pub fn open_link(&self, link: &str) {
        // 演示中的会话是虚构的
        if self.quiet {
            return;
        }
        self.with(|handle| {
            use tauri_plugin_opener::OpenerExt;
            if let Err(error) = handle.opener().open_url(link, None::<&str>) {
                log::warn!("{error}");
            }
        });
    }

    // ───────────── 退出 ─────────────

    /// 依次停止各部分，只进行一次；另一处同时要求时，等到停止之后返回。会阻塞
    pub fn end(&self, app: &App) {
        let mut ended = self.ended.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !*ended {
            app.stop();
            *ended = true;
        }
    }

    /// 恢复已暂停的进程、停止手机服务后退出
    pub fn quit(&self, app: &App) {
        self.leave(app, |handle| handle.exit(0));
    }

    /// 恢复备份等之后重新启动。新的进程等到本进程释放数据文件夹后才继续
    pub fn restart(&self, app: &App) {
        self.leave(app, AppHandle::request_restart);
    }

    fn leave(&self, app: &App, then: impl FnOnce(&AppHandle) + Send + 'static) {
        self.hide_panel();
        self.with(|handle| windows::hide(handle, MAIN));
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            app.shell.end(&app);
            app.shell.with(then);
        });
    }

    fn with<R>(&self, work: impl FnOnce(&AppHandle) -> R) -> Option<R> {
        self.handle.get().map(work)
    }
}

/// 主窗口是否正在使用。有托盘时，最小化的也算：更新之后不会恢复。没有托盘时关闭窗口只是最小化，因此只看是否可见，否则永远等不到空闲
fn engaged(tray: TrayKind, exists: bool, visible: bool) -> bool {
    if tray == TrayKind::None { visible } else { exists }
}

/// 取得焦点或改变大小之后，主窗口是否可见。Wayland 上无从得知窗口已最小化，因此没有托盘、关闭只是最小化时，单是大小改变不算作重新打开
fn shown(tray: TrayKind, before: bool, minimized: bool, focused: bool) -> bool {
    !minimized && (before || focused || tray != TrayKind::None)
}

/// 第二次启动时转来的参数。开机启动的不打开窗口；通知中的链接由 deep-link 处理
pub fn started_again(arguments: &[String]) -> Option<ShellEvent> {
    let ignored = |argument: &String| argument == "--background" || cli::is_link(argument);
    (!arguments.iter().any(ignored)).then_some(ShellEvent::OpenMain(None))
}

/// `sessionshelper://<token>`。任何程序都能打开这样的链接，因此只取出 token，其余一概不看
fn token(link: &str) -> Option<String> {
    let text = link.strip_prefix("sessionshelper://")?.trim_end_matches('/');
    (!text.is_empty() && text.len() <= 64 && text.bytes().all(|byte| byte.is_ascii_alphanumeric())).then(|| text.to_string())
}

fn info(system: &System, gpu: bool) -> AppInfo {
    let (control, host) = (system.control.abilities(), &system.host);
    let schemes = [(Tool::Claude, "claude"), (Tool::Codex, "codex"), (Tool::Antigravity, "antigravity")];
    AppInfo {
        version: crate::updates::VERSION.into(),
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
            gpu,
            frontmost: host.frontmost().is_some(),
            cloud: has_desktop_app(),
            links: schemes.into_iter().filter(|(_, scheme)| host.can_open(scheme)).map(|(tool, _)| tool).collect(),
        },
    }
}

/// 云端会话的名称与状态取自 Claude 桌面应用的缓存。Linux 上多数电脑没有它，因此先看有无数据文件夹
fn has_desktop_app() -> bool {
    !cfg!(target_os = "linux") || std::env::home_dir().is_some_and(|home| crate::sources::claude::desktop_folders(&home).iter().any(|folder| folder.is_dir()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::demo::Machine;

    /// 没有托盘时，最小化的主窗口不妨碍自动更新：它只在退出时才会关闭
    #[test]
    fn a_window_kept_minimised_is_not_in_use() {
        assert!(engaged(TrayKind::Click, true, true) && engaged(TrayKind::Click, true, false) && !engaged(TrayKind::Menu, false, false));
        assert!(engaged(TrayKind::None, true, true) && !engaged(TrayKind::None, true, false));
        // 最小化之后随即而来的大小改变，不使它又算作可见
        assert!(!shown(TrayKind::None, false, false, false) && shown(TrayKind::None, false, false, true) && shown(TrayKind::None, true, false, false));
        assert!(shown(TrayKind::Click, false, false, false) && !shown(TrayKind::Click, true, true, true));
    }

    #[test]
    fn only_tokens_are_read_from_links() {
        let id = uuid::Uuid::new_v4().simple().to_string();
        assert_eq!(token(&format!("sessionshelper://{id}")), Some(id.clone()));
        assert_eq!(token(&format!("sessionshelper://{id}/")), Some(id), "系统可能补上斜杠");
        for link in ["sessionshelper://", "sessionshelper://a/b", "sessionshelper://a?b", "https://0123", "sessionshelper://../x", &format!("sessionshelper://{}", "a".repeat(65))] {
            assert_eq!(token(link), None, "{link}");
        }
    }

    #[test]
    fn starting_again_opens_the_window() {
        let given = |text: &str| started_again(&text.split(' ').map(String::from).collect::<Vec<_>>());
        assert_eq!(given("sessions-helper"), Some(ShellEvent::OpenMain(None)));
        assert_eq!((given("sessions-helper --background"), given("sessions-helper sessionshelper://0123")), (None, None));
    }

    /// 没有窗口时各状态仍照常改变；真正的窗口另以演示模式核对
    #[test]
    fn navigation_and_the_panel() {
        let app = App::demo(Machine::demo().system());
        let shell = &app.shell;
        app.ui.set(UiPatch { window_page: Some(MainPage::Pricing), ..UiPatch::default() }).unwrap();
        shell.summon(&app);
        assert_eq!((shell.navigation.get().page, shell.navigation.get().request), (MainPage::Pricing, 1), "唤出时为上次所在的页");
        shell.open_main(&app, None, None);
        assert_eq!((shell.navigation.get().page, shell.navigation.get().request), (MainPage::Theme, 2), "设置按钮打开设置页");
        shell.open_main(&app, Some(MainPage::Usage), Some("x".into()));
        assert_eq!(*shell.navigation.get(), Navigation { page: MainPage::Usage, session: Some("x".into()), request: 3 });

        app.settings.update(|settings, _| (settings.panel.pages, settings.panel.opening_page) = (vec![PanelPage::Sessions, PanelPage::Usage], Some(PanelPage::Usage))).unwrap();
        shell.hide_panel();
        shell.toggle_panel(&app, None);
        assert_eq!(*shell.panel.get(), PanelState { visible: true, page: Some(PanelPage::Usage), limit: 900 });
        shell.toggle_panel(&app, None);
        assert!(!shell.panel.get().visible);
        // 点按图标使面板失去焦点而收起，随即而来的点按不再打开
        shell.flow.lock().unwrap().hidden_at = Some(Instant::now());
        shell.toggle_panel(&app, None);
        assert!(!shell.panel.get().visible);
        shell.flow.lock().unwrap().hidden_at = Instant::now().checked_sub(REOPEN);
        shell.toggle_panel(&app, None);
        assert!(shell.panel.get().visible);
        shell.handle(&app, ShellEvent::Activated("不认识".into()));
        assert_eq!(shell.navigation.get().request, 4, "不认识的 token 只打开主窗口");
    }

    #[test]
    fn everything_stops_once() {
        let app = App::demo(Machine::demo().system());
        app.shell.end(&app);
        app.shell.end(&app);
        assert!(*app.shell.ended.lock().unwrap());
    }
}
