//! 系统标题栏的颜色。

use crate::contract::ThemeState;

/// Windows 11 以 DWM 设定标题栏的底色与文字，此前的系统只切换明暗。在主线程调用；主题改变时再次调用
pub fn paint(_window: &tauri::WebviewWindow, _theme: &ThemeState) {}
