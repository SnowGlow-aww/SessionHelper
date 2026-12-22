//! Antigravity 的会话。

use super::Source;
use crate::contract::{Millis, Session};
use crate::sys::System;

/// 数据目录由正在运行的进程得出
pub struct AntigravitySource {}

impl AntigravitySource {
    pub fn new(_system: &System) -> Self {
        AntigravitySource {}
    }
}

impl Source for AntigravitySource {
    fn sessions(&mut self, _now: Millis) -> Vec<Session> {
        vec![]
    }
}
