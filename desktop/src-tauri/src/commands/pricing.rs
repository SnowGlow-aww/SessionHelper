use crate::context::{App, Reply};
use crate::contract::*;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn pricing_list(app: State<'_, App>) -> Reply<PricingTable> {
    app.usage.pricing().await
}

#[tauri::command]
pub async fn pricing_save(app: State<'_, App>, row: PricingRow) -> Reply<()> {
    app.usage.save_pricing(row).await
}

#[tauri::command]
pub async fn pricing_delete(app: State<'_, App>, id: String) -> Reply<()> {
    app.usage.delete_pricing(&id).await
}

#[tauri::command]
pub async fn pricing_reload(app: State<'_, App>) -> Reply<()> {
    app.usage.reload_pricing().await
}

#[tauri::command]
pub async fn pricing_reveal(app: State<'_, App>, handle: AppHandle) -> Reply<()> {
    if app.demo {
        return Ok(());
    }
    handle.opener().reveal_item_in_dir(app.usage.pricing_file()).map_err(|error| ErrorInfo::new(ErrorCode::Io, error.to_string()))
}

#[tauri::command]
pub async fn catalog_get(app: State<'_, App>) -> Reply<CatalogState> {
    Ok((**app.usage.catalog().borrow()).clone())
}

#[tauri::command]
pub async fn catalog_load(app: State<'_, App>, force: bool) -> Reply<()> {
    app.usage.load_catalog(force).await
}

#[tauri::command]
pub async fn catalog_search(app: State<'_, App>, query: CatalogQuery) -> Reply<CatalogPage> {
    app.usage.search_catalog(query).await
}

#[tauri::command]
pub async fn catalog_pick(app: State<'_, App>, draft: CatalogConfig, pick: CatalogPick) -> Reply<CatalogConfig> {
    app.usage.pick_catalog(draft, pick).await
}

#[tauri::command]
pub async fn catalog_import(app: State<'_, App>, keys: Vec<String>) -> Reply<u32> {
    app.usage.import_catalog(keys).await
}

#[tauri::command]
pub async fn catalog_configure(app: State<'_, App>, config: CatalogConfig) -> Reply<CatalogState> {
    app.usage.configure_catalog(config).await
}

#[tauri::command]
pub async fn catalog_sync(app: State<'_, App>) -> Reply<CatalogSyncResult> {
    app.usage.sync_catalog().await
}
