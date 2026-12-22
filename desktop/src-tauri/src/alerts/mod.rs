//! 提醒：何时通知、通知的文字，以及同时发给手机。移植自原版 `Live/Alerts.swift`、`Notifier.swift`，由“watch”部分实现。
//!
//! 系统的通知由 [`crate::sys::Notifications`] 发出；其中只出现一次性的 token，含义存于 [`tokens`]。

pub mod notes;
pub mod tokens;
pub mod tracker;

use crate::contract::{Language, ProcessAction, ProcessKey};
use crate::settings::Store;
use crate::sources::Snapshot;
use crate::sys::System;
use crate::watch::{log::Record, pauses::Item, watchdog::Notice};
use std::sync::{Arc, OnceLock};

/// 发给手机的一条通知，内容与电脑上的一致
#[derive(Clone, Debug, PartialEq)]
pub struct PushMessage {
    pub title: String,
    pub subtitle: Option<String>,
    pub body: String,
    /// 相同的取代先前的
    pub tag: String,
    /// 点按后打开的会话
    pub session: Option<String>,
    /// 以上文字所用的语言
    pub language: Language,
}

/// 把通知送往手机，由 `phone::Phone` 实现
pub trait Relay: Send + Sync {
    /// 此刻发出的通知是否会送往手机：已开启、有订阅，且符合 `phone.notify`
    fn reaches(&self) -> bool;
    /// 不阻塞；失败时不影响电脑上的通知
    fn send(&self, message: PushMessage);
}

/// 用户点按通知或其中按钮的含义，由 `shell` 执行
#[derive(Clone, Debug, PartialEq)]
pub enum Meaning {
    /// 在对应应用中打开会话的链接
    Link(String),
    /// 打开面板的性能页
    Performance,
    /// 转交 `Monitor::act`。session 为中文原文
    Control { action: ProcessAction, keys: Vec<ProcessKey>, session: String, process: String },
}

pub struct Alerts {
    relay: OnceLock<Arc<dyn Relay>>,
}

impl Alerts {
    pub fn start(_system: &System, _settings: Arc<Store>) -> Arc<Self> {
        Self::demo()
    }

    /// 不发出任何通知
    pub fn demo() -> Arc<Self> {
        Arc::new(Alerts { relay: OnceLock::new() })
    }

    /// 建立手机服务后调用一次
    pub fn connect(&self, relay: Arc<dyn Relay>) {
        let _ = self.relay.set(relay);
    }

    /// 每次扫描会话后调用：发出应当发出的提醒，撤回已处理的
    pub fn receive(&self, _snapshot: &Snapshot) {}

    /// 性能预警
    pub fn notice(&self, _notice: &Notice) {}

    /// 已执行的自动干预；暂停的附“继续运行”与“结束进程”
    pub fn intervention(&self, _record: &Record) {}

    /// 仍处于暂停状态；text 为说明，已译
    pub fn remind(&self, _item: &Item, _text: &str) {}

    /// 暂停没有生效
    pub fn slipped(&self, _item: &Item) {}

    /// 其他通知，如自动备份失败、已添加手机。文字已译；always 为免打扰时段内也发出，只是不出声
    pub fn plain(&self, _id: &str, _title: String, _body: String, _always: bool) {}

    /// 试发一条
    pub fn test(&self) {}

    /// 取出 token 的含义；每个只能用一次，不认识或已过期的为 `None`
    pub fn activated(&self, token: &str) -> Option<Meaning> {
        tokens::take(token)
    }
}
