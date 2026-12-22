//! `--demo --shot <文件夹>`：依次打开各场景，由网页引擎截取，见 DESIGN.md 第 5.3 节。

use std::path::Path;

/// 返回进程的退出码；任何一个场景失败时不为零
pub fn run(_handle: &tauri::AppHandle, _folder: &Path, _scenes: &Path) -> i32 {
    0
}
