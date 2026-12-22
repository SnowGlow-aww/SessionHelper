//! 移植自原版 `tests/phone.swift`：证书、通行密钥，以及由登记到移除的完整流程。

use super::certificate::Certificate;
use super::passkeys::{self, Credential, Expected, Problem, Reader, Value};
use super::server::{tests::ports, Request, Response};
use super::{vault, Phone};
use crate::context::App;
use crate::contract::*;
use crate::demo::now;
use crate::sys::demo::Machine;
use ring::digest::{digest, SHA256};
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
use rustls::client::danger::ServerCertVerifier;
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, HashMap};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

const DAY: Millis = 86_400_000;

// ───────────── 证书 ─────────────

/// DER 中的一个节点
#[derive(Clone, Debug, PartialEq)]
struct Node {
    tag: u8,
    content: Vec<u8>,
    inner: Vec<Node>,
}

fn der(mut data: &[u8]) -> Option<Vec<Node>> {
    let mut nodes = vec![];
    while !data.is_empty() {
        let (tag, first) = (*data.first()?, usize::from(*data.get(1)?));
        let (length, start) = if first < 128 { (first, 2) } else { (data.get(2..2 + (first & 0x7f))?.iter().fold(0, |all, byte| all << 8 | usize::from(*byte)), 2 + (first & 0x7f)) };
        let content = data.get(start..start + length)?;
        // 扩展的内容装在八位串中
        let inner = if tag & 0x20 != 0 || tag == 4 { der(content).unwrap_or_default() } else { vec![] };
        nodes.push(Node { tag, content: content.to_vec(), inner });
        data = &data[start + length..];
    }
    Some(nodes)
}

/// 证书的各字段：扩展按标识排列，值为是否关键与内容
struct Fields {
    version: Node,
    serial: Node,
    algorithm: Node,
    issuer: Node,
    validity: Node,
    subject: Node,
    key: Node,
    extensions: BTreeMap<Vec<u8>, (bool, Vec<u8>)>,
    signature: Node,
}

fn fields(certificate: &[u8]) -> Fields {
    let whole = der(certificate).unwrap().remove(0);
    let [body, outer, signature] = <[Node; 3]>::try_from(whole.inner).unwrap();
    let [version, serial, algorithm, issuer, validity, subject, key, extensions] = <[Node; 8]>::try_from(body.inner).unwrap();
    assert_eq!(outer, algorithm, "两处的算法相同");
    let extensions = extensions.inner[0].inner.iter().map(|item| {
        let critical = item.inner.len() == 3 && item.inner[1].content == [0xff];
        (item.inner[0].content.clone(), (critical, item.inner.last().unwrap().content.clone()))
    });
    Fields { version, serial, algorithm, issuer, validity, subject, key, extensions: extensions.collect(), signature }
}

const SUBJECT_KEY: &[u8] = &[0x55, 0x1d, 0x0e];
const AUTHORITY_KEY: &[u8] = &[0x55, 0x1d, 0x23];

/// 与原版签发的逐字段对照（fixtures/certificate.json，由 scripts/fixtures.swift 写出）：只有序列号、公钥及其摘要与签名因密钥而不同
#[test]
fn certificates_are_the_same_as_the_original() {
    let given: Json = serde_json::from_str(include_str!("../../../fixtures/certificate.json")).unwrap();
    let host = given["host"].as_str().unwrap();
    let ours = Certificate::issue(host, given["now"].as_i64().unwrap()).unwrap();
    let read = |value: &Json| vault::decode(value.as_str().unwrap()).unwrap();
    assert_eq!(ours.name, given["name"].as_str().unwrap());
    let leaves = given["leaves"].as_array().unwrap();
    assert_eq!(ours.leaves.len(), leaves.len());
    let pairs = std::iter::once((ours.root.clone(), read(&given["root"]))).chain(ours.leaves.iter().zip(leaves).map(|(leaf, given)| {
        assert_eq!((leaf.from, leaf.until), (given["from"].as_i64().unwrap(), given["until"].as_i64().unwrap()));
        (leaf.certificate.clone(), read(&given["certificate"]))
    }));
    let sha1 = |data: &[u8]| digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, data).as_ref().to_vec();
    let point = |fields: &Fields| fields.key.inner[1].content[1..].to_vec();
    let mut authority = [vec![], vec![]];
    for (index, (a, b)) in pairs.enumerate() {
        let (a, b) = (fields(&a), fields(&b));
        assert_eq!((&a.version, &a.algorithm, &a.issuer, &a.validity, &a.subject), (&b.version, &b.algorithm, &b.issuer, &b.validity, &b.subject));
        // 公钥的算法与写法相同，都是 P-256 的未压缩坐标
        assert_eq!((&a.key.inner[0], a.key.inner[1].content[..2].to_vec()), (&b.key.inner[0], b.key.inner[1].content[..2].to_vec()));
        assert_eq!((a.serial.content.len(), b.serial.content.len(), a.serial.content[0] & 0x81), (16, 16, 1));
        assert_eq!((a.signature.tag, a.signature.content[0]), (b.signature.tag, b.signature.content[0]));
        assert_eq!(a.extensions.keys().collect::<Vec<_>>(), b.extensions.keys().collect::<Vec<_>>());
        for (oid, (critical, content)) in &a.extensions {
            let other = &b.extensions[oid];
            assert_eq!(*critical, other.0, "{oid:?}");
            if ![SUBJECT_KEY, AUTHORITY_KEY].contains(&oid.as_slice()) {
                assert_eq!(*content, other.1, "{oid:?}");
            }
        }
        // 两个标识都是公钥的 SHA-1
        for (fields, authority) in [&a, &b].into_iter().zip(&mut authority) {
            let own = sha1(&point(fields));
            assert_eq!(fields.extensions[SUBJECT_KEY].1, [&[4, 20], own.as_slice()].concat());
            if index == 0 {
                *authority = own;
            } else {
                assert_eq!(fields.extensions[AUTHORITY_KEY].1, [&[0x30, 22, 0x80, 20], authority.as_slice()].concat());
            }
        }
    }
}

