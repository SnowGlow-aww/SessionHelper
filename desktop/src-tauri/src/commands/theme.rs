use crate::context::{App, Reply};
use crate::contract::*;
use tauri::State;

#[tauri::command]
pub async fn theme_get(app: State<'_, App>) -> Reply<ThemeState> {
    Ok((**app.themes.state().borrow()).clone())
}

#[tauri::command]
pub async fn theme_edit(app: State<'_, App>, id: String) -> Reply<ThemeEditor> {
    app.themes.edit(&id)
}

#[tauri::command]
pub async fn theme_duplicate(app: State<'_, App>) -> Reply<ThemeEditor> {
    app.themes.duplicate()
}

#[tauri::command]
pub async fn theme_change(app: State<'_, App>, id: String, change: ThemeChange) -> Reply<ThemeEditor> {
    app.themes.change(&id, change)
}

#[tauri::command]
pub async fn theme_delete(app: State<'_, App>, id: String) -> Reply<()> {
    app.themes.delete(&id)
}

#[tauri::command]
pub async fn glass_block(app: State<'_, App>, reason: Option<GlassBlock>) -> Reply<()> {
    app.themes.block(reason);
    Ok(())
}

#[tauri::command]
pub async fn icons_get(app: State<'_, App>) -> Reply<Vec<ToolIcon>> {
    Ok((**app.icons.state().borrow()).clone())
}
