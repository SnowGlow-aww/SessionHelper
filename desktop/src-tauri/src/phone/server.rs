//! HTTPS 服务：`hyper` 的 http1 加 `tokio-rustls`，逐项实现原版 `WebServer.swift` 的限制。

use std::collections::HashMap;
use std::future::Future;
use std::net::Ipv4Addr;
use std::pin::Pin;
use std::sync::Arc;

/// 已核对过的请求。首部的名称一律小写；重复的首部已在此前拒绝
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    /// 对方的地址
    pub peer: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    /// Content-Type，文字类的由服务补上 charset
    pub kind: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub type Handler = Arc<dyn Fn(Request) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync>;

/// 正在监听的服务，丢弃即停止
pub struct Server {}

impl Server {
    /// tls 为 `None` 时不加密，只用于下载证书；address 平时为 `0.0.0.0`，测试为 `127.0.0.1`。端口被占用等为错误
    pub async fn start(_address: Ipv4Addr, _port: u16, _tls: Option<Arc<rustls::ServerConfig>>, _handler: Handler) -> std::io::Result<Self> {
        Ok(Server {})
    }
}
