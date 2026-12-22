//! 网页推送：把通知加密后交给手机浏览器所属的推送服务（Apple、Google 等）转送，手机不在同一局域网也能收到。移植自原版 `WebPush.swift`。
//!
//! 内容按 RFC 8291 加密，只有该手机的浏览器能够解开；本机的身份按 RFC 8292（VAPID）以签名表明。

use super::passkeys::on_curve;
use super::vault::{self, Secret};
use crate::alerts::PushMessage;
use crate::{i18n, t};
use hyper::Uri;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256};
use ring::error::Unspecified;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use ring::{hkdf, hmac};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::io::Read;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

/// 浏览器给出的订阅。来自网络，建立时逐项核对；只向已知的推送服务发送
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    pub endpoint: String,
    /// 手机的公钥：未压缩的 P-256 坐标，65 字节
    #[serde(with = "vault::bytes")]
    pub p256dh: Vec<u8>,
    #[serde(with = "vault::bytes")]
    pub auth: Vec<u8>,
    /// 订阅时所用登录凭据的摘要。通行密钥可能同步到数台设备，以此区分
    pub login: Option<String>,
}

impl Subscription {
    pub fn new(endpoint: &str, p256dh: Vec<u8>, auth: Vec<u8>, login: Option<String>) -> Option<Self> {
        (address(endpoint).is_some() && p256dh.len() == 65 && on_curve(&p256dh) && auth.len() == 16).then(|| Subscription { endpoint: endpoint.into(), p256dh, auth, login })
    }
}

const HOSTS: [&str; 3] = ["web.push.apple.com", "fcm.googleapis.com", "updates.push.services.mozilla.com"];
const SUFFIXES: [&str; 2] = [".push.apple.com", ".notify.windows.com"];

/// 只向已知的推送服务发送，以免登录者借本机访问任意网址
pub fn address(endpoint: &str) -> Option<Uri> {
    if endpoint.len() > 2048 || endpoint.contains('#') {
        return None;
    }
    let uri: Uri = endpoint.parse().ok()?;
    let host = uri.host()?.to_lowercase();
    // 没有用户名与口令，端口只能是默认的
    let authority = uri.authority()?.as_str().to_lowercase();
    let plain = authority == host || authority == format!("{host}:443");
    let letters = host.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || [b'-', b'.'].contains(&byte));
    let known = HOSTS.contains(&host.as_str()) || SUFFIXES.iter().any(|suffix| host.ends_with(suffix));
    (uri.scheme_str() == Some("https") && plain && letters && known).then_some(uri)
}

// ───────────── 内容 ─────────────

/// 加密后的上限为 4096 字节，其中 86 字节为开头，另有 1 字节分隔与 16 字节校验
const MAXIMUM_BODY: usize = 4096;
pub const MAXIMUM_PAYLOAD: usize = MAXIMUM_BODY - 86 - 17;

/// 采用声明式网页推送的格式：Safari 不经 service worker 直接显示，其他浏览器由 sw.js 显示。
/// 其中 title 不可为空，navigate 须为完整的网址，点按后打开；不写 mutable，即不交由 service worker 改写。
pub fn payload(message: &PushMessage, address: &str) -> Vec<u8> {
    let session = message.session.as_deref().filter(|session| session.len() <= 200).map(|session| format!("?open={}", escape(session))).unwrap_or_default();
    let title = if message.title.is_empty() { "Sessions Helper".into() } else { cut(&message.title, 240) };
    let whole = match message.subtitle.as_deref() {
        Some(subtitle) if !subtitle.is_empty() => format!("{subtitle}\n{}", message.body),
        _ => message.body.clone(),
    };
    // 换行、引号等写入 JSON 后变长，因此先按原文截短，再按实际长度核对
    let mut body = cut(&whole, MAXIMUM_PAYLOAD);
    loop {
        let content = json!({ "notification": {
            "body": body, "lang": i18n::tag(message.language), "navigate": format!("{address}/{session}"), "renotify": true, "tag": cut(&message.tag, 240), "title": title,
        }, "web_push": 8030 });
        let data = content.to_string().into_bytes();
        if data.len() <= MAXIMUM_PAYLOAD || body.is_empty() {
            return data;
        }
        body = cut(&body, body.len().saturating_sub(data.len() - MAXIMUM_PAYLOAD));
    }
}

