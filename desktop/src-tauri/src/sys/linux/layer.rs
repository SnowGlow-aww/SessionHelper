//! KDE 的 Wayland 下，以 `gtk-layer-shell` 定位面板。

use crate::sys::Area;

/// 在窗口首次显示之前调用。返回是否已由此接管位置；为假时按普通窗口打开。near 为图标的位置
pub fn attach(_window: &tauri::WebviewWindow, _near: Option<Area>) -> bool {
    false
}
