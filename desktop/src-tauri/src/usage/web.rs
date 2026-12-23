//! 汇率与模型价格目录的网络请求，此外本部分不联网。请求不携带任何用户信息，也不保存 Cookie 与缓存。移植自原版 `WebFetch.swift`。

use crate::t;
use std::io::{ErrorKind, Read};
use std::sync::Arc;
use std::time::Duration;
use ureq::Error;

/// 取回一个网址的全部内容，失败时为可以直接显示的原因。会阻塞；测试时可换成固定数据
pub type Fetch = Arc<dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync>;

/// 模型目录实际只有几 MB，超过此值视为异常响应
pub const MAXIMUM: u64 = 32 * 1024 * 1024;

/// 连接或传输停顿多久即放弃，与总时长。模型目录在较慢的网络下读完需要更久
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub stall: Duration,
    pub total: Duration,
    pub bytes: u64,
}

pub fn network() -> Fetch {
    let limits = Limits { stall: Duration::from_secs(15), total: Duration::from_secs(60), bytes: MAXIMUM };
    Arc::new(move |url| get(url, limits))
}

pub fn get(url: &str, limits: Limits) -> Result<Vec<u8>, String> {
    let stall = Some(limits.stall);
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(limits.total))
        .timeout_resolve(stall)
        .timeout_connect(stall)
        .timeout_per_read(stall)
        .timeout_per_write(stall)
        .https_only(url.starts_with("https:"))
        .user_agent("usage-client/1.0")
        .accept("application/json")
        .build();
    let mut response = ureq::Agent::new_with_config(config).get(url).call().map_err(describe)?;
    let body = response.body_mut();
    if body.content_length().is_some_and(|length| length > limits.bytes) {
        return Err(t!("返回的内容过大"));
    }
    // 边读边检查大小：未声明长度的响应也不会被整体读入内存
    let mut data = vec![];
    body.as_reader().take(limits.bytes + 1).read_to_end(&mut data).map_err(|error| describe(error.into()))?;
    if data.len() as u64 > limits.bytes { Err(t!("返回的内容过大")) } else { Ok(data) }
}

/// 常见情况写成界面的语言，其余为库给出的说明
pub fn describe(error: Error) -> String {
    match error {
        Error::StatusCode(status) => format!("HTTP {status}"),
        Error::Timeout(_) | Error::BodyStalled => t!("连接超时"),
        Error::HostNotFound => t!("无法解析服务器地址"),
        Error::ConnectionFailed | Error::ConnectProxyFailed(_) => t!("无法连接到服务器"),
        Error::Tls(_) | Error::Rustls(_) | Error::RequireHttpsOnly(_) => t!("无法建立安全连接"),
        Error::Io(error) => match error.kind() {
            ErrorKind::TimedOut => t!("连接超时"),
            ErrorKind::NetworkUnreachable | ErrorKind::NetworkDown => t!("未连接到互联网"),
            ErrorKind::ConnectionRefused | ErrorKind::HostUnreachable | ErrorKind::AddrNotAvailable => t!("无法连接到服务器"),
            ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe | ErrorKind::UnexpectedEof | ErrorKind::NotConnected => t!("网络连接已中断"),
            // 握手失败由 rustls 包在其中
            _ if error.get_ref().is_some_and(|inner| inner.is::<rustls::Error>() || inner.source().is_some_and(|source| source.is::<rustls::Error>())) => t!("无法建立安全连接"),
            // 标准库没有解析失败的类别：Unix 上为固定的说明，Windows 上为 WSAHOST_NOT_FOUND 等四个编号
            _ if error.to_string().contains("lookup address") || cfg!(windows) && error.raw_os_error().is_some_and(|code| (11001..=11004).contains(&code)) => t!("无法解析服务器地址"),
            _ => error.to_string(),
        },
        other => other.to_string(),
    }
}
