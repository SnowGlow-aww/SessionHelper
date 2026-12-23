//! 两个窗口：`main` 需要时建立，关闭即销毁；`panel` 首次打开时建立，此后只隐藏。都先隐藏，页面绘制完成后才显示。
//!
//! 其中的函数都可能等待主线程，因此不得在持有锁时调用。

use super::place::{main_size, panel_height, panel_limit, panel_origin, panel_width, reachable, Screen};
use crate::contract::{AppearanceMode, Panel, ThemeState};
use crate::sys::Area;
use tauri::webview::NewWindowResponse;
use tauri::window::Color;
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, PhysicalSize, PixelUnit, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowSizeConstraints};

pub const MAIN: &str = "main";
pub const PANEL: &str = "panel";

/// 建立窗口时的外观与用途
pub struct Look<'a> {
    pub theme: &'a ThemeState,
    pub panel: &'a Panel,
    /// 演示：不取得焦点，网页引擎不留下数据
    pub quiet: bool,
    /// 截图：窗口须显示，网页引擎才会绘制。值为页面地址中的参数
    pub shot: Option<&'a str>,
}

/// 建立窗口须在事件循环之外进行：Windows 上在其回调中建立会死锁。因此本函数不可在主线程调用
pub fn create(handle: &AppHandle, label: &'static str, look: &Look, near: Option<Area>) -> tauri::Result<WebviewWindow> {
    let page = look.shot.map_or_else(|| "index.html".into(), |query| format!("index.html?{query}"));
    let mut builder = WebviewWindowBuilder::new(handle, label, WebviewUrl::App(page.into()))
        .title("Sessions Helper")
        // 截图时网页引擎须显示才会绘制；macOS 上只供开发，不截图，因此始终不显示
        .visible(look.shot.is_some() && !cfg!(target_os = "macos"))
        .focused(!look.quiet)
        .theme(preferred(look.theme.mode))
        .background_color(ground(look.theme, look.theme.mode == AppearanceMode::Dark || look.theme.mode == AppearanceMode::System && handle_is_dark(handle)))
        // 列表以拖动调整次序；系统的拖放处理会使页面收不到这些事件
        .disable_drag_drop_handler()
        // 页面自身不会换到其他地址，也不打开新窗口
        .on_navigation(|url| url.scheme() == "tauri" || url.host_str() == Some("tauri.localhost") || cfg!(debug_assertions) && url.host_str() == Some("127.0.0.1"))
        .on_new_window(|_, _| NewWindowResponse::Deny);
    if look.quiet {
        // 与正在运行的应用分开，也不留下数据。Linux 上不用无痕模式：网页框架只为首个窗口登记页面的协议，而无痕的各窗口互不相通，第二个便打不开
        builder = builder.incognito(!cfg!(target_os = "linux")).data_directory(std::env::temp_dir().join(format!("sessions-helper-demo-{}", std::process::id())));
        if cfg!(windows) {
            // 前半为 wry 的默认参数，另行指定时须一并写出；后者使没有显卡的机器也能以软件绘制 WebGL
            builder = builder.additional_browser_args("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --enable-unsafe-swiftshader --ignore-gpu-blocklist");
        }
    }
    let screen = screen(handle, near);
    if label == PANEL {
        let (width, height) = (panel_width(look.panel, screen.as_ref()), panel_height(620, panel_limit(screen.as_ref())));
        builder = builder.inner_size(width.into(), height.into()).decorations(false).shadow(true).maximizable(false).minimizable(false).skip_taskbar(true).always_on_top(true);
        // GTK 中不可调整大小的窗口也不能由程序改变大小，因此改以上下限相同来固定
        builder = if cfg!(target_os = "linux") { builder.inner_size_constraints(fixed(width, height)) } else { builder.resizable(false) };
        builder.build()
    } else {
        let ((width, height), (least_width, least_height)) = main_size(screen.as_ref());
        let window = builder.inner_size(width, height).min_inner_size(least_width, least_height).center().build()?;
        if !look.quiet {
            settle(&window);
        }
        Ok(window)
    }
}

