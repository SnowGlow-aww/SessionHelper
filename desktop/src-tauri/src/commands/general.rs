use super::blocking;
use crate::context::{App, Reply};
use crate::contract::*;
use crate::t;
use crate::updates::record::Problem;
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
    let system = app.system.clone();
    blocking(move || system.notifications.open_settings()).await
}

#[tauri::command]
pub async fn notify_test(app: State<'_, App>) -> Reply<()> {
    app.alerts.test();
    Ok(())
}

#[tauri::command]
pub async fn sound_play(app: State<'_, App>, name: String) -> Reply<()> {
    let system = app.system.clone();
    blocking(move || system.notifications.play(&name)).await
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

/// 只为当前用户登记。插件在以管理员运行时会写成全体用户，因此自行写入同一处的当前用户一项；停用与查询仍由插件进行
#[cfg(windows)]
fn enable(handle: &AppHandle) -> Result<(), String> {
    use ::windows::core::{w, HSTRING};
    use ::windows::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let command: Vec<u16> = format!("\"{}\" --background", program.display()).encode_utf16().chain([0]).collect();
    // 名称须与插件所用的相同
    let name = HSTRING::from(&handle.package_info().name);
    // SAFETY：各字符串以零结尾，在调用期间有效，长度以字节计
    let written = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Run"), &name, REG_SZ.0, Some(command.as_ptr().cast()), (command.len() * 2) as u32) };
    written.ok().map_err(|error| error.to_string())?;
    // 曾在任务管理器中停用的，另有一项记录，须删去；没有时出错无妨
    let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"), &name) };
    Ok(())
}

#[cfg(not(windows))]
fn enable(handle: &AppHandle) -> Result<(), String> {
    handle.autolaunch().enable().map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn login_item_set(app: State<'_, App>, handle: AppHandle, enabled: bool) -> Reply<LoginItemState> {
    if app.demo {
        return Ok(LoginItemState { enabled, message: None });
    }
    // 登记的会是本进程所在的位置，而留下的一份在重新安装之后即删去
    if enabled && app.updates.aside() {
        return Ok(LoginItemState { enabled: false, message: Some(t!("设置失败：{0}", Problem::Stranded.text())) });
    }
    blocking(move || {
        match if enabled { enable(&handle) } else { handle.autolaunch().disable().map_err(|error| error.to_string()) } {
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
    std::fs::create_dir_all(&app.paths.data)?;
    handle.opener().open_path(app.paths.data.to_string_lossy(), None::<&str>).map_err(|error| ErrorInfo::new(ErrorCode::Io, error.to_string()))
}
