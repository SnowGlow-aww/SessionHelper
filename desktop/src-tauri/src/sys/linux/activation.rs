//! Wayland 只允许凭用户刚才的操作取得焦点：托盘与通知随点按给出一个凭据，打开窗口时交还给合成器。

use gtk::prelude::GtkWindowExt;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::WebviewWindow;

static KEPT: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// 记下凭据，供随后打开的窗口使用
pub fn keep(token: Option<String>) {
    if let Some(token) = token.filter(|token| !token.is_empty()) {
        *KEPT.lock().unwrap() = Some((token, Instant::now()));
    }
}

fn take() -> Option<String> {
    KEPT.lock().unwrap().take().filter(|(_, at)| at.elapsed() < Duration::from_secs(5)).map(|(token, _)| token)
}

/// 显示窗口之后调用，代替 `set_focus`：有凭据时一并交给合成器。没有凭据时（例如由另一实例唤出）只请求焦点，能否取得由桌面环境决定
pub fn present(window: &WebviewWindow) {
    let target = window.clone();
    let _ = window.run_on_main_thread(move || {
        let Ok(window) = target.gtk_window() else { return };
        if let Some(token) = take() {
            window.set_startup_id(&token);
        }
        window.present();
    });
}