/// 记住的位置与大小可能属于已拔下的屏幕，或因缩放改变而超出屏幕
fn settle(window: &WebviewWindow) {
    let (Ok(at), Ok(size), Ok(monitors)) = (window.outer_position(), window.outer_size(), window.available_monitors()) else { return };
    let screens: Vec<Screen> = monitors.iter().map(measured).collect();
    let frame = Area { x: at.x.into(), y: at.y.into(), width: size.width.into(), height: size.height.into() };
    if screens.is_empty() || window.is_maximized().unwrap_or(false) {
        return;
    }
    if !reachable(frame, &screens) {
        let _ = window.center();
    }
    if let Some(screen) = window.current_monitor().ok().flatten().as_ref().map(measured) {
        if frame.width > screen.work.width || frame.height > screen.work.height {
            let _ = window.set_size(PhysicalSize::new(frame.width.min(screen.work.width) as u32, frame.height.min(screen.work.height) as u32));
            let _ = window.center();
        }
    }
}

fn measured(monitor: &tauri::Monitor) -> Screen {
    let work = monitor.work_area();
    Screen { work: Area { x: work.position.x.into(), y: work.position.y.into(), width: work.size.width.into(), height: work.size.height.into() }, scale: monitor.scale_factor().max(0.5) }
}

/// 图标所在的屏幕；没有图标的位置时为鼠标所在的，再次为主屏幕
pub fn screen(handle: &AppHandle, near: Option<Area>) -> Option<Screen> {
    let point = near.map(|area| (area.x + area.width / 2.0, area.y + area.height / 2.0)).or_else(|| handle.cursor_position().ok().map(|at| (at.x, at.y)));
    let found = point.and_then(|(x, y)| handle.monitor_from_point(x, y).ok().flatten());
    let first = || handle.available_monitors().ok()?.into_iter().next();
    found.or_else(|| handle.primary_monitor().ok().flatten()).or_else(first).as_ref().map(measured)
}

fn fixed(width: u32, height: u32) -> WindowSizeConstraints {
    let (width, height) = (Some(PixelUnit::Logical(f64::from(width).into())), Some(PixelUnit::Logical(f64::from(height).into())));
    WindowSizeConstraints { min_width: width, min_height: height, max_width: width, max_height: height }
}

/// 使面板的大小合于内容，并贴近图标。没有图标的位置时，Windows 上置于通知区域旁，其他系统由窗口管理器放置
pub fn arrange_panel(handle: &AppHandle, options: &Panel, height: u32, near: Option<Area>) {
    let Some(window) = handle.get_webview_window(PANEL) else { return };
    let screen = screen(handle, near);
    let size = (panel_width(options, screen.as_ref()), panel_height(height, panel_limit(screen.as_ref())));
    let origin = screen.filter(|_| near.is_some() || cfg!(windows)).map(|screen| panel_origin(near, size, &screen)).map(|(x, y)| PhysicalPosition::new(x as i32, y as i32));
    // 先移到所在的屏幕，大小才按该屏幕的缩放换算；换算之后位置可能改变，因此再放一次
    if let Some(origin) = origin {
        let _ = window.set_position(origin);
    }
    // 已由 gtk-layer-shell 接管的面板不受以下各项影响
    #[cfg(target_os = "linux")]
    if crate::sys::linux::layer::resize(&window, size.0, size.1) {
        return;
    }
    if cfg!(target_os = "linux") {
        let _ = window.set_size_constraints(fixed(size.0, size.1));
    }
    let _ = window.set_size(LogicalSize::new(size.0, size.1));
    if let Some(origin) = origin {
        let _ = window.set_position(origin);
    }
}

pub fn show(handle: &AppHandle, label: &str) {
    // 在 macOS 上只供开发，窗口始终不显示，以免打扰正在使用电脑的人
    if cfg!(target_os = "macos") {
        return;
    }
    if let Some(window) = handle.get_webview_window(label) {
        let _ = window.unminimize();
        let _ = window.show();
        // Wayland 下须交还点按托盘或通知时得到的凭据，才能取得焦点
        #[cfg(target_os = "linux")]
        crate::sys::linux::activation::present(&window);
        #[cfg(not(target_os = "linux"))]
        let _ = window.set_focus();
    }
}

