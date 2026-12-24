//! 清单的解读与核对。不联网，也不读写文件。
//!
//! `proof` 把版本、文件与平台绑在一起：清单或服务器被改动时，不能把旧的安装包冒充为新版本。核对的是实际选中的那一项，且先于下载。

use super::package::Kind;
use super::record::Problem;
use crate::contract::Millis;
use base64::prelude::{Engine, BASE64_STANDARD};
use ring::signature::{UnparsedPublicKey, ED25519};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use tauri::Url;

/// 清单与安装包的上限
pub const MAXIMUM_MANIFEST: u64 = 256 << 10;
pub const MAXIMUM_PACKAGE: u64 = 300 << 20;

/// 更新的来源：清单的地址，只接受的主机，以及两把公钥
#[derive(Clone, Debug)]
pub struct Source {
    pub manifest: String,
    pub host: String,
    /// 备用的下载处，安装包的地址须以此开头；它会转到 store 之下的主机。见 [`super::fetch::package`]
    pub mirror: String,
    pub store: String,
    /// 只用 HTTPS；只有测试以本机的地址代替
    pub secure: bool,
    /// 核对 `proof`：base64 的 32 字节
    pub key: String,
    /// 核对安装包：base64 的 minisign 公钥文件，由插件使用
    pub minisign: String,
}

impl Source {
    pub fn released() -> Self {
        Source {
            manifest: "https://sakimizuki.accr.cc/web/updates/desktop.json".into(),
            host: "sakimizuki.accr.cc".into(),
            mirror: "https://github.com/SnowGlow-aww/SessionHelper/releases/download/".into(),
            store: ".githubusercontent.com".into(),
            secure: true,
            key: "5IHlcwAKYF67wdCARlWwRIaPZ3jFJ+oJ2SCyCMV9ryU=".into(),
            minisign: "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IENENzQxMzE5MjlGRUY3MzIKUldReTkvNHBHUk4wemRqaWhweVQwTXVvTCtOK0lvaDlSQW1aUExrNVFDc3pLUTJxSC9QWndlQW4K".into(),
        }
    }

    /// 清单、安装包，以及各自跳转之后的地址都须符合
    pub fn trusts(&self, url: &Url) -> bool {
        let scheme = if self.secure { "https" } else { "http" };
        // 协议的默认端口不会写出
        url.scheme() == scheme && url.host_str() == Some(&self.host) && (!self.secure || url.port().is_none()) && url.username().is_empty() && url.password().is_none()
    }

    /// 解析之后的地址不含默认端口与 `..`，用户名则会写出，因此比较开头即可
    pub fn mirrors(&self, url: &Url) -> bool {
        !self.mirror.is_empty() && url.as_str().starts_with(&self.mirror)
    }

    /// 备用处跳转之后的地址
    pub fn stores(&self, url: &Url) -> bool {
        let stored = || url.scheme() == "https" && url.host_str().is_some_and(|host| host.ends_with(&self.store)) && url.port().is_none() && url.username().is_empty() && url.password().is_none();
        self.mirrors(url) || !self.store.is_empty() && stored()
    }
}

/// 可用的新版本，已核对过 `proof`
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub version: String,
    /// 清单中的平台键
    pub key: String,
    pub url: Url,
    /// 备用处的同一文件
    pub mirror: Option<Url>,
    pub size: u64,
    pub sha256: String,
    /// 安装包的 minisign 签名，由插件核对
    pub signature: String,
    pub date: Option<Millis>,
    pub changes: Changes,
}

/// 更新内容，键为界面语言
pub type Changes = BTreeMap<String, Vec<String>>;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    pub_date: Option<String>,
    #[serde(default)]
    changes: Value,
    /// 其他平台的一项有误时，不影响本机
    platforms: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct Entry {
    url: Url,
    mirror: Option<String>,
    signature: String,
    sha256: String,
    size: u64,
    proof: String,
}

