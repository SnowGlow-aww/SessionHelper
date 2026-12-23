use crate::context::{App, Reply};
use crate::contract::*;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn backup_get(app: State<'_, App>) -> Reply<BackupState> {
    Ok((**app.backup.state().borrow()).clone())
}

#[tauri::command]
pub async fn backup_refresh(app: State<'_, App>) -> Reply<()> {
    app.backup.refresh().await;
    Ok(())
}

#[tauri::command]
pub async fn backup_create(app: State<'_, App>) -> Reply<()> {
    app.backup.create().await
}

#[tauri::command]
pub async fn backup_restore(app: State<'_, App>, id: String) -> Reply<()> {
    app.backup.prepare_restore(&id).await?;
    if !app.demo {
        app.shell.restart(&app);
    }
    Ok(())
}

#[tauri::command]
pub async fn backup_reveal(app: State<'_, App>, handle: AppHandle) -> Reply<()> {
    let Some(folder) = app.backup.folder().filter(|_| !app.demo) else { return Ok(()) };
    crate::backup::archive::make_folder(&folder).map_err(|problem| ErrorInfo::new(ErrorCode::Io, problem.0))?;
    handle.opener().open_path(folder.to_string_lossy(), None::<&str>).map_err(|error| ErrorInfo::new(ErrorCode::Io, error.to_string()))
}
