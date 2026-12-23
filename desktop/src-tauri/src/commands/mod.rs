//! 页面可以调用的命令，每个部分一个文件。名称与 `commands.txt`、`src/api/commands.ts` 一致；含义与所属窗口见 DESIGN.md 第 3 节。
//!
//! 命令一律 `async`：非 `async` 的会占用主线程。阻塞的工作放入 [`blocking`]。

pub mod app;
pub mod backup;
pub mod general;
pub mod performance;
pub mod phone;
pub mod pricing;
pub mod sessions;
pub mod settings;
pub mod theme;
pub mod updates;
pub mod usage;

use crate::context::Reply;
use crate::contract::{ErrorCode, ErrorInfo};

/// 在后台线程执行会阻塞的工作
pub async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Reply<T> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|error| ErrorInfo::new(ErrorCode::Internal, error.to_string()))
}
