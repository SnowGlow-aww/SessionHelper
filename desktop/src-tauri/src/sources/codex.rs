//! Codex 的会话。

use super::Source;
use crate::contract::{Millis, Session};
use crate::sys::System;

/// 数据目录由正在运行的进程得出
pub struct CodexSource {}

impl CodexSource {
    pub fn new(_system: &System) -> Self {
        CodexSource {}
    }
}

impl Source for CodexSource {
    fn sessions(&mut self, _now: Millis) -> Vec<Session> {
        vec![]
    }
}
