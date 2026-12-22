//! 汇总各工具的会话。

use super::Snapshot;
use crate::contract::{AppSettings, Millis, Session, SessionOrder};
use crate::sys::System;

/// 各来源依 `settings.tools` 建立，该项改变时重新建立
pub struct Scanner {}

impl Scanner {
    pub fn new(_system: &System) -> Self {
        Scanner {}
    }

    /// 扫描一次。隐藏的会话按 `raw_name` 匹配
    pub fn scan(&mut self, _settings: &AppSettings, _now: Millis) -> Snapshot {
        Snapshot { sessions: crate::demo::sessions().sessions, hidden: vec![] }
    }
}

/// 次序相同时按名称（[`crate::i18n::compare`]），再按 id
pub fn sort(_sessions: &mut [Session], _order: SessionOrder) {}
