use crate::context::{App, Reply};
use crate::contract::*;
use tauri::State;

#[tauri::command]
pub async fn updates_get(app: State<'_, App>) -> Reply<UpdateState> {
    Ok((**app.updates.state().borrow()).clone())
}

#[tauri::command]
pub async fn updates_check(app: State<'_, App>) -> Reply<()> {
    app.updates.check().await
}

#[tauri::command]
pub async fn updates_install(app: State<'_, App>, force: bool) -> Reply<u32> {
    app.updates.install(&app, force)
}
