//! Linux 的系统层，由“linux”部分实现，见 DESIGN.md 第 8 节。现为空实现：内容取自演示数据。

pub mod guard;
pub mod layer;

use super::{ShellEvent, System};
use tokio::sync::mpsc::UnboundedSender;

/// 只建立对象；托盘以 `ksni` 直接实现，首次更新内容时出现。
pub fn connect(_app: &tauri::AppHandle, _events: UnboundedSender<ShellEvent>) -> System {
    super::demo::system()
}
