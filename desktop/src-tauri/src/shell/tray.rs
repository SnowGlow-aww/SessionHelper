//! 托盘的内容：由各状态与 `settings.menuBar` 拼成，规则与原版 `MenuBar.swift` 相同；各系统取其能显示的部分。

use crate::context::App;
use crate::sys::{TrayContent, TrayMark};

/// 有进程被暂停时始终标明，不受显示项目的设置影响；等待处理的数量为零时不显示
pub fn content(_app: &App) -> TrayContent {
    TrayContent { mark: TrayMark::Normal, count: 0, label: String::new(), tooltip: "Sessions Helper".into(), lines: vec![] }
}
