//! 手机访问：在局域网内以 HTTPS 提供页面，用通行密钥登录；另把通知转发给手机。移植自原版 `Sources/Web/`，由“phone”部分实现，见 DESIGN.md 第 8.5 节。

pub mod access;
pub mod certificate;
pub mod data;
pub mod mdns;
pub mod passkeys;
pub mod push;
pub mod server;

pub use access::Phone;
