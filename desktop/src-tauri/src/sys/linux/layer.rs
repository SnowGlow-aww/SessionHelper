//! KDE 等的 Wayland 下，以 `gtk-layer-shell` 定位面板：普通窗口不能自行决定位置。没有装此库，或合成器不支持时（GNOME），
//! 面板按普通窗口打开；X11 下由 shell 照常定位。
//!
//! 库以 `libloading` 载入，不作为依赖：多数发行版默认不装。

use crate::sys::Area;
use gtk::gdk::prelude::MonitorExt;
use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::{GtkWindowExt, WidgetExt};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;
use tauri::WebviewWindow;

type Window = *mut gtk::ffi::GtkWindow;

/// 所用的几个函数，见 `gtk-layer-shell.h`
struct Shell {
    init: unsafe extern "C" fn(Window),
    is_layer: unsafe extern "C" fn(Window) -> c_int,
    set_namespace: unsafe extern "C" fn(Window, *const c_char),
    set_layer: unsafe extern "C" fn(Window, c_int),
    set_monitor: unsafe extern "C" fn(Window, *mut gtk::gdk::ffi::GdkMonitor),
    set_anchor: unsafe extern "C" fn(Window, c_int, c_int),
    set_margin: unsafe extern "C" fn(Window, c_int, c_int),
    /// 0.6 起才有；此前的版本以另一函数开启键盘
    set_keyboard: Option<unsafe extern "C" fn(Window, c_int)>,
}

const LAYER_TOP: c_int = 2;
const KEYBOARD_ON_DEMAND: c_int = 2;
const LEFT: c_int = 0;
const RIGHT: c_int = 1;
const TOP: c_int = 2;
const BOTTOM: c_int = 3;
/// 与面板及屏幕边缘的距离
const GAP: i32 = 8;

fn shell() -> Option<&'static Shell> {
    static SHELL: OnceLock<Option<Shell>> = OnceLock::new();
    SHELL
        .get_or_init(|| {
            // SAFETY: 函数的签名与该库的头文件一致；库载入后不再卸载
            unsafe {
                let library: &'static Library = Box::leak(Box::new(Library::new("libgtk-layer-shell.so.0").ok()?));
                let supported = library.get::<unsafe extern "C" fn() -> c_int>(b"gtk_layer_is_supported\0").ok()?;
                if supported() == 0 {
                    return None;
                }
                Some(Shell {
                    init: *library.get(b"gtk_layer_init_for_window\0").ok()?,
                    is_layer: *library.get(b"gtk_layer_is_layer_window\0").ok()?,
                    set_namespace: *library.get(b"gtk_layer_set_namespace\0").ok()?,
                    set_layer: *library.get(b"gtk_layer_set_layer\0").ok()?,
                    set_monitor: *library.get(b"gtk_layer_set_monitor\0").ok()?,
                    set_anchor: *library.get(b"gtk_layer_set_anchor\0").ok()?,
                    set_margin: *library.get(b"gtk_layer_set_margin\0").ok()?,
                    set_keyboard: library.get(b"gtk_layer_set_keyboard_mode\0").ok().map(|symbol| *symbol),
                })
            }
        })
        .as_ref()
}

/// 在主线程执行并等待结果；在主线程调用时立即执行
fn on_main<T: Send + 'static>(window: &WebviewWindow, work: impl FnOnce(&WebviewWindow) -> Option<T> + Send + 'static) -> Option<T> {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let target = window.clone();
    window.run_on_main_thread(move || _ = sender.send(work(&target))).ok()?;
    receiver.recv_timeout(std::time::Duration::from_secs(3)).ok().flatten()
}

/// 面板贴近图标：靠图标所在的一侧，左右居中于图标而不超出屏幕。都是逻辑坐标
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub top: bool,
    /// 与屏幕左边的距离；None 为靠右
    pub left: Option<i32>,
}

/// screen 为图标所在的屏幕（左、上、宽、高）
pub fn place(near: Option<(i32, i32)>, screen: (i32, i32, i32, i32), width: i32) -> Place {
    let Some((x, y)) = near else { return Place { top: false, left: None } };
    let (x, y) = (x - screen.0, y - screen.1);
    let most = (screen.2 - width - GAP).max(GAP);
    Place { top: y < screen.3 / 2, left: Some((x - width / 2).clamp(GAP, most)) }
}

