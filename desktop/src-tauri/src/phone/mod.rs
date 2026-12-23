//! 手机访问：在局域网内以 HTTPS 提供页面，用通行密钥登录；另把通知转发给手机。移植自原版 `Sources/Web/`，见 DESIGN.md 第 8.5 节。

pub mod access;
mod api;
pub mod certificate;
pub mod data;
pub mod mdns;
mod pages;
pub mod passkeys;
pub mod push;
mod record;
pub mod server;
pub mod vault;

pub use access::Phone;

/// 内容的摘要，供手机判断页面、主题与图标是否改变
pub fn digest(data: &[u8]) -> String {
    vault::encode(&ring::digest::digest(&ring::digest::SHA256, data).as_ref()[..6])
}

#[cfg(test)]
mod tests;