/// 截短到至多 limit 字节，不截断字符
fn cut(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.into();
    }
    if limit <= 3 {
        return String::new();
    }
    let end = (0..=limit - 3).rev().find(|end| text.is_char_boundary(*end)).unwrap_or(0);
    format!("{}…", &text[..end])
}

fn escape(text: &str) -> String {
    text.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect()
}

// ───────────── 加密 ─────────────

/// RFC 8291：以一次性的密钥与手机的公钥得出共享秘密，按 aes128gcm（RFC 8188）写成单独一条记录
pub fn encrypt(plain: &[u8], phone: &Subscription) -> Result<Vec<u8>, Unspecified> {
    let own = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new())?;
    let public = own.compute_public_key()?;
    agree_ephemeral(own, &UnparsedPublicKey::new(&ECDH_P256, &phone.p256dh), |shared| seal(plain, shared, phone, public.as_ref(), &vault::random()))?
}

/// own 为一次性密钥的公钥
fn seal(plain: &[u8], shared: &[u8], phone: &Subscription, own: &[u8], salt: &[u8; 16]) -> Result<Vec<u8>, Unspecified> {
    let input: [u8; 32] = derive(&phone.auth, shared, &[b"WebPush: info\0", &phone.p256dh, own])?;
    let key: [u8; 16] = derive(salt, &input, &[b"Content-Encoding: aes128gcm\0"])?;
    let nonce: [u8; 12] = derive(salt, &input, &[b"Content-Encoding: nonce\0"])?;
    // 0x02 标明这是最后一条记录
    let mut sealed = [plain, &[2]].concat();
    LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key)?).seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut sealed)?;
    Ok([salt.as_slice(), &(MAXIMUM_BODY as u32).to_be_bytes(), &[own.len() as u8], own, &sealed].concat())
}

fn derive<const N: usize>(salt: &[u8], input: &[u8], info: &[&[u8]]) -> Result<[u8; N], Unspecified> {
    struct Length(usize);
    impl hkdf::KeyType for Length {
        fn len(&self) -> usize {
            self.0
        }
    }
    let mut out = [0; N];
    hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(input).expand(info, Length(N))?.fill(&mut out)?;
    Ok(out)
}

// ───────────── 身份 ─────────────

/// 本机的签名密钥，与据此签发的令牌。令牌在有效期内复用：推送服务不允许频繁更换
pub struct Identity {
    pub secret: Secret,
    key: EcdsaKeyPair,
    /// 推送服务 → 令牌与期限（秒）
    tokens: HashMap<String, (String, i64)>,
}

impl Identity {
    /// 项目的公开地址，供推送服务在出现问题时联系
    const CONTACT: &'static str = "https://github.com/SnowGlow-aww/SessionHelper";

    /// 密钥无法识别时为 `None`
    pub fn open(secret: Secret) -> Option<Self> {
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &secret.0, &SystemRandom::new()).ok()?;
        Some(Identity { secret, key, tokens: HashMap::new() })
    }

    pub fn generate() -> Option<Self> {
        let secret = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new()).ok()?;
        Self::open(Secret(secret.as_ref().to_vec()))
    }

    pub fn public_key(&self) -> String {
        vault::encode(self.key.public_key().as_ref())
    }

    /// now 为自 1970 年起的秒数
    pub fn authorization(&mut self, to: &Uri, now: i64) -> Result<String, Unspecified> {
        let origin = format!("https://{}", to.host().unwrap_or_default().to_lowercase());
        // 余下不足一小时即换新的，为重试留出时间。余下过多则是时钟曾经偏快，推送服务不接受期限超过一天的
        let known = self.tokens.get(&origin).filter(|(_, expires)| (3600..=13 * 3600).contains(&(expires - now)));
        let token = match known {
            Some((token, _)) => token.clone(),
            None => {
                let expires = now + 12 * 3600;
                let part = |value: Value| vault::encode(value.to_string().as_bytes());
                let text = format!("{}.{}", part(json!({ "alg": "ES256", "typ": "JWT" })), part(json!({ "aud": origin, "exp": expires, "sub": Self::CONTACT })));
                let token = format!("{text}.{}", vault::encode(self.key.sign(&SystemRandom::new(), text.as_bytes())?.as_ref()));
                self.tokens.insert(origin, (token.clone(), expires));
                token
            }
        };
        Ok(format!("vapid t={token}, k={}", self.public_key()))
    }

    /// 主题用于取代尚未送达的同类通知。推送服务能看到它，因此以密钥求摘要，不泄露通知的类别
    fn topic(&self, tag: &str) -> String {
        vault::encode(&hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &self.secret.0), tag.as_bytes()).as_ref()[..24])
    }
}

