use super::blocking;
use crate::context::{App, Reply};
use crate::contract::*;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
pub async fn phone_get(app: State<'_, App>) -> Reply<PhoneState> {
    Ok((**app.phone.state().borrow()).clone())
}

#[tauri::command]
pub async fn phone_pair(app: State<'_, App>) -> Reply<()> {
    app.phone.pair(10, false)
}

#[tauri::command]
pub async fn phone_pair_end(app: State<'_, App>) -> Reply<()> {
    app.phone.end_pairing();
    Ok(())
}

#[tauri::command]
pub async fn phone_offer(app: State<'_, App>, on: bool) -> Reply<()> {
    app.phone.offer(on)
}

#[tauri::command]
pub async fn phone_save_certificate(app: State<'_, App>, handle: AppHandle) -> Reply<Outcome> {
    let Some(certificate) = app.phone.certificate().filter(|_| !app.demo) else { return Ok(Outcome::Cancelled) };
    let chosen = blocking(move || handle.dialog().file().set_file_name("Sessions Helper.cer").blocking_save_file()).await?;
    let Some(path) = chosen.and_then(|path| path.into_path().ok()) else { return Ok(Outcome::Cancelled) };
    std::fs::write(path, certificate)?;
    Ok(Outcome::Done)
}

#[tauri::command]
pub async fn phone_rename(app: State<'_, App>, id: String, name: String) -> Reply<()> {
    app.phone.rename(&id, &name)
}

#[tauri::command]
pub async fn phone_remove(app: State<'_, App>, id: String) -> Reply<()> {
    app.phone.remove(&id)
}

#[tauri::command]
pub async fn phone_sign_out(app: State<'_, App>) -> Reply<()> {
    app.phone.sign_out()
}

/// 会等待用户在系统的窗口中作答
#[tauri::command]
pub async fn phone_firewall(app: State<'_, App>) -> Reply<()> {
    let phone = app.phone.clone();
    blocking(move || phone.open_firewall()).await?
}
