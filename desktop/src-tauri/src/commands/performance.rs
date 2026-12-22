use super::blocking;
use crate::context::{App, Reply};
use crate::contract::*;
use tauri::State;

#[tauri::command]
pub async fn performance_get(app: State<'_, App>) -> Reply<PerformanceState> {
    Ok((**app.monitor.state().borrow()).clone())
}

#[tauri::command]
pub async fn performance_watch(app: State<'_, App>, visible: bool) -> Reply<()> {
    app.monitor.set_visible(visible);
    Ok(())
}

#[tauri::command]
pub async fn process_control(app: State<'_, App>, action: ProcessAction, target: ProcessTarget) -> Reply<ControlResult> {
    let monitor = app.monitor.clone();
    blocking(move || monitor.control(action, target)).await?
}