fn trusted(certificate: &Certificate, name: &str, at: Millis) -> bool {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(certificate.root.clone())).unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider).build().unwrap();
    let leaf = certificate.leaf(at).or(certificate.leaves.last()).unwrap();
    let time = UnixTime::since_unix_epoch(Duration::from_millis(at as u64));
    verifier.verify_server_cert(&CertificateDer::from(leaf.certificate.clone()), &[], &ServerName::try_from(name.to_string()).unwrap(), &[], time).is_ok()
}

#[test]
fn certificates_are_valid_for_ten_years_and_one_name() {
    let (host, now) = ("sessions-0a1b.local", now());
    let certificate = Certificate::issue(host, now).unwrap();
    assert!((0..=40).all(|step| trusted(&certificate, host, now + step * 95 * DAY)), "各张前后衔接");
    assert!(!trusted(&certificate, "example.com", now) && certificate.leaf(now + 3900 * DAY).is_none());
    assert!(certificate.leaves.iter().all(|leaf| leaf.until - leaf.from <= 825 * DAY));
    // 换用下一张之前，留有重叠的时间
    let first = certificate.leaf(now).unwrap().from;
    assert_eq!(certificate.leaf(now + 750 * DAY).unwrap().from, first);
    assert_ne!(certificate.leaf(now + 765 * DAY).unwrap().from, first);
    assert!(certificate.tls(certificate.leaf(now).unwrap()).is_ok());
    assert_ne!(Certificate::issue(host, now).unwrap().root, certificate.root, "每次生成的各不相同");
    let shown = certificate.info();
    assert!(shown.name == "Sessions Helper sessions-0a1b.local" && shown.fingerprint.split(' ').count() == 32);
}

// ───────────── 通行密钥 ─────────────

/// 软件模拟的认证器：按 WebAuthn 的格式给出登记与登录的数据，可逐项造假
pub struct Authenticator {
    key: EcdsaKeyPair,
    pub id: Vec<u8>,
    counter: u32,
}

impl Authenticator {
    pub fn new() -> Self {
        let document = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new()).unwrap();
        Authenticator { key: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, document.as_ref(), &SystemRandom::new()).unwrap(), id: vault::random::<20>().to_vec(), counter: 0 }
    }

    pub fn client(kind: &str, challenge: &str, origin: &str, cross: bool) -> Vec<u8> {
        json!({ "type": kind, "challenge": challenge, "origin": origin, "crossOrigin": cross }).to_string().into_bytes()
    }

    fn point(&self) -> &[u8] {
        &self.key.public_key().as_ref()[1..]
    }

    pub fn data(&self, host: &str, flags: u8, attested: bool, algorithm: u8) -> Vec<u8> {
        let mut out = digest(&SHA256, host.as_bytes()).as_ref().to_vec();
        out.push(flags | if attested { 0x40 } else { 0 });
        out.extend(self.counter.to_be_bytes());
        if attested {
            out.extend([0; 16]);
            out.extend([0, self.id.len() as u8]);
            out.extend(&self.id);
            // {1: 2, 3: -7, -1: 1, -2: x, -3: y}
            out.extend([0xa5, 0x01, 0x02, 0x03, algorithm, 0x20, 0x01, 0x21, 0x58, 0x20]);
            out.extend(&self.point()[..32]);
            out.extend([0x22, 0x58, 0x20]);
            out.extend(&self.point()[32..]);
        }
        out
    }

    /// {"fmt": "none", "attStmt": {}, "authData": …}
    pub fn attestation(data: &[u8]) -> Vec<u8> {
        [&[0xa3, 0x63], &b"fmt"[..], &[0x64], b"none", &[0x67], b"attStmt", &[0xa0, 0x68], b"authData", &[0x58, data.len() as u8], data].concat()
    }

    pub fn sign(&self, data: &[u8], client: &[u8]) -> Vec<u8> {
        self.key.sign(&SystemRandom::new(), &[data, digest(&SHA256, client).as_ref()].concat()).unwrap().as_ref().to_vec()
    }
}

