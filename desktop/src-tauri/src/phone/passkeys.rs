//! 通行密钥的登记与核对。移植自原版 `Passkeys.swift`；CBOR 沿用其限制深度与长度的小解析器。

use serde::{Deserialize, Serialize};

/// 二进制以 base64url 书写
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Credential {
    pub id: String,
    /// P-256 公钥的两个坐标，64 字节
    pub key: String,
    pub counter: u32,
    pub synced: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Malformed,
    Challenge,
    Origin,
    RelyingParty,
    NotVerified,
    Algorithm,
    Signature,
    Counter,
}
