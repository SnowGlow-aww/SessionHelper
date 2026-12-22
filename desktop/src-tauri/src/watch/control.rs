//! 对进程执行干预：经由 [`crate::sys::Control`]，并处理其前后的次序——首次暂停之前先建立守护，请求退出 15 秒后仍未退出的强制结束。

use crate::contract::{InterventionKind, ProcessKey};
use crate::sys::{Paused, System};
use std::path::PathBuf;

pub struct Controller {}

impl Controller {
    /// paused 为暂停清单的位置，交给守护
    pub fn new(_system: &System, _paused: PathBuf) -> Self {
        Controller {}
    }

    /// 返回实际生效的进程；暂停时另有一并停下的上级 shell
    pub fn perform(&self, _kind: InterventionKind, _keys: &[ProcessKey]) -> Paused {
        Paused::default()
    }
}
