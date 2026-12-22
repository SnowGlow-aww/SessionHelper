//! 两个窗口：`main` 需要时建立，关闭即销毁；`panel` 首次打开时建立，此后只隐藏。都先隐藏，页面绘制完成后才显示。

use crate::sys::Area;
use tauri::{AppHandle, LogicalSize, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const MAIN: &str = "main";
pub const PANEL: &str = "panel";

/// 建立窗口须在事件循环之外进行：Windows 上在其回调中建立会死锁
fn create(handle: &AppHandle, label: &'static str, quiet: bool, near: Option<Area>) {
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        let builder = WebviewWindowBuilder::new(&handle, label, WebviewUrl::App("index.html".into()))
            .title("Sessions Helper")
            .visible(false)
            .focused(!quiet)
            // 页面自身不会换到其他地址
            .on_navigation(|url| url.scheme() == "tauri" || matches!(url.host_str(), Some("tauri.localhost" | "127.0.0.1")));
        let builder = if label == PANEL {
            builder.inner_size(560.0, 620.0).decorations(false).resizable(false).maximizable(false).minimizable(false).skip_taskbar(true).always_on_top(true)
        } else {
            builder.inner_size(1240.0, 880.0).min_inner_size(900.0, 560.0)
        };
        match builder.build() {
            Ok(window) => place(&window, near),
            Err(error) => log::error!("{error}"),
        }
    });
}

/// 面板贴近图标，并限制在显示器的工作区之内；由 shell 部分实现
fn place(_window: &WebviewWindow, _near: Option<Area>) {}

pub fn open_main(handle: &AppHandle, quiet: bool) {
    match handle.get_webview_window(MAIN) {
        Some(_) if quiet => {}
        Some(_) => show(handle, MAIN),
        None => create(handle, MAIN, quiet, None),
    }
}

pub fn open_panel(handle: &AppHandle, near: Option<Area>, quiet: bool) {
    match handle.get_webview_window(PANEL) {
        Some(window) => {
            place(&window, near);
            if !quiet {
                show(handle, PANEL);
            }
        }
        None => create(handle, PANEL, quiet, near),
    }
}

pub fn show(handle: &AppHandle, label: &str) {
    if let Some(window) = handle.get_webview_window(label) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn hide(handle: &AppHandle, label: &str) {
    if let Some(window) = handle.get_webview_window(label) {
        let _ = window.hide();
    }
}

pub fn resize_panel(handle: &AppHandle, width: u32, height: u32) {
    if let Some(window) = handle.get_webview_window(PANEL) {
        let _ = window.set_size(LogicalSize::new(width, height));
    }
}

/// 开发时核对：把页面上的文字写到标准错误
#[cfg(debug_assertions)]
pub fn describe(handle: &AppHandle, label: &str) {
    if let Some(window) = handle.get_webview_window(label) {
        let label = label.to_string();
        let _ = window.eval_with_callback("JSON.stringify([{ ...document.documentElement.dataset }, document.body.innerText])", move |text| eprintln!("{label}: {text}"));
    }
}