#[test]
fn cbor() {
    let read = |bytes: &[u8]| Reader::new(bytes).read(0);
    assert_eq!(read(&[0x18, 0x64]), Some(Value::Integer(100)));
    assert_eq!(read(&[0x39, 0x01, 0x00]), Some(Value::Integer(-257)));
    assert_eq!(read(&[0x82, 0x01, 0x41, 0xff]), Some(Value::Array(vec![Value::Integer(1), Value::Bytes(vec![0xff])])));
    assert_eq!(read(&[0xa1, 0x61, 0x61, 0xf5]), Some(Value::Map(BTreeMap::from([(Value::Text("a".into()), Value::Simple(21))]))));
    // 残缺、过长、键重复或嵌套过深时一律拒绝
    let deep = [vec![0x81; 40], vec![0]].concat();
    for bytes in [&[][..], &[0x18], &[0x5b, 255, 255, 255, 255, 255, 255, 255, 255], &[0x9a, 0xff, 0xff, 0xff, 0xff], &[0xa2, 1, 1, 1, 1], &[0x5f, 0x41, 0], &deep, &[0x62, 0xff, 0xfe], &[0xc0, 0]] {
        assert_eq!(read(bytes), None, "{bytes:02x?}");
    }
}

#[test]
fn passkeys_are_checked() {
    const HOST: &str = "test-pc.local";
    const ORIGIN: &str = "https://test-pc.local:8443";
    let mut device = Authenticator::new();
    let challenge = vault::random::<32>();
    let expected = Expected { challenge: &challenge, origin: ORIGIN, host: HOST };
    let (own, other) = (vault::encode(&challenge), vault::encode(&vault::random::<32>()));
    let register = |device: &Authenticator, client: Vec<u8>, data: Vec<u8>| {
        let _ = device;
        passkeys::register(&client, &Authenticator::attestation(&data), expected)
    };
    let good = || Authenticator::client("webauthn.create", &own, ORIGIN, false);
    let made: Credential = register(&device, good(), device.data(HOST, 0x05, true, 0x26)).unwrap();
    assert!(made.id == device.id && made.key == device.point() && !made.synced);
    assert!(register(&device, good(), device.data(HOST, 0x15, true, 0x26)).unwrap().synced);
    let client = |kind, challenge: &str, origin, cross| Authenticator::client(kind, challenge, origin, cross);
    let whole = device.data(HOST, 0x05, true, 0x26);
    let mut off = whole.clone();
    *off.last_mut().unwrap() ^= 1;
    for (client, data, problem) in [
        (client("webauthn.get", &own, ORIGIN, false), whole.clone(), Problem::Malformed),
        (client("webauthn.create", &other, ORIGIN, false), whole.clone(), Problem::Challenge),
        (client("webauthn.create", &own, "https://evil.example", false), whole.clone(), Problem::Origin),
        (client("webauthn.create", &own, ORIGIN, true), whole.clone(), Problem::Origin),
        (good(), device.data("other.local", 0x05, true, 0x26), Problem::RelyingParty),
        (good(), device.data(HOST, 0x01, true, 0x26), Problem::NotVerified),
        (good(), device.data(HOST, 0x04, true, 0x26), Problem::NotVerified),
        (good(), device.data(HOST, 0x05, true, 0x27), Problem::Algorithm),
        (good(), off, Problem::Algorithm),
        (good(), whole[..60].to_vec(), Problem::Malformed),
        (good(), device.data(HOST, 0x05, false, 0), Problem::Malformed),
    ] {
        assert_eq!(register(&device, client, data), Err(problem));
    }
    let login = |device: &Authenticator, signer: &Authenticator, credential: &Credential, client: Vec<u8>, data: Vec<u8>, tamper: bool| {
        let mut signature = signer.sign(&data, &client);
        if tamper {
            *signature.last_mut().unwrap() ^= 1;
        }
        let _ = device;
        passkeys::verify(credential, &client, &data, &signature, expected)
    };
    let good = || client("webauthn.get", &own, ORIGIN, false);
    let data = |device: &Authenticator| device.data(HOST, 0x05, false, 0);
    assert_eq!(login(&device, &device, &made, good(), data(&device), false), Ok(0));
    assert_eq!(login(&device, &device, &made, client("webauthn.get", &other, ORIGIN, false), data(&device), false), Err(Problem::Challenge));
    assert_eq!(login(&device, &device, &made, client("webauthn.get", &own, "https://test-pc.local", false), data(&device), false), Err(Problem::Origin));
    assert_eq!(login(&device, &device, &made, good(), device.data("x.local", 0x05, false, 0), false), Err(Problem::RelyingParty));
    assert_eq!(login(&device, &device, &made, good(), device.data(HOST, 0x01, false, 0), false), Err(Problem::NotVerified));
    assert_eq!(login(&device, &device, &made, good(), data(&device), true), Err(Problem::Signature));
    assert_eq!(login(&device, &Authenticator::new(), &made, good(), data(&device), false), Err(Problem::Signature));
    // 计数没有增加时视为密钥已被复制
    let used = Credential { counter: 5, ..made };
    for (counter, result) in [(5, Err(Problem::Counter)), (6, Ok(6)), (0, Err(Problem::Counter))] {
        device.counter = counter;
        assert_eq!(login(&device, &device, &used, good(), data(&device), false), result);
    }
}

// ───────────── 完整流程 ─────────────

/// 演示的应用加一个只在本机内监听的手机服务
pub struct Rig {
    pub app: App,
    pub machine: Arc<Machine>,
    pub phone: Arc<Phone>,
    pub port: u16,
    pub folder: PathBuf,
    pub peer: String,
}

