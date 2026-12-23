use crate::context::{App, Reply};
use crate::contract::*;
use crate::t;
use tauri::State;

#[tauri::command]
pub async fn sessions_get(app: State<'_, App>) -> Reply<SessionsState> {
    Ok((**app.sessions.state().borrow()).clone())
}

#[tauri::command]
pub async fn session_open(app: State<'_, App>, id: String) -> Reply<()> {
    let link = match app.sessions.link(&id) {
        Some(link) => Some(link),
        None => app.usage.session_link(id).await,
    };
    app.shell.open_link(&link.ok_or_else(|| ErrorInfo::new(ErrorCode::Disabled, t!("此会话没有可以打开的链接")))?);
    Ok(())
}

#[tauri::command]
pub async fn cloud_open(app: State<'_, App>, id: String) -> Reply<()> {
    let link = app.sessions.cloud_link(&id).ok_or_else(ErrorInfo::not_found)?;
    app.shell.open_link(&link);
    Ok(())
}
