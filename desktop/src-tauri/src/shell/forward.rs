//! 把各部分的状态转发到窗口：内容改变时以 `state/…` 发出（DESIGN.md 第 3.2 节）。设置改变时，另使主题与图标随之更新。

use super::{MAIN, PANEL};
use crate::context::App;
use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::watch::Receiver;

pub fn start(app: &App, handle: &AppHandle) {
    const BOTH: &[&str] = &[MAIN, PANEL];
    send(handle, app.shell.info(), "state/app", BOTH);
    send(handle, app.shell.navigation(), "state/navigation", &[MAIN]);
    send(handle, app.shell.panel(), "state/panel", &[PANEL]);
    send(handle, app.settings.watch(), "state/settings", BOTH);
    send(handle, app.themes.state(), "state/theme", BOTH);
    send(handle, app.icons.state(), "state/icons", BOTH);
    send(handle, app.sessions.state(), "state/sessions", BOTH);
    send(handle, app.monitor.state(), "state/performance", &[PANEL]);
    send(handle, app.usage.status(), "state/usage", BOTH);
    send(handle, app.usage.catalog(), "state/catalog", &[MAIN]);
    send(handle, app.phone.state(), "state/phone", &[MAIN]);
    send(handle, app.backup.state(), "state/backup", &[MAIN]);

    let (app, mut settings) = (app.clone(), app.settings.watch());
    tauri::async_runtime::spawn(async move {
        while settings.changed().await.is_ok() {
            app.themes.refresh();
            app.icons.refresh();
        }
    });
}

fn send<T: Serialize + Send + Sync + 'static>(handle: &AppHandle, mut state: Receiver<Arc<T>>, name: &'static str, windows: &'static [&'static str]) {
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        while state.changed().await.is_ok() {
            let value = state.borrow_and_update().clone();
            for label in windows.iter().filter(|label| handle.get_webview_window(label).is_some()) {
                if let Err(error) = handle.emit_to(*label, name, &*value) {
                    log::warn!("{name}: {error}");
                }
            }
        }
    });
}