pub struct Answer {
    pub status: u16,
    pub body: Json,
    pub cookie: Option<String>,
    pub response: Response,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

pub fn pages() -> PathBuf {
    crate::files::phone_pages(None)
}

impl Rig {
    /// before 在读取记录之前写入
    pub async fn with(record: Option<Json>) -> Self {
        let folder = std::env::temp_dir().join(format!("sessions-helper-phone-{}", uuid::Uuid::new_v4()));
        if let Some(record) = record {
            crate::files::replace(&folder.join("phone.json"), record.to_string().as_bytes()).unwrap();
        }
        let (machine, port) = (Machine::demo(), ports());
        let app = App::demo(machine.clone().system());
        app.settings.update(|settings, _| {
            settings.appearance.language = LanguageChoice::System;
            (settings.phone.enabled, settings.phone.port) = (true, port.into());
        }).unwrap();
        let phone = Self::open(&app, &folder).await;
        Rig { app, machine, phone, port, folder, peer: "192.168.1.2".into() }
    }

    pub async fn new() -> Self {
        Self::with(None).await
    }

    async fn open(app: &App, folder: &std::path::Path) -> Arc<Phone> {
        let phone = Phone::at(&folder.join("phone.json"), &pages(), Ipv4Addr::LOCALHOST);
        phone.attach(app);
        phone.apply().await;
        phone
    }

    pub async fn reopen(&self) -> Arc<Phone> {
        Self::open(&self.app, &self.folder).await
    }

    pub fn state(&self) -> Arc<PhoneState> {
        self.phone.state().borrow().clone()
    }

    pub fn set(&self, change: impl FnOnce(&mut AppSettings)) {
        self.app.settings.update(|settings, _| change(settings)).unwrap();
    }

    pub fn address(&self) -> String {
        self.state().address.clone()
    }

    /// 直接交付请求，不经网络
    pub async fn ask(&self, phone: &Arc<Phone>, method: &str, path: &str, body: Option<Json>, cookie: Option<&str>, headers: &[(&str, &str)]) -> Answer {
        let address = self.address();
        let mut all: HashMap<String, String> = [("host", &address[8..]), ("origin", &address), ("content-type", "application/json"), ("user-agent", "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0)"), ("accept-language", "zh-CN")]
            .into_iter().chain(headers.iter().copied()).map(|(name, value)| (name.to_string(), value.to_string())).collect();
        if let Some(cookie) = cookie {
            all.insert("cookie".into(), format!("other=1; __Host-session={cookie}"));
        }
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let query = query.split('&').filter_map(|part| part.split_once('=')).map(|(name, value)| (name.into(), value.into())).collect();
        let request = Request { method: method.into(), path: path.into(), query, headers: all, body: body.map(|body| body.to_string().into_bytes()).unwrap_or_default(), peer: self.peer.clone() };
        let response = phone.answer(request).await;
        let cookie = response.header("set-cookie").and_then(|text| text.strip_prefix("__Host-session=")?.split(';').next()).map(String::from);
        Answer { status: response.status, body: serde_json::from_slice(&response.body).unwrap_or_default(), cookie, response }
    }

    pub async fn get(&self, path: &str, cookie: Option<&str>) -> Answer {
        self.ask(&self.phone, "GET", path, None, cookie, &[]).await
    }

    pub async fn post(&self, path: &str, body: Json, cookie: Option<&str>) -> Answer {
        self.ask(&self.phone, "POST", path, Some(body), cookie, &[]).await
    }

    /// 登记：取得口令、造出通行密钥
    pub async fn finish(&self, token: &str, key: &Authenticator) -> Answer {
        let options = self.post("/api/pair/start", json!({ "token": token }), None).await;
        let Some(challenge) = options.body["challenge"].as_str() else { return options };
        let (client, data) = (Authenticator::client("webauthn.create", challenge, &self.address(), false), key.data(&self.state().host, 0x05, true, 0x26));
        let body = json!({ "token": token, "clientData": vault::encode(&client), "attestation": vault::encode(&Authenticator::attestation(&data)) });
        // 手机浏览器为英文
        self.ask(&self.phone, "POST", "/api/pair/finish", Some(body), None, &[("accept-language", "en-US,en;q=0.9"), ("user-agent", "Mozilla/5.0 (Linux; Android 17)")]).await
    }

    pub async fn login(&self, key: &Authenticator, reuse: Option<&str>, cookie: Option<&str>) -> (Answer, String) {
        let challenge = match reuse {
            Some(challenge) => challenge.into(),
            None => self.post("/api/login/start", json!({}), cookie).await.body["challenge"].as_str().unwrap_or_default().to_string(),
        };
        let (client, data) = (Authenticator::client("webauthn.get", &challenge, &self.address(), false), key.data(&self.state().host, 0x05, false, 0));
        let body = json!({ "id": vault::encode(&key.id), "clientData": vault::encode(&client), "authenticatorData": vault::encode(&data), "signature": vault::encode(&key.sign(&data, &client)) });
        (self.post("/api/login/finish", body, cookie).await, challenge)
    }