/// 三段数字的版本号，按数字逐段比较；另有其他字符的不接受。桌面版的版本号一律为三段，插件也只认这种写法
pub fn version(text: &str) -> Option<[u64; 3]> {
    let part = |text: &str| (text.len() <= 9 && text.bytes().all(|byte| byte.is_ascii_digit()) && (text.len() == 1 || !text.starts_with('0'))).then(|| text.parse().ok()).flatten();
    let parts: Vec<u64> = text.split('.').map(part).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// `proof` 所涵盖的内容
pub fn statement(key: &str, version: &str, sha256: &str, size: u64) -> String {
    format!("sessionshelper-update\n{key}\n{version}\n{sha256}\n{size}\n")
}

/// 本机可用的平台键，按优先次序：先为与安装方式相符的，再为通用的，与插件的次序相同。得不出安装方式的只用于得知有无新版本
fn keys(platform: &str, kind: Option<Kind>) -> Vec<String> {
    match kind {
        Some(kind) => vec![format!("{platform}-{}", kind.name()), platform.into()],
        None => std::iter::once(platform.into()).chain(Kind::ALL.iter().map(|kind| format!("{platform}-{}", kind.name()))).collect(),
    }
}

/// 解读清单，得出可用的新版本；没有更高的版本，或没有适用于本机的安装包时为 `None`。platform 如 `linux-x86_64`
pub fn read(data: &[u8], source: &Source, current: &str, platform: &str, kind: Option<Kind>) -> Result<Option<Offer>, Problem> {
    if data.len() as u64 > MAXIMUM_MANIFEST {
        return Err(Problem::Feed);
    }
    let manifest: Manifest = serde_json::from_slice(data).map_err(|_| Problem::Feed)?;
    let (Some(next), Some(now)) = (version(&manifest.version), version(current)) else { return Err(Problem::Feed) };
    if next <= now {
        return Ok(None);
    }
    let Some((key, entry)) = keys(platform, kind).into_iter().find_map(|key| manifest.platforms.get(&key).map(|entry| (key, entry))) else { return Ok(None) };
    let entry = Entry::deserialize(entry).map_err(|_| Problem::Feed)?;
    // 通用的一项可能是另一种安装包，此时只当作没有更新
    if kind.is_some_and(|kind| !kind.fits(entry.url.path())) {
        return Ok(None);
    }
    if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(Problem::Feed);
    }
    let (public, proof) = (BASE64_STANDARD.decode(&source.key), BASE64_STANDARD.decode(&entry.proof));
    let (Ok(public), Ok(proof)) = (public, proof) else { return Err(Problem::Proof) };
    let statement = statement(&key, &manifest.version, &entry.sha256, entry.size);
    UnparsedPublicKey::new(&ED25519, public).verify(statement.as_bytes(), &proof).map_err(|_| Problem::Proof)?;
    if !(1..=MAXIMUM_PACKAGE).contains(&entry.size) {
        return Err(Problem::Package);
    }
    if !source.trusts(&entry.url) {
        return Err(Problem::Address);
    }
    // 备用处不在 proof 之内。不符合的不用，不影响更新
    let mirror = entry.mirror.and_then(|url| Url::parse(&url).ok()).filter(|url| source.mirrors(url));
    let date = manifest.pub_date.and_then(|date| chrono::DateTime::parse_from_rfc3339(&date).ok()).map(|date| date.timestamp_millis());
    Ok(Some(Offer { version: manifest.version, key, url: entry.url, mirror, size: entry.size, sha256: entry.sha256, signature: entry.signature, date, changes: changes(manifest.changes) }))
}

/// 更新内容不在 `proof` 之内，只作文字显示，并限制长短
fn changes(given: Value) -> Changes {
    let all: Changes = serde_json::from_value(given).unwrap_or_default();
    all.into_iter().filter(|(language, _)| ["zh-Hans", "en"].contains(&language.as_str())).map(|(language, lines)| (language, lines.iter().take(20).map(|line| line.chars().take(300).collect()).collect())).collect()
}

/// 下载所得是否即清单所列的文件，且确为这一种安装包
pub fn verify(offer: &Offer, kind: Kind, data: &[u8]) -> Result<(), Problem> {
    let digest: String = ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
    if data.len() as u64 != offer.size || digest != offer.sha256 {
        return Err(Problem::Package);
    }
    if kind.begins(data) { Ok(()) } else { Err(Problem::Contents) }
}
