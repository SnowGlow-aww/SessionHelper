//! Windows 的系统层，见 DESIGN.md 第 8 节。
//!
//! 与系统打交道的各文件只在 Windows 上编译；`mark`、`memory`、`rules`、`table` 不调用系统接口，在任何系统上都一并测试。
//! 实际的进程、暂停与恢复等由 `tests/windows/` 核对。

#[cfg(windows)]
mod apps;
#[cfg(windows)]
pub mod control;
#[cfg(windows)]
pub mod firewall;
#[cfg(windows)]
pub mod frame;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod handle;
#[cfg(windows)]
pub mod holders;
#[cfg(windows)]
mod host;
pub mod mark;
pub mod memory;
#[cfg(windows)]
mod notifications;
#[cfg(windows)]
pub mod processes;
pub mod rules;
#[cfg(windows)]
mod station;
pub mod table;
#[cfg(windows)]
mod tray;

#[cfg(windows)]
pub use connected::*;

#[cfg(all(windows, not(target_pointer_width = "64")))]
compile_error!("各结构的偏移只适用于 64 位"); // 不译

#[cfg(windows)]
mod connected {
    use super::*;
    use crate::sys::{demo, ShellEvent, System};
    use std::sync::Arc;
    use tokio::sync::mpsc::UnboundedSender;

    /// 只建立对象；托盘用 Tauri 的 `TrayIconBuilder`，首次更新内容时出现。
    /// 点按通知时，系统以其中的链接另启动一次本应用，由单实例插件转交，因此不经过这里
    pub fn connect(app: &tauri::AppHandle, events: UnboundedSender<ShellEvent>) -> System {
        let tray = Arc::new(tray::Icon::new(app.clone(), events.clone()));
        let station = {
            let (tray, events, mut previous) = (tray.clone(), events.clone(), host::appearance());
            station::start(events.clone(), move || {
                tray.refresh();
                let current = host::appearance();
                if current != previous {
                    previous = current;
                    let _ = events.send(ShellEvent::Changed);
                }
            })
        };
        let native = Arc::new(processes::Native::new(host::machine()));
        System { processes: native.clone(), control: native, host: Arc::new(host::Computer::new(station)), tray, notifications: Arc::new(notifications::Toasts::new(&app.config().identifier)) }
    }

    /// 不需要 Tauri 的各部分，供测试取得真实的系统：托盘为虚构的；通知的标识没有登记，因此不会显示
    pub fn system(events: UnboundedSender<ShellEvent>) -> System {
        let native = Arc::new(processes::Native::new(host::machine()));
        let host = Arc::new(host::Computer::new(station::start(events, || {})));
        System { processes: native.clone(), control: native, host, tray: demo::Machine::new(), notifications: Arc::new(notifications::Toasts::new("org.sessionshelper.tests")) }
    }
}
