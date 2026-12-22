use crate::context::{App, Reply};
use crate::contract::*;
use tauri::{State, WebviewWindow};

#[tauri::command]
pub async fn usage_status(app: State<'_, App>) -> Reply<UsageStatus> {
    Ok((**app.usage.status().borrow()).clone())
}

#[tauri::command]
pub async fn usage_watch(app: State<'_, App>, window: WebviewWindow, visible: bool) -> Reply<()> {
    app.usage.set_viewer(window.label(), visible);
    Ok(())
}

#[tauri::command]
pub async fn usage_report(app: State<'_, App>, query: UsageQuery) -> Reply<UsageReport> {
    app.usage.report(query).await
}

#[tauri::command]
pub async fn usage_requests(app: State<'_, App>, query: UsageQuery, page: u32, page_size: u32) -> Reply<RequestPage> {
    app.usage.requests(query, page, page_size.clamp(1, 200)).await
}

#[tauri::command]
pub async fn usage_sync(app: State<'_, App>) -> Reply<SyncReport> {
    app.usage.sync().await
}

#[tauri::command]
pub async fn usage_rebuild_codex(app: State<'_, App>) -> Reply<SyncReport> {
    app.usage.rebuild_codex().await
}

#[tauri::command]
pub async fn usage_import_cc_switch(app: State<'_, App>) -> Reply<CcSwitchResult> {
    app.usage.import_cc_switch().await
}

#[tauri::command]
pub async fn usage_adopt_cc_switch(app: State<'_, App>) -> Reply<()> {
    app.usage.adopt_cc_switch().await
}

#[tauri::command]
pub async fn usage_refresh_rates(app: State<'_, App>) -> Reply<()> {
    app.usage.refresh_rates().await
}
