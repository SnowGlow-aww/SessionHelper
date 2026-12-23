use crate::context::{App, Reply};
use crate::contract::*;
use tauri::{State, WebviewWindow};

#[tauri::command]
pub async fn app_info(app: State<'_, App>) -> Reply<AppInfo> {
    Ok((**app.shell.info().borrow()).clone())
}

#[tauri::command]
pub async fn app_ready(app: State<'_, App>, window: WebviewWindow) -> Reply<()> {
    app.shell.ready(&app, window.label());
    Ok(())
}

#[tauri::command]
pub async fn app_quit(app: State<'_, App>) -> Reply<()> {
    app.shell.quit(&app);
    Ok(())
}

#[tauri::command]
pub async fn link_open(app: State<'_, App>, target: LinkTarget) -> Reply<()> {
    let provider = app.usage.status().borrow().rate.provider.clone();
    let link = match target {
        LinkTarget::Repository => "https://github.com/SnowGlow-aww/SessionHelper",
        LinkTarget::Download => crate::updates::PAGE,
        // 汇率只取自两处，署名由来源决定
        LinkTarget::RateProvider if provider.as_deref().is_some_and(|provider| provider.contains("floatrates")) => "https://www.floatrates.com",
        LinkTarget::RateProvider => "https://www.exchangerate-api.com",
        LinkTarget::ModelsDev => "https://models.dev",
        LinkTarget::ModelInfoDev => "https://modelinfo.dev",
        LinkTarget::CcBy => "https://creativecommons.org/licenses/by/4.0/",
    };
    app.shell.open_link(link);
    Ok(())
}

#[tauri::command]
pub async fn main_open(app: State<'_, App>, page: Option<MainPage>, session: Option<String>) -> Reply<()> {
    app.shell.open_main(&app, page, session);
    Ok(())
}

#[tauri::command]
pub async fn navigation_get(app: State<'_, App>) -> Reply<Navigation> {
    Ok((**app.shell.navigation().borrow()).clone())
}

#[tauri::command]
pub async fn panel_get(app: State<'_, App>) -> Reply<PanelState> {
    Ok((**app.shell.panel().borrow()).clone())
}

#[tauri::command]
pub async fn panel_resize(app: State<'_, App>, height: u32) -> Reply<()> {
    app.shell.resize_panel(&app, height);
    Ok(())
}

#[tauri::command]
pub async fn panel_hide(app: State<'_, App>) -> Reply<()> {
    app.shell.hide_panel();
    Ok(())
}

#[tauri::command]
pub async fn ui_get(app: State<'_, App>) -> Reply<UiState> {
    Ok(app.ui.get())
}

#[tauri::command]
pub async fn ui_set(app: State<'_, App>, patch: UiPatch) -> Reply<()> {
    app.ui.set(patch)
}
