//! 比较相邻两次扫描，得出应当发出与应当撤回的提醒。移植自原版的 `AlertTracker`。

use crate::contract::{AppSettings, Millis, Session};
use crate::sources::Snapshot;

/// 时长为毫秒
#[derive(Clone, Debug, PartialEq)]
pub enum AlertKind {
    NeedsAction,
    /// 附本次运行的时长
    Finished(Millis),
    /// 运行途中或刚结束时会话随进程退出，附运行时长
    Exited(Millis),
    /// 附 workflow 名称与完成的代理数
    WorkflowFinished(String, u32),
    /// 附因请求出错停下的代理数
    Limited(u32),
    /// 附代理名称
    Quiet(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub session: Session,
    pub kind: AlertKind,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub alerts: Vec<Alert>,
    /// 已处理或已关闭的会话：撤回其“需要操作”提醒
    pub resolved: Vec<String>,
}

#[derive(Default)]
pub struct AlertTracker {}

impl AlertTracker {
    /// can_deliver 为假时，“需要操作”的提醒暂缓，待可以送达而会话仍在等待时再发出
    pub fn update(&mut self, _snapshot: &Snapshot, _settings: &AppSettings, _now: Millis, _can_deliver: impl Fn(&Session) -> bool) -> Update {
        Update::default()
    }
}