    /// 开始添加，返回二维码中的口令
    pub fn token(&self) -> String {
        self.phone.pair(10, false).unwrap();
        self.state().pairing.as_ref().unwrap().code.text.split_once('#').unwrap().1.to_string()
    }
}

#[tokio::test]
async fn nothing_is_given_before_signing_in() {
    let rig = Rig::new().await;
    let state = rig.state();
    assert_eq!(state.status, ServiceStatus::Running, "{:?}", state.problem);
    assert!(state.host.starts_with("sessions-") && state.address == format!("https://{}:{}", state.host, rig.port));
    for path in ["/api/sessions", "/api/performance", "/api/usage?range=week", "/api/settings", "/api/push", "/icons/claude"] {
        assert_eq!((rig.get(path, None).await.status, rig.get(path, Some("abc")).await.status), (401, 401), "{path}");
    }
    let with = |method, path, body, headers: &'static [(&str, &str)]| rig.ask(&rig.phone, method, path, body, None, headers);
    assert_eq!(with("GET", "/", None, &[("host", "evil.example")]).await.status, 403);
    assert_eq!(with("POST", "/api/login/start", Some(json!({})), &[("origin", "https://evil.example")]).await.status, 403);
    assert_eq!(with("POST", "/api/login/start", Some(json!({})), &[("content-type", "text/plain")]).await.status, 403);
    assert_eq!(rig.post("/", json!({}), None).await.status, 405);
    for (path, status) in [("/../../etc/passwd", 404), ("/phone.json", 404), ("/certificate.html", 404), ("/en.json", 404), ("/icons/../app.js", 401), ("/api/nothing", 401)] {
        assert_eq!(rig.get(path, None).await.status, status, "只提供清单中的文件：{path}");
    }
    let me = rig.get("/api/me", None).await;
    assert_eq!(me.body, json!({ "signedIn": false, "hasDevices": false }));
    assert!(["X-Now", "X-Page", "X-Theme"].iter().all(|name| me.response.header(name).is_some()));
    let text = |answer: Answer| String::from_utf8(answer.response.body).unwrap();
    let english = [("accept-language", "en-US")];
    assert!(text(rig.get("/strings.js", None).await).starts_with("window.DEVICE = \"Demo PC\";\nwindow.STRINGS = {};"));
    assert!(text(rig.ask(&rig.phone, "GET", "/strings.js", None, None, &english).await).starts_with("window.DEVICE = \"Demo PC\";\nwindow.STRINGS = {\n"));
    // 主题改变后，手机据此重新载入；页面的版本不变
    let marks = |answer: &Answer| (answer.response.header("X-Page").unwrap().to_string(), answer.response.header("X-Theme").unwrap().to_string());
    let page = text(rig.get("/", None).await);
    assert!(page.contains(&marks(&me).0) && page.contains(&marks(&me).1));
    rig.set(|settings| settings.appearance.theme = "mint".into());
    let after = marks(&rig.get("/api/me", None).await);
    assert!(after.0 == marks(&me).0 && after.1 != marks(&me).1);
}

#[tokio::test]
async fn from_adding_to_removing() {
    let mut rig = Rig::new().await;
    assert_eq!(rig.post("/api/pair/start", json!({ "token": "abc" }), None).await.status, 403, "没有在添加时");
    let (token, mobile) = (rig.token(), Authenticator::new());
    assert_eq!(rig.finish("不对", &mobile).await.status, 403);
    let added = rig.finish(&token, &mobile).await;
    assert_eq!((added.status, rig.finish(&token, &Authenticator::new()).await.status), (200, 403), "口令只能使用一次");
    let state = rig.state();
    assert!(state.devices.len() == 1 && state.devices[0].name == "Android 手机" && state.pairing.is_none() && state.just_added.as_ref() == Some(&state.devices[0]), "名称用应用的语言");
    let cookie = added.cookie.as_deref();
    assert!(added.response.header("set-cookie").unwrap().ends_with("; Path=/; Max-Age=34560000; Secure; HttpOnly; SameSite=Strict"));

    // 登录后可查看会话、用量与性能，图标也在登录后才提供
    let (sessions, usage, load) = (rig.get("/api/sessions", cookie).await, rig.get("/api/usage?range=week&metric=cost", cookie).await, rig.get("/api/performance", cookie).await);
    let count = |value: &Json| value.as_array().map(Vec::len);
    assert_eq!((sessions.body["agents"].as_i64(), count(&sessions.body["sessions"]), count(&usage.body["bars"]), count(&usage.body["models"]), count(&load.body["rows"])), (Some(8), Some(5), Some(7), Some(5), Some(4)));
    assert_eq!((rig.get("/api/usage?range=custom", cookie).await.status, rig.get("/api/nothing", cookie).await.status, rig.get("/icons/claude", cookie).await.status, rig.get("/icons/none", cookie).await.status), (400, 404, 200, 404));

    // 应答随手机的语言，对应用自身的改动不受影响
    let english = [("accept-language", "en-US,en;q=0.9")];
    let form = rig.ask(&rig.phone, "GET", "/api/settings", None, cookie, &english).await;
    let changed = rig.ask(&rig.phone, "POST", "/api/settings", Some(json!({ "path": "alerts.waitingDelay", "value": 9 })), cookie, &english).await;
    assert_eq!((form.body["sections"][0]["title"].as_str(), changed.status, rig.app.settings.get().app.alerts.waiting_delay), (Some("Appearance"), 200, 9));
    for (body, status, text) in [(json!({ "path": "alerts.waitingDelay", "value": true }), 400, "填写的内容无效"), (json!({ "path": "phone.port", "value": 9000 }), 400, "没有此项设置，请刷新页面后再试"), (json!({ "path": "alerts.question" }), 400, "填写的内容无效")] {
        let answer = rig.post("/api/settings", body, cookie).await;
        assert_eq!((answer.status, answer.body["error"].as_str()), (status, Some(text)));
    }
    rig.set(|settings| settings.phone.can_change = false);
    let locked = rig.post("/api/settings", json!({ "path": "alerts.waitingDelay", "value": 5 }), cookie).await;
    assert_eq!((locked.status, locked.body["error"].as_str()), (403, Some("Demo PC 上已关闭“允许手机修改设置”")));

    // 同一次登录请求不能重放，未登记的通行密钥不能登录
    let (entered, challenge) = rig.login(&mobile, None, None).await;
    assert!(entered.status == 200 && entered.cookie != added.cookie);
    assert_eq!((rig.login(&mobile, Some(&challenge), None).await.0.status, rig.login(&Authenticator::new(), None, None).await.0.status), (401, 401));
    let forged = vault::encode(&vault::random::<57>());
    assert_eq!(rig.login(&mobile, Some(&forged), None).await.0.status, 401, "自造的随机数无效");
    // 登记用的随机数不能用来登录
    let other = rig.token();
    let mixed = rig.post("/api/pair/start", json!({ "token": other }), None).await.body["challenge"].as_str().unwrap().to_string();
    assert_eq!(rig.login(&mobile, Some(&mixed), None).await.0.status, 401);
    let twice = rig.finish(&other, &mobile).await;
    assert_eq!((twice.status, twice.body["error"].as_str()), (400, Some("This passkey is already registered.")), "同一通行密钥不能登记两次");
    rig.phone.end_pairing();

    // 登录凭据只存摘要，记录文件仅本人可读
    let path = rig.folder.join("phone.json");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains(entered.cookie.as_deref().unwrap()));
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
    // 未登录者请求退出时不写磁盘
    let stamp = || std::fs::metadata(&path).unwrap().modified().unwrap();
    let before = stamp();
    tokio::time::sleep(Duration::from_millis(20)).await;
    for _ in 0..3 { assert_eq!(rig.post("/api/logout", json!({}), Some("编造")).await.status, 200); }
    assert_eq!(stamp(), before);
    rig.post("/api/logout", json!({}), cookie).await;
    assert_eq!((rig.get("/api/sessions", cookie).await.status, rig.get("/api/sessions", entered.cookie.as_deref()).await.status), (401, 200), "退出只影响当前的登录");

