//! Claude 桌面应用的网页缓存（IndexedDB 的 LevelDB 文件）：由此得知从本机会话派出、在云端运行的会话。
//! 不得打开其中的 `LOCK`；遇到共享冲突时沿用上次的结果。

use crate::contract::Activity;
use std::collections::HashMap;
use std::path::PathBuf;

/// 键为云端会话的编号，值为状态与桌面应用显示的名称
pub type CloudStates = HashMap<String, (Option<Activity>, Option<String>)>;

pub struct DesktopCache {}

impl DesktopCache {
    /// folders 为全部存在的数据目录；同一会话有多份时取较新的
    pub fn new(_folders: Vec<PathBuf>) -> Self {
        DesktopCache {}
    }

    pub fn states(&mut self) -> CloudStates {
        CloudStates::new()
    }
}
