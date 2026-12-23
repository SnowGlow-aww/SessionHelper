use super::blocking;
use crate::context::{App, Reply};
use crate::contract::*;
use crate::form::{self, Audience};
use crate::t;
use std::path::PathBuf;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, FilePath};

#[tauri::command]
pub async fn settings_get(app: State<'_, App>) -> Reply<SettingsState> {
    Ok((*app.settings.get()).clone())
}

#[tauri::command]
pub async fn settings_form(app: State<'_, App>, section: String) -> Reply<Form> {
    let app = app.inner().clone();
    blocking(move || form::form(&app, Audience::Desktop, Some(&section))).await
}

#[tauri::command]
pub async fn settings_change(app: State<'_, App>, path: String, value: FormValue) -> Reply<()> {
    let app = app.inner().clone();
    blocking(move || form::change(&app, Audience::Desktop, &path, value)).await?
}

/// 演示时不打开系统的对话框
async fn choose(app: &App, work: impl FnOnce() -> Option<FilePath> + Send + 'static) -> Reply<Option<PathBuf>> {
    if app.demo {
        return Ok(None);
    }
    Ok(blocking(work).await?.and_then(|path| path.into_path().ok()))
}

#[tauri::command]
pub async fn settings_choose(app: State<'_, App>, handle: AppHandle, path: String) -> Reply<Outcome> {
    let folder = ["tools.claudeFolder", "backups.folder"].contains(&path.as_str());
    if !folder && !crate::icons::TOOLS.iter().any(|(key, _)| path.strip_prefix("appearance.icons.") == Some(key)) {
        return Err(ErrorInfo::not_found());
    }
    let chosen = choose(&app, move || {
        let dialog = handle.dialog().file();
        if folder { dialog.blocking_pick_folder() } else { dialog.add_filter(t!("图片"), &["png", "jpg", "jpeg", "webp", "ico", "svg"]).blocking_pick_file() }
    });
    let Some(chosen) = chosen.await? else { return Ok(Outcome::Cancelled) };
    let text = chosen.to_string_lossy().into_owned();
    match path.as_str() {
        "tools.claudeFolder" => app.settings.update(|settings, _| settings.tools.claude_folder = text)?,
        "backups.folder" => app.settings.update(|settings, _| settings.backups.folder = text)?,
        _ => {
            let app = app.inner().clone();
            blocking(move || form::choose_icon(&app, &path, &chosen)).await??;
        }
    }
    Ok(Outcome::Done)
}

#[tauri::command]
pub async fn settings_export(app: State<'_, App>, handle: AppHandle) -> Reply<Outcome> {
    let chosen = choose(&app, move || handle.dialog().file().add_filter("JSON", &["json"]).set_file_name(t!("Sessions Helper 设置.json")).blocking_save_file());
    let Some(path) = chosen.await? else { return Ok(Outcome::Cancelled) };
    std::fs::write(path, app.settings.export())?;
    Ok(Outcome::Done)
}

#[tauri::command]
pub async fn settings_import(app: State<'_, App>, handle: AppHandle) -> Reply<ImportResult> {
    let chosen = choose(&app, move || handle.dialog().file().add_filter("JSON", &["json"]).blocking_pick_file());
    let Some(path) = chosen.await? else { return Ok(ImportResult { outcome: Outcome::Cancelled, notes: vec![] }) };
    let result = app.settings.import(&std::fs::read(path)?, &app.paths.home);
    let notes = result.ok_or_else(|| ErrorInfo::new(ErrorCode::Invalid, t!("无法导入：不是 Sessions Helper 的设置文件")))??;
    Ok(ImportResult { outcome: Outcome::Done, notes })
}

#[tauri::command]
pub async fn settings_reset(app: State<'_, App>) -> Reply<()> {
    app.settings.reset()
}
