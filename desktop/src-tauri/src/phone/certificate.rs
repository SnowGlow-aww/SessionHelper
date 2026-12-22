//! 只供本机名称使用的一套证书：一张以名称限制的根证书，与由它签发、前后衔接的五张服务器证书。与原版 `DER.swift` 相同。

use crate::contract::{CertificateInfo, Millis};
use serde::{Deserialize, Serialize};

/// 存于 `phone.json`，以本机名称为键。二进制一律以 base64 书写
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Certificate {
    /// 根证书的 DER；其私钥签发后即丢弃
    pub root: String,
    pub name: String,
    pub leaves: Vec<Leaf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Leaf {
    pub certificate: String,
    /// PKCS#8；Windows 上另以 DPAPI 加密
    pub key: String,
    pub from: Millis,
    pub until: Millis,
}

impl Certificate {
    pub fn issue(_host: &str, _now: Millis) -> Result<Self, String> {
        Err(crate::t!("本系统不支持此操作"))
    }

    /// 此刻应当使用的一张；全部过期时为 `None`，须重新签发
    pub fn leaf(&self, now: Millis) -> Option<&Leaf> {
        self.leaves.iter().find(|leaf| (leaf.from..leaf.until).contains(&now))
    }

    pub fn info(&self) -> CertificateInfo {
        CertificateInfo { name: self.name.clone(), fingerprint: String::new() }
    }
}