/// 每次显示面板之前调用，首次须在窗口建立之后、显示之前。返回是否已由此接管位置；为假时按普通窗口打开。near 为图标的位置
pub fn attach(window: &WebviewWindow, near: Option<Area>) -> bool {
    if !super::host::is_wayland() {
        return false;
    }
    on_main(window, move |window| {
        let window = window.gtk_window().ok()?;
        let (display, shell) = (window.display(), shell()?);
        let raw: Window = window.upcast_ref_window();
        let near = near.map(|area| (area.x as i32, area.y as i32));
        // 坐标由面板给出，个别环境中并不准确：不在任何屏幕之内时视为没有
        let monitors: Vec<_> = (0..display.n_monitors()).filter_map(|index| display.monitor(index)).collect();
        let inside = |monitor: &&gtk::gdk::Monitor, (x, y): (i32, i32)| {
            let area = monitor.geometry();
            (area.x()..area.x() + area.width()).contains(&x) && (area.y()..area.y() + area.height()).contains(&y)
        };
        let near = near.filter(|point| monitors.iter().any(|monitor| inside(&monitor, *point)));
        let monitor = near.and_then(|point| monitors.iter().find(|monitor| inside(monitor, point)));
        // SAFETY: 都在主线程调用，窗口与屏幕在调用期间有效
        unsafe {
            if (shell.is_layer)(raw) == 0 {
                // 须在窗口取得系统资源之前声明；已经取得的先行释放，再次显示时重新取得
                if window.is_realized() {
                    window.hide();
                    window.unrealize();
                }
                (shell.init)(raw);
                (shell.set_namespace)(raw, c"sessions-helper".as_ptr());
                (shell.set_layer)(raw, LAYER_TOP);
                if let Some(set_keyboard) = shell.set_keyboard {
                    set_keyboard(raw, KEYBOARD_ON_DEMAND);
                }
            }
            // 尚未显示时，这是 shell 所要求的大小；这类窗口只看 size_request，因此照样写入
            let (width, height) = window.size();
            window.set_size_request(width, height);
            let spot = match monitor {
                Some(monitor) => {
                    let area = monitor.geometry();
                    (shell.set_monitor)(raw, monitor.to_glib_none().0);
                    place(near, (area.x(), area.y(), area.width(), area.height()), width)
                }
                None => place(None, (0, 0, 0, 0), width),
            };
            for (edge, on) in [(TOP, spot.top), (BOTTOM, !spot.top), (LEFT, spot.left.is_some()), (RIGHT, spot.left.is_none())] {
                (shell.set_anchor)(raw, edge, on.into());
                (shell.set_margin)(raw, edge, if edge == LEFT { spot.left.unwrap_or(0) } else { GAP });
            }
        }
        Some(())
    })
    .is_some()
}

/// 更改已接管的面板的大小（逻辑像素）：这类窗口不受 `set_size` 影响，只看所要求的大小。返回是否已由此更改；为假时照常使用 `set_size`
pub fn resize(window: &WebviewWindow, width: u32, height: u32) -> bool {
    if !super::host::is_wayland() {
        return false;
    }
    on_main(window, move |window| {
        let window = window.gtk_window().ok()?;
        // SAFETY: 在主线程调用，窗口有效
        let layered = unsafe { (shell()?.is_layer)(window.upcast_ref_window()) != 0 };
        layered.then(|| {
            window.set_size_request(width as i32, height as i32);
            window.resize(width as i32, height as i32);
        })
    })
    .is_some()
}

trait Raw {
    fn upcast_ref_window(&self) -> Window;
}

impl Raw for gtk::ApplicationWindow {
    fn upcast_ref_window(&self) -> Window {
        let window: *mut gtk::ffi::GtkApplicationWindow = self.to_glib_none().0;
        window.cast::<c_void>().cast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_stay_on_the_screen() {
        let screen = (1920, 0, 2560, 1440);
        assert_eq!(place(Some((4460, 1430)), screen, 560), Place { top: false, left: Some(2560 - 560 - GAP) });
        assert_eq!(place(Some((3000, 10)), screen, 560), Place { top: true, left: Some(800) });
        assert_eq!(place(Some((1925, 700)), screen, 560), Place { top: true, left: Some(GAP) });
        // 面板比屏幕还宽，或不知道图标的位置
        assert_eq!(place(Some((100, 5)), (0, 0, 400, 800), 560).left, Some(GAP));
        assert_eq!(place(None, screen, 560), Place { top: false, left: None });
    }
}
