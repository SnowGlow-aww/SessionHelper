//! CC Switch 的数据库与显示设置。移植自原版 `CCSwitchSettings.swift`。

use crate::contract::UsageSettings;
use crate::files::Paths;

/// 本机有 CC Switch 的数据（`~/.cc-switch/cc-switch.db`）
pub fn available(_paths: &Paths) -> bool {
    false
}

/// CC Switch 的显示设置套用之后的结果，与会改变的各项（已译）；没有不同时为 `None`
pub fn offer(_paths: &Paths, _current: &UsageSettings) -> Option<(UsageSettings, Vec<String>)> {
    None
}
