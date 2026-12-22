use super::blocking;
use crate::context::{App, Reply};
use crate::contract::*;
use crate::t;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn notify_get(app: State<'_, App>) -> Reply<NotifyState> {
    let system = app.system.clone();
    blocking(move || system.notifications.state()).await
}

#[tauri::command]
pub async fn notify_settings(app: State<'_, App>) -> Reply<()> {
    app.system.notifications.open_settings();
    Ok(())
}

#[tauri::command]
pub async fn notify_test(app: State<'_, App>) -> Reply<()> {
    app.alerts.test();
    Ok(())
}

#[tauri::command]
pub async fn sound_play(app: State<'_, App>, name: String) -> Reply<()> {
    app.system.notifications.play(&name);
    Ok(())
}

fn login_item(handle: &AppHandle) -> LoginItemState {
    match handle.autolaunch().is_enabled() {
        Ok(enabled) => LoginItemState { enabled, message: None },
        Err(error) => LoginItemState { enabled: false, message: Some(t!("设置失败：{0}", error)) },
    }
}

#[tauri::command]
pub async fn login_item_get(app: State<'_, App>, handle: AppHandle) -> Reply<LoginItemState> {
    if app.demo {
        return Ok(LoginItemState { enabled: true, message: None });
    }
    blocking(move || login_item(&handle)).await
}

/// 以管理员运行时，Windows 上会写成全体用户，须先检查（DESIGN.md 第 8.6 节）；由 shell 部分补上
#[tauri::command]
pub async fn login_item_set(app: State<'_, App>, handle: AppHandle, enabled: bool) -> Reply<LoginItemState> {
    if app.demo {
        return Ok(LoginItemState { enabled, message: None });
    }
    blocking(move || {
        let manager = handle.autolaunch();
        match if enabled { manager.enable() } else { manager.disable() } {
            Ok(()) => login_item(&handle),
            Err(error) => LoginItemState { message: Some(t!("设置失败：{0}", error)), ..login_item(&handle) },
        }
    })
    .await
}

#[tauri::command]
pub async fn data_folder_open(app: State<'_, App>, handle: AppHandle) -> Reply<()> {
    if app.demo {
        return Ok(());
    }
    handle.opener().open_path(app.paths.data.to_string_lossy(), None::<&str>).map_err(|error| ErrorInfo::new(ErrorCode::Io, error.to_string()))
}
