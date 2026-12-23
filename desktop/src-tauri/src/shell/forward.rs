//! 把各部分的状态转发到窗口：内容改变时以 `state/…` 发出（DESIGN.md 第 3.2 节）。设置改变时，另使主题与图标随之更新。

use super::{windows, MAIN, PANEL};
use crate::context::App;
use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::watch::{self, Receiver};

/// 频繁改变的内容只发往可见的窗口，隐藏期间积下的在重新显示时补发一次；其余随时发出，数量很少
pub fn start(app: &App, handle: &AppHandle) {
    let main = |visible: bool| (MAIN, visible.then(|| app.shell.main_visible()));
    let panel = |visible: bool| (PANEL, visible.then(|| panel_visible(app)));
    send(handle, app.shell.info(), "state/app", vec![main(false), panel(false)]);
    send(handle, app.shell.navigation(), "state/navigation", vec![main(false)]);
    send(handle, app.shell.panel(), "state/panel", vec![panel(false)]);
    send(handle, app.settings.watch(), "state/settings", vec![main(false), panel(false)]);
    send(handle, app.themes.state(), "state/theme", vec![main(false), panel(false)]);
    send(handle, app.icons.state(), "state/icons", vec![main(false), panel(false)]);
    send(handle, app.sessions.state(), "state/sessions", vec![main(true), panel(true)]);
    send(handle, app.monitor.state(), "state/performance", vec![panel(true)]);
    send(handle, app.usage.status(), "state/usage", vec![main(true), panel(true)]);
    send(handle, app.usage.catalog(), "state/catalog", vec![main(false)]);
    send(handle, app.phone.state(), "state/phone", vec![main(false)]);
    send(handle, app.backup.state(), "state/backup", vec![main(false)]);
    send(handle, app.updates.state(), "state/updates", vec![main(false)]);

    let (target, mut settings) = (app.clone(), app.settings.watch());
    tauri::async_runtime::spawn(async move {
        let mut known = settings.borrow_and_update().clone();
        while settings.changed().await.is_ok() {
            let now = settings.borrow_and_update().clone();
            if (&now.app.appearance, &now.app.panel.fonts) != (&known.app.appearance, &known.app.panel.fonts) {
                let app = target.clone();
                // 图标可能须由桌面应用读取
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    app.themes.refresh();
                    app.icons.refresh();
                })
                .await;
            }
            if now.app.panel != known.app.panel {
                target.shell.refit_panel(&target);
            }
            known = now;
        }
    });
    let (handle, mut theme) = (handle.clone(), app.themes.state());
    tauri::async_runtime::spawn(async move {
        while theme.changed().await.is_ok() {
            let theme = theme.borrow_and_update().clone();
            windows::dress(&handle, &theme);
        }
    });
}

fn panel_visible(app: &App) -> Receiver<bool> {
    let mut state = app.shell.panel();
    let (sender, receiver) = watch::channel(state.borrow_and_update().visible);
    tauri::async_runtime::spawn(async move {
        while state.changed().await.is_ok() {
            sender.send_replace(state.borrow_and_update().visible);
        }
    });
    receiver
}

type Target = (&'static str, Option<Receiver<bool>>);

/// 向各窗口分别转发；有可见与否的，不可见时暂不发出
fn send<T: Serialize + Send + Sync + 'static>(handle: &AppHandle, state: Receiver<Arc<T>>, name: &'static str, targets: Vec<Target>) {
    for (label, visible) in targets {
        let (handle, state) = (handle.clone(), state.clone());
        tauri::async_runtime::spawn(relay(state, visible, move |value| {
            if handle.get_webview_window(label).is_some() {
                if let Err(error) = handle.emit_to(label, name, value) {
                    log::warn!("{name}: {error}");
                }
            }
        }));
    }
}

async fn relay<T>(mut state: Receiver<Arc<T>>, mut visible: Option<Receiver<bool>>, emit: impl Fn(&T)) {
    let mut pending = false;
    loop {
        let shown = visible.as_mut().is_none_or(|visible| *visible.borrow_and_update());
        if pending && shown {
            let value = state.borrow_and_update().clone();
            emit(&value);
            pending = false;
        }
        let changed = async {
            match &mut visible {
                Some(visible) => visible.changed().await.is_ok(),
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            changed = state.changed() => match changed {
                Ok(()) => pending = true,
                Err(_) => return,
            },
            alive = changed => if !alive { return },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;

    /// 隐藏期间不发出，重新显示时补发最新的一次；没有新内容则不补发
    #[tokio::test]
    async fn hidden_windows_catch_up_later() {
        let ((state, received), (visible, shown)) = (watch::channel(Arc::new(0)), watch::channel(true));
        let sent = Arc::new(Mutex::new(vec![]));
        let record = sent.clone();
        let worker = tokio::spawn(relay(received, Some(shown), move |value: &i32| record.lock().unwrap().push(*value)));
        let pause = || tokio::time::sleep(Duration::from_millis(20));
        pause().await;
        state.send_replace(Arc::new(1));
        pause().await;
        visible.send_replace(false);
        for value in 2..5 {
            state.send_replace(Arc::new(value));
            pause().await;
        }
        assert_eq!(*sent.lock().unwrap(), [1]);
        for shown in [true, false, true] {
            visible.send_replace(shown);
            pause().await;
        }
        state.send_replace(Arc::new(5));
        pause().await;
        assert_eq!(*sent.lock().unwrap(), [1, 4, 5]);
        drop(state);
        worker.await.unwrap();
    }
}
