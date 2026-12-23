//! 系统标题栏的颜色。

use super::host::light_apps;
use super::rules::color_ref;
use crate::contract::{AppearanceMode, ThemeState};
use tauri::Theme;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWMWINDOWATTRIBUTE};

/// Windows 11 以 DWM 设定标题栏的底色与文字，此前的系统只切换明暗。在主线程调用；主题改变时再次调用。
/// 明暗随系统时，系统的明暗改变后（`WindowEvent::ThemeChanged`）也须再次调用
pub fn paint(window: &tauri::WebviewWindow, theme: &ThemeState) {
    let (chosen, dark) = match theme.mode {
        AppearanceMode::System => (None, !light_apps()),
        AppearanceMode::Light => (Some(Theme::Light), false),
        AppearanceMode::Dark => (Some(Theme::Dark), true),
    };
    // 标题栏的按钮、滚动条与系统菜单随之
    if let Err(error) = window.set_theme(chosen) {
        log::warn!("{error}");
    }
    let Ok(handle) = window.hwnd() else { return };
    let set = |attribute: DWMWINDOWATTRIBUTE, value: u32| {
        // SAFETY: 窗口由 Tauri 持有，在此调用期间有效；这几项的值都是四字节。Windows 10 不认识这几项，返回错误，不必理会
        let _ = unsafe { DwmSetWindowAttribute(handle, attribute, (&raw const value).cast(), 4) };
    };
    let colors = if dark { &theme.dark } else { &theme.light };
    let color = |name: &str| colors.get(name).and_then(|text| color_ref(text));
    if let (Some(ground), Some(text)) = (color("ground"), color("text")) {
        set(DWMWA_CAPTION_COLOR, ground);
        set(DWMWA_TEXT_COLOR, text);
        set(DWMWA_BORDER_COLOR, border(ground, text));
    }
    // 没有标题栏的面板默认是直角
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32);
}

/// 边框比底色略深（浅色）或略浅（深色）：掺入一成半的文字颜色
fn border(ground: u32, text: u32) -> u32 {
    let part = |color: u32, shift: u32| (color >> shift) & 0xff;
    [0, 8, 16].into_iter().fold(0, |color, shift| color | (((part(ground, shift) * 85 + part(text, shift) * 15) / 100) << shift))
}