// ───────────── 发送 ─────────────

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub status: u16,
    /// 名称一律小写
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

/// 向推送服务发送；无法连接时为原因。测试时替换
pub type Transport = Arc<dyn Fn(Request) -> Pin<Box<dyn Future<Output = Result<Reply, String>> + Send>> + Send + Sync>;

pub fn request(message: &PushMessage, to: &Subscription, origin: &str, identity: &mut Identity, now: i64) -> Result<Request, String> {
    let url = address(&to.endpoint).ok_or_else(|| t!("订阅的地址无效"))?;
    let failed = |_| t!("通知无法加密");
    let headers = vec![
        ("Authorization", identity.authorization(&url, now).map_err(failed)?),
        ("Content-Encoding", "aes128gcm".into()),
        ("Content-Type", "application/octet-stream".into()),
        ("TTL", "43200".into()),
        ("Urgency", "high".into()),
        ("Topic", identity.topic(&message.tag)),
        // 不写明用户的语言偏好
        ("Accept-Language", "*".into()),
    ];
    Ok(Request { url: url.to_string(), headers, body: encrypt(&payload(message, origin), to).map_err(failed)? })
}

/// 不跟随重定向：加密的内容只交给已核对过的地址
static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    #[allow(deprecated)] // 见 lib.rs
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    ureq::Agent::config_builder()
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(12)))
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent("SessionHelper")
        .accept("*/*")
        .tls_config(ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(provider).build())
        .build()
        .into()
});

pub fn transport() -> Transport {
    Arc::new(|request| {
        Box::pin(async move {
            // 说明所用的语言随调用处而定，不随线程改变
            let result = tokio::task::spawn_blocking(move || send(request)).await;
            result.map_err(|error| error.to_string())?.map_err(describe)
        })
    })
}

fn send(request: Request) -> Result<Reply, ureq::Error> {
    let mut post = AGENT.post(&request.url);
    for (name, value) in &request.headers {
        post = post.header(*name, value);
    }
    let response = post.send(&request.body[..])?;
    let (head, body) = response.into_parts();
    let headers = head.headers.iter().filter_map(|(name, value)| Some((name.as_str().to_string(), value.to_str().ok()?.to_string()))).collect();
    let mut content = vec![];
    // 正文只用于取得拒绝的原因，读不到也不影响结果
    let _ = body.into_reader().take(16 << 10).read_to_end(&mut content);
    Ok(Reply { status: head.status.as_u16(), headers, body: content })
}

/// 常见的原因写成说明，其余原样给出
fn describe(error: ureq::Error) -> String {
    use std::io::ErrorKind;
    match error {
        ureq::Error::Timeout(_) => t!("连接超时"),
        ureq::Error::HostNotFound => t!("无法解析服务器地址"),
        ureq::Error::ConnectionFailed => t!("无法连接到服务器"),
        ureq::Error::Io(error) => match error.kind() {
            ErrorKind::TimedOut => t!("连接超时"),
            ErrorKind::ConnectionRefused | ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable => t!("无法连接到服务器"),
            ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe | ErrorKind::UnexpectedEof => t!("网络连接已中断"),
            _ => error.to_string(),
        },
        ureq::Error::Rustls(_) | ureq::Error::Tls(_) => t!("无法建立安全连接"),
        other => other.to_string(),
    }
}

/// Retry-After 为秒数或时刻；返回须等待的秒数
pub fn delay(text: &str, now: i64) -> Option<f64> {
    if let Ok(seconds) = text.trim().parse::<f64>() {
        return seconds.is_finite().then(|| seconds.max(0.0));
    }
    let at = chrono::DateTime::parse_from_rfc2822(text.trim()).ok()?;
    Some((at.timestamp() - now).max(0) as f64)
}

/// 推送服务拒绝时的说明；Apple 在正文中写明原因
pub fn refusal(reply: &Reply) -> String {
    let body: Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    let reason = body["reason"].as_str().map(|reason| format!(" {}", reason.chars().take(60).collect::<String>())).unwrap_or_default();
    t!("推送服务未接受通知（{0}）", format!("{}{reason}", reply.status))
}

#[cfg(test)]
pub mod tests;
