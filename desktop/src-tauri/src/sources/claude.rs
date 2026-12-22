//! Claude Code 的会话、代理与 workflow。

use super::Source;
use crate::contract::{Millis, Session};
use crate::sys::System;
use std::path::PathBuf;

pub struct ClaudeSource {}

impl ClaudeSource {
    /// folder 为设置中指定的数据文件夹；`None` 时依次为 `CLAUDE_CONFIG_DIR` 与默认位置
    pub fn new(_system: &System, _folder: Option<PathBuf>) -> Self {
        ClaudeSource {}
    }
}

impl Source for ClaudeSource {
    fn sessions(&mut self, _now: Millis) -> Vec<Session> {
        vec![]
    }
}