    // 同一地址尝试过于频繁时限制，不影响其他手机
    rig.peer = "192.168.1.9".into();
    let mut codes = vec![];
    for _ in 0..22 { codes.push(rig.post("/api/login/start", json!({}), None).await.status); }
    assert!(codes[..20].iter().all(|code| *code == 200) && codes[20..] == [429, 429]);
    // 他人大量索取随机数，不影响正在登录的手机
    rig.peer = "192.168.1.3".into();
    let mine = rig.post("/api/login/start", json!({}), None).await.body["challenge"].as_str().unwrap().to_string();
    for address in 20..30 {
        rig.peer = format!("192.168.1.{address}");
        for _ in 0..15 { rig.post("/api/login/start", json!({}), None).await; }
    }
    rig.peer = "192.168.1.3".into();
    assert_eq!(rig.login(&mobile, Some(&mine), None).await.0.status, 200);
    // 他人输错口令，不影响正在进行的添加
    rig.phone.pair(10, false).unwrap();
    rig.peer = "192.168.1.10".into();
    for _ in 0..5 { rig.post("/api/pair/start", json!({ "token": "猜测" }), None).await; }
    assert!(rig.state().pairing.is_some());

    // 名称可以更改；关闭后停止监听；重新启动后仍保持登录；移除后立即失效
    let id = rig.state().devices[0].id.clone();
    rig.phone.rename(&id, &format!("  我的手机{} ", "长".repeat(80))).unwrap();
    assert_eq!(rig.state().devices[0].name.chars().count(), 60);
    rig.phone.rename(&id, "  ").unwrap();
    assert_eq!(rig.phone.rename("none", "x").unwrap_err().code, ErrorCode::NotFound);
    let before = rig.state();
    rig.set(|settings| settings.phone.enabled = false);
    rig.phone.apply().await;
    assert!(rig.state().status == ServiceStatus::Off && rig.state().pairing.is_none());
    rig.set(|settings| settings.phone.enabled = true);
    let again = rig.reopen().await;
    let reopened = again.state().borrow().clone();
    assert_eq!((&reopened.status, &reopened.certificate, &reopened.host, &reopened.devices), (&ServiceStatus::Running, &before.certificate, &before.host, &before.devices));
    let ask = || async { rig.ask(&again, "GET", "/api/sessions", None, entered.cookie.as_deref(), &[]).await.status };
    assert_eq!(ask().await, 200);
    // 缩短有效期后，早先的登录提前失效
    {
        let mut inner = again.live.as_ref().unwrap().lock();
        inner.record.logins.iter_mut().for_each(|login| login.since -= 5 * DAY);
    }
    rig.set(|settings| settings.phone.login_days = 4);
    assert_eq!(ask().await, 401);
    rig.set(|settings| settings.phone.login_days = 30);
    assert_eq!(ask().await, 200);
    again.remove(&id).unwrap();
    assert_eq!((ask().await, again.state().borrow().devices.len()), (401, 0));
}

