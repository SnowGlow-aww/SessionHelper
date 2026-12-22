//! 网页推送：内容按 RFC 8291 加密，本机的身份按 RFC 8292 以签名表明。移植自原版 `WebPush.swift`。

use serde::{Deserialize, Serialize};

/// 浏览器给出的订阅。来自网络，建立时逐项核对；只向已知的推送服务发送
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    /// 订阅时所用登录凭据的摘要。通行密钥可能同步到数台设备，以此区分
    pub login: Option<String>,
}