/// 以最小化显示主窗口，不取得焦点。在 X11 上须先设定再显示，在 Wayland 上显示之后才能设定
pub fn tuck(handle: &AppHandle) {
    if cfg!(target_os = "macos") {
        return;
    }
    if let Some(window) = handle.get_webview_window(MAIN) {
        let _ = window.minimize();
        let _ = window.show();
        let _ = window.minimize();
    }
}

pub fn hide(handle: &AppHandle, label: &str) {
    if let Some(window) = handle.get_webview_window(label) {
        let _ = window.hide();
    }
}

fn preferred(mode: AppearanceMode) -> Option<Theme> {
    match mode {
        AppearanceMode::System => None,
        AppearanceMode::Light => Some(Theme::Light),
        AppearanceMode::Dark => Some(Theme::Dark),
    }
}

/// 尚无窗口时无从得知系统的明暗，此时视为浅色；页面绘制之前窗口并不显示
fn handle_is_dark(handle: &AppHandle) -> bool {
    handle.webview_windows().values().next().and_then(|window| window.theme().ok()) == Some(Theme::Dark)
}

/// 主题的底色。改变窗口大小时，页面来不及绘制的部分露出的即是它
fn ground(theme: &ThemeState, dark: bool) -> Color {
    let sides = if dark { &theme.dark } else { &theme.light };
    let [red, green, blue] = sides.get("ground").and_then(|color| crate::themes::colors::rgb(color)).unwrap_or([0.93; 3]).map(|part| (part * 255.0).round() as u8);
    Color(red, green, blue, 255)
}

/// 主题改变：系统标题栏、菜单与窗口底色随之改变
pub fn dress(handle: &AppHandle, theme: &ThemeState) {
    for window in handle.webview_windows().values() {
        let _ = window.set_theme(preferred(theme.mode));
    }
    tint(handle, theme);
}

/// 只更新底色与标题栏；系统的明暗改变时使用
pub fn tint(handle: &AppHandle, theme: &ThemeState) {
    for window in handle.webview_windows().values() {
        let dark = window.theme().is_ok_and(|theme| theme == Theme::Dark);
        let _ = window.set_background_color(Some(ground(theme, dark)));
        paint(window, theme);
    }
}

/// Windows 的标题栏颜色与窗口圆角；其他系统的由桌面环境决定
pub fn paint(window: &WebviewWindow, theme: &ThemeState) {
    #[cfg(windows)]
    {
        let (target, theme) = (window.clone(), theme.clone());
        let _ = window.run_on_main_thread(move || crate::sys::windows::frame::paint(&target, &theme));
    }
    let _ = (window, theme);
}

/// KDE 的 Wayland 不允许应用自行定位，由 gtk-layer-shell 接管。每次显示之前都调用，图标的位置可能已经改变
pub fn attach(window: &WebviewWindow, near: Option<Area>) {
    #[cfg(target_os = "linux")]
    {
        let (sender, receiver) = std::sync::mpsc::channel();
        let target = window.clone();
        let work = move || {
            let _ = sender.send(crate::sys::linux::layer::attach(&target, near));
        };
        if window.run_on_main_thread(work).is_ok() {
            let _ = receiver.recv_timeout(std::time::Duration::from_secs(1));
        }
    }
    let _ = (window, near);
}

/// 开发时核对：把页面上的文字写到标准错误
#[cfg(debug_assertions)]
pub fn describe(handle: &AppHandle, label: &str) {
    if let Some(window) = handle.get_webview_window(label) {
        let label = label.to_string();
        let _ = window.eval_with_callback("JSON.stringify([{ ...document.documentElement.dataset }, document.body.innerText])", move |text| eprintln!("{label}: {text}"));
    }
}