/// 经网络访问，核对加密、名称与持续连接；客户端只信任这张根证书
#[tokio::test]
async fn pages_are_served_over_tls() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rig = Rig::new().await;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(rig.phone.certificate().unwrap())).unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots).with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let connect = |name: String| {
        let connector = connector.clone();
        async move { connector.connect(ServerName::try_from(name).unwrap(), tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, rig.port)).await.unwrap()).await }
    };
    assert!(connect("example.com".into()).await.is_err(), "名称不符");
    let mut stream = connect(rig.state().host.clone()).await.unwrap();
    assert_eq!(stream.get_ref().1.alpn_protocol(), Some(&b"http/1.1"[..]));
    let host = &rig.address()[8..];
    let mut answers = String::new();
    for path in ["/", "/app.js", "/theme.css", "/api/sessions"] {
        let close = if path == "/api/sessions" { "Connection: close\r\n" } else { "" };
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{close}\r\n").as_bytes()).await.unwrap();
    }
    let _ = stream.read_to_string(&mut answers).await;
    assert!(answers.contains("content-security-policy: default-src 'none'") && answers.contains("--accent:#") && answers.contains("HTTP/1.1 401 ") && answers.matches("HTTP/1.1 200 OK").count() == 3);
}

#[tokio::test]
async fn certificates_are_offered_while_adding() {
    let rig = Rig::new().await;
    let settled = || async {
        for _ in 0..100 {
            if rig.state().offering.status != ServiceStatus::Starting { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        rig.state().offering.clone()
    };
    // 端口被占用时说明原因，空出后可重试
    let holder = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, rig.port + 1)).unwrap();
    rig.phone.offer(true).unwrap();
    let refused = settled().await;
    assert_eq!((refused.status, refused.problem), (ServiceStatus::Failed, Some(format!("端口 {}：端口已被其他程序占用", rig.port + 1))));
    drop(holder);
    rig.phone.pair(10, true).unwrap();
    let offered = settled().await;
    let state = rig.state();
    assert_eq!((offered.status, offered.code.map(|code| code.text)), (ServiceStatus::Running, Some(format!("http://{}:{}", state.host, rig.port + 1))));
    let fetch = |path: &'static str, language: &'static str| {
        let port = rig.port + 1;
        async move {
            tokio::task::spawn_blocking(move || {
                let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).proxy(None).build().into();
                let mut reply = agent.get(format!("http://127.0.0.1:{port}{path}")).header("Accept-Language", language).call().unwrap();
                (reply.status().as_u16(), reply.headers().clone(), reply.body_mut().read_to_vec().unwrap())
            }).await.unwrap()
        }
    };
    let (status, headers, body) = fetch("/certificate.cer", "zh-CN").await;
    assert_eq!((status, headers["content-type"].to_str().unwrap(), Some(body)), (200, "application/x-x509-ca-cert", rig.phone.certificate()));
    let page = String::from_utf8(fetch("/", "zh-CN").await.2).unwrap();
    assert!(page.contains(&state.certificate.as_ref().unwrap().name) && page.contains("Demo PC") && String::from_utf8(fetch("/", "en-US").await.2).unwrap().contains("lang=\"en\""));
    assert_eq!((fetch("/theme.css", "zh").await.0, fetch("/app.css", "zh").await.0, fetch("/app.js", "zh").await.0, fetch("/api/me", "zh").await.0), (200, 200, 404, 404));
    // 结束添加，一并停止提供
    rig.phone.end_pairing();
    assert!(rig.state().pairing.is_none() && rig.state().offering.status == ServiceStatus::Off);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, rig.port + 1)).await.is_err());
    // 由命令行发起的，到期后自行结束
    rig.phone.pair(10, true).unwrap();
    rig.phone.live.as_ref().unwrap().lock().pairing.as_mut().unwrap().expires = now() - 1;
    rig.phone.apply().await;
    assert!(rig.state().pairing.is_none() && rig.state().offering.status == ServiceStatus::Off && rig.state().status == ServiceStatus::Running);
}

#[tokio::test]
async fn the_port_can_be_taken_or_changed() {
    let rig = Rig::new().await;
    let next = ports();
    let holder = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, next)).unwrap();
    rig.set(|settings| settings.phone.port = next.into());
    rig.phone.apply().await;
    let state = rig.state();
    assert_eq!((state.status, state.problem.as_deref()), (ServiceStatus::Failed, Some("端口已被其他程序占用")));
    assert_eq!(rig.phone.pair(10, false).unwrap_err().code, ErrorCode::Disabled);
    drop(holder);
    // 每分钟再试一次
    rig.phone.apply().await;
    assert_eq!((rig.state().status, rig.state().address.clone()), (ServiceStatus::Running, format!("https://{}:{next}", rig.state().host)));
    // 换用下一张证书时以同一端口重新开始
    let live = rig.phone.live.as_ref().unwrap();
    let host = state.host.clone();
    let early = Certificate::issue(&host, now() - 762 * DAY).unwrap();
    live.lock().record.certificates.insert(host, early);
    rig.phone.apply().await;
    assert_eq!(rig.state().status, ServiceStatus::Running);
    rig.phone.stop();
    rig.phone.apply().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, next)).await.is_err(), "停止之后不再开始");
}

/// 建立应用之后只调用一次 run，此后随设置启动与停止
#[tokio::test]
async fn the_service_follows_the_settings() {
    let folder = std::env::temp_dir().join(format!("sessions-helper-phone-{}", uuid::Uuid::new_v4()));
    let (app, port) = (App::demo(Machine::demo().system()), ports());
    app.settings.update(|settings, _| (settings.phone.enabled, settings.phone.port) = (false, port.into())).unwrap();
    let phone = Phone::at(&folder.join("phone.json"), &pages(), Ipv4Addr::LOCALHOST);
    let mut state = phone.state();
    let mut reaches = async |status| {
        timeout(Duration::from_secs(5), state.wait_for(|state| state.status == status)).await.expect("没有随设置改变").unwrap().clone()
    };
    phone.run(app.downgrade());
    assert!(!folder.exists(), "没有开启时不生成名称与证书");
    app.settings.update(|settings, _| settings.phone.enabled = true).unwrap();
    let running = reaches(ServiceStatus::Running).await;
    assert!(tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.is_ok() && folder.join("phone.json").exists());
    app.settings.update(|settings, _| settings.phone.enabled = false).unwrap();
    reaches(ServiceStatus::Off).await;
    app.settings.update(|settings, _| settings.phone.enabled = true).unwrap();
    assert_eq!((&reaches(ServiceStatus::Running).await.host, &phone.state().borrow().certificate), (&running.host, &running.certificate));
    phone.stop();
    std::fs::remove_dir_all(folder).unwrap();
}

/// 演示时只改变状态
#[tokio::test]
async fn the_demo_changes_only_its_state() {
    let app = App::demo(Machine::demo().system());
    let state = || app.phone.state().borrow().clone();
    app.phone.offer(true).unwrap();
    app.phone.pair(10, false).unwrap();
    assert!(state().pairing.is_some() && state().offering.status == ServiceStatus::Running && app.phone.certificate().is_none());
    app.phone.end_pairing();
    app.phone.remove("d1").unwrap();
    app.phone.rename("d2", "x").unwrap();
    assert!(state().pairing.is_none() && state().devices.len() == 1 && state().devices[0].name == "x");
    app.phone.stop();
}

/// 供 `desktop/scripts/phone.mjs` 以无头浏览器走完全程：在环境变量 SESSIONS_HELPER_PHONE 所指的文件夹中，state.json 为目前的状态，命令逐行写入 commands，发往推送服务的请求写入 push-<序号>.json
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "由 scripts/phone.mjs 运行"]
async fn serve() {
    let folder = PathBuf::from(std::env::var_os("SESSIONS_HELPER_PHONE").expect("SESSIONS_HELPER_PHONE"));
    let rig = Rig::new().await;
    let (sent, outbox) = (Arc::new(std::sync::atomic::AtomicU32::new(0)), folder.clone());
    *rig.phone.live.as_ref().unwrap().transport.lock().unwrap() = Arc::new(move |request| {
        let number = sent.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let headers: HashMap<_, _> = request.headers.iter().cloned().collect();
        let _ = std::fs::write(outbox.join(format!("push-{number}.json")), json!({ "url": request.url, "headers": headers, "body": vault::encode(&request.body) }).to_string());
        Box::pin(async { Ok(super::push::Reply { status: 201, ..Default::default() }) })
    });
    let mut done = 0;
    loop {
        let certificate = rig.phone.live.as_ref().unwrap().lock().certificate().cloned().unwrap();
        let leaves: Vec<_> = certificate.leaves.iter().map(|leaf| json!({ "certificate": vault::encode(&leaf.certificate), "from": leaf.from, "until": leaf.until })).collect();
        let now = json!({ "done": done, "state": *rig.state(), "app": rig.app.settings.get().app, "port": rig.port, "root": vault::encode(&certificate.root), "leaves": leaves });
        crate::files::replace(&folder.join("state.json"), now.to_string().as_bytes()).unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        let commands = std::fs::read_to_string(folder.join("commands")).unwrap_or_default();
        for command in commands.lines().skip(done) {
            done += 1;
            let first = rig.state().devices.first().map(|device| device.id.clone()).unwrap_or_default();
            match command {
                "pair" => rig.phone.pair(10, false).unwrap(),
                "offer" => rig.phone.offer(true).unwrap(),
                "end" => rig.phone.end_pairing(),
                "remove" => rig.phone.remove(&first).unwrap(),
                "notify" => crate::alerts::Relay::send(&*rig.phone, crate::alerts::PushMessage { title: "会话等待处理".into(), subtitle: None, body: "修复分页边界".into(), tag: "action-3".into(), session: Some("3".into()), language: Language::Chinese }),
                "lock" => rig.set(|settings| settings.phone.can_change = false),
                "stop" => return,
                other => panic!("{other}"),
            }
        }
    }
}
