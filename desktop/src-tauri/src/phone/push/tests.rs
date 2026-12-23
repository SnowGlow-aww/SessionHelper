//! 移植自原版 `tests/push.swift`。由电脑的通知发出的部分在 `alerts/`；页面的脚本在 macOS 版的测试与无头浏览器中核对。

use super::super::access::Phone;
use super::super::server::{Handler, Response, Server};
use super::super::tests::{Authenticator, Rig};
use super::*;
use crate::alerts::Relay;
use crate::contract::{Language, PhoneNotify};
use ring::signature::{UnparsedPublicKey as Verifier, ECDSA_P256_SHA256_FIXED};
use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::sync::Mutex;

/// 浏览器一方：持有订阅的私钥，自行按 RFC 8291 与 8188 解密。密钥的推导以 HMAC 逐步写出，不借用加密时所用的函数
struct Browser {
    key: EphemeralPrivateKey,
    auth: Vec<u8>,
    endpoint: String,
}

impl Browser {
    fn new() -> Self {
        Browser { key: EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).unwrap(), auth: vault::random::<16>().to_vec(), endpoint: format!("https://web.push.apple.com/{}", uuid::Uuid::new_v4()) }
    }

    fn public(&self) -> Vec<u8> {
        self.key.compute_public_key().unwrap().as_ref().to_vec()
    }

    fn body(&self) -> Value {
        json!({ "endpoint": self.endpoint, "p256dh": vault::encode(&self.public()), "auth": vault::encode(&self.auth) })
    }

    fn subscription(&self) -> Subscription {
        Subscription::new(&self.endpoint, self.public(), self.auth.clone(), None).unwrap()
    }

    fn open(&self, message: &[u8]) -> Option<Vec<u8>> {
        let hash = |key: &[u8], text: &[u8]| hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), text).as_ref().to_vec();
        if message.len() <= 86 || message[20] != 65 || (u32::from_be_bytes(message[16..20].try_into().unwrap()) as usize) < message.len() - 86 {
            return None;
        }
        let (salt, sender, sealed) = (&message[..16], &message[21..86], &message[86..]);
        // SAFETY: ring 不允许同一私钥使用两次，而浏览器须能解开多条；其中没有需要释放的内容，按位复制即可。只用于测试
        let key = unsafe { std::ptr::read(&self.key) };
        let shared = agree_ephemeral(key, &UnparsedPublicKey::new(&ECDH_P256, sender), |shared| shared.to_vec()).ok()?;
        let input = hash(&hash(&self.auth, &shared), &[b"WebPush: info\0", self.public().as_slice(), sender, &[1]].concat());
        let base = hash(salt, &input);
        let (content, nonce) = (hash(&base, b"Content-Encoding: aes128gcm\0\x01"), hash(&base, b"Content-Encoding: nonce\0\x01"));
        let mut plain = sealed.to_vec();
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &content[..16]).unwrap());
        let plain = key.open_in_place(Nonce::try_assume_unique_for_key(&nonce[..12]).unwrap(), Aad::empty(), &mut plain).ok()?;
        plain.strip_suffix(&[2]).map(<[u8]>::to_vec)
    }

    fn read(&self, message: &[u8]) -> Value {
        self.open(message).and_then(|plain| serde_json::from_slice(&plain).ok()).unwrap_or_default()
    }

    fn title(&self, message: &[u8]) -> String {
        self.read(message)["notification"]["title"].as_str().unwrap_or_default().into()
    }
}

fn message(title: &str, body: &str, tag: &str) -> PushMessage {
    PushMessage { title: title.into(), subtitle: None, body: body.into(), tag: tag.into(), session: None, language: Language::Chinese }
}

fn raw(text: &str) -> Vec<u8> {
    vault::decode(text).unwrap()
}

/// RFC 8291 附录 A：以其中给出的共享秘密核对，逐字节相同
#[test]
fn the_example_of_the_standard() {
    let phone = Subscription { endpoint: String::new(), p256dh: raw("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4"), auth: raw("BTBZMqHH6r4Tts7J_aSIgg"), login: None };
    let own = raw("BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8");
    let salt: [u8; 16] = raw("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();
    let sealed = seal(b"When I grow up, I want to be a watermelon", &raw("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs"), &phone, &own, &salt).unwrap();
    assert_eq!(vault::encode(&sealed[..86]), "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8");
    assert_eq!(vault::encode(&sealed[86..]), "8pfeW0KbunFT06SuDKoJH9Ql87S1QUrdirN6GcG7sFz1y1sqLgVi1VhjVkHsUoEsbI_0LpXMuGvnzQ");
}

#[test]
fn only_the_holder_can_read() {
    let (browser, plain) = (Browser::new(), b"secret".to_vec());
    let (once, twice) = (encrypt(&plain, &browser.subscription()).unwrap(), encrypt(&plain, &browser.subscription()).unwrap());
    assert_eq!((browser.open(&once), browser.open(&twice), Browser::new().open(&once)), (Some(plain.clone()), Some(plain), None));
    assert_ne!(once, twice, "每次使用不同的密钥与盐");
}

#[test]
fn subscriptions_are_checked() {
    let good = ["https://web.push.apple.com/abc", "https://api.push.apple.com/3/device/x", "https://fcm.googleapis.com/fcm/send/a:b", "https://updates.push.services.mozilla.com/wpush/v2/x", "https://wns2-par02p.notify.windows.com/w/?token=x", "https://FCM.googleapis.com:443/x"];
    let long = format!("https://web.push.apple.com/{}", "x".repeat(2048));
    let bad = [
        "http://web.push.apple.com/abc", "https://push.apple.com/x", "https://web.push.apple.com.evil.example/x", "https://evilpush.apple.com/x", "https://notify.windows.com/x", "https://a.fcm.googleapis.com/x", "https://web.push.apple.com:8443/x",
        "https://user@web.push.apple.com/x", "https://evil.example%2F.push.apple.com/x", "https://evil.example/.push.apple.com", "https://evil.example\\@web.push.apple.com/x", "https://web.push.apple.com@evil.example/", "https://evil.example#.push.apple.com",
        "https://web.push.apple.com/x#y", "https://evil.example?.push.apple.com", "https://192.168.1.1/x", "https://localhost/x", "web.push.apple.com", "", &long,
    ];
    for endpoint in good { assert!(address(endpoint).is_some(), "{endpoint}"); }
    for endpoint in bad { assert!(address(endpoint).is_none(), "{endpoint}"); }
    let (point, auth) = (Browser::new().public(), vec![1; 16]);
    let mut off = point.clone();
    off[64] ^= 1;
    let make = |point: &[u8], auth: &[u8]| Subscription::new(good[0], point.to_vec(), auth.to_vec(), None);
    assert!(make(&point, &auth).is_some() && make(&off, &auth).is_none() && make(&point[1..], &auth).is_none() && make(&[0; 65], &auth).is_none() && make(&point, &auth[1..]).is_none());
}

/// 核对令牌的签名，返回其内容
fn claims(authorization: &str, key: &str) -> Option<Value> {
    let token = authorization.strip_prefix("vapid t=")?.strip_suffix(&format!(", k={key}"))?;
    let (text, signature) = token.rsplit_once('.')?;
    Verifier::new(&ECDSA_P256_SHA256_FIXED, vault::decode(key)?).verify(text.as_bytes(), &vault::decode(signature)?).ok()?;
    let (head, content) = text.split_once('.')?;
    assert_eq!(serde_json::from_slice::<Value>(&vault::decode(head)?).ok()?, json!({ "typ": "JWT", "alg": "ES256" }));
    serde_json::from_slice(&vault::decode(content)?).ok()
}

#[test]
fn tokens_are_signed_and_reused() {
    let mut identity = Identity::generate().unwrap();
    let (now, apple, google): (i64, Uri, Uri) = (1_800_000_000, "https://web.push.apple.com/abc".parse().unwrap(), "https://fcm.googleapis.com/x".parse().unwrap());
    let key = identity.public_key();
    let first = identity.authorization(&apple, now).unwrap();
    assert_eq!(claims(&first, &key).unwrap(), json!({ "aud": "https://web.push.apple.com", "exp": now + 43_200, "sub": "https://github.com/SnowGlow-aww/SessionHelper" }));
    assert_eq!(identity.authorization(&apple, now + 10 * 3600).unwrap(), first);
    assert_eq!(claims(&identity.authorization(&google, now).unwrap(), &key).unwrap()["aud"], "https://fcm.googleapis.com", "各推送服务分别签发");
    assert_ne!(identity.authorization(&apple, now + 41_400).unwrap(), first, "将到期时换新");
    // 时钟由偏快改正后，不再使用期限过长的令牌
    let ahead = identity.authorization(&apple, now + 20 * 3600).unwrap();
    let back = identity.authorization(&apple, now).unwrap();
    assert!(ahead != back && claims(&back, &key).unwrap()["exp"] == now + 43_200);
    assert_eq!(Identity::open(identity.secret.clone()).unwrap().public_key(), key);
    assert!(Identity::open(Secret(vec![1, 2, 3])).is_none());
}

#[test]
fn long_messages_are_cut() {
    let long = PushMessage { title: "名".repeat(500), subtitle: Some("副题".into()), body: "🧑‍🧑‍🧒‍🧒\"字\n".repeat(800), tag: "t".repeat(900), session: Some("a b/&é".into()), language: Language::Chinese };
    let (browser, data) = (Browser::new(), payload(&long, "https://my-pc.local:8443"));
    let sealed = encrypt(&data, &browser.subscription()).unwrap();
    assert!(data.len() <= MAXIMUM_PAYLOAD && data.len() > 3900 && sealed.len() <= 4096);
    let shown = browser.read(&sealed)["notification"].clone();
    let body = shown["body"].as_str().unwrap();
    assert!(body.starts_with("副题\n🧑‍🧑‍🧒‍🧒\"字\n") && body.ends_with('…'));
    assert!(shown["title"].as_str().unwrap().ends_with("名…") && shown["navigate"] == "https://my-pc.local:8443/?open=a%20b%2F%26%C3%A9");
    let bare: Value = serde_json::from_slice(&payload(&message("", "", "x"), "https://my-pc.local")).unwrap();
    assert_eq!(bare, json!({ "web_push": 8030, "notification": { "title": "Sessions Helper", "body": "", "navigate": "https://my-pc.local/", "tag": "x", "renotify": true, "lang": "zh-Hans" } }));
    assert_eq!([delay("120", 0), delay("Wed, 21 Oct 2015 07:28:10 GMT", 1_445_412_480), delay("-3", 0), delay("稍后", 0)], [Some(120.0), Some(10.0), Some(0.0), None]);
}

// ───────────── 订阅与发送 ─────────────

#[derive(Clone, Default)]
struct Reply_ {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: &'static str,
}

fn status(status: u16) -> Reply_ {
    Reply_ { status, ..Reply_::default() }
}

/// 本机回环上的假推送服务：记下收到的请求，依次给出事先备好的答复
struct Service {
    _server: Server,
    received: Arc<Mutex<Vec<super::super::server::Request>>>,
    answers: Arc<Mutex<VecDeque<Reply_>>>,
}

impl Service {
    /// 占用手机服务之后的第二个端口；phone 的请求改发往此处，其余与实际相同
    async fn start(port: u16, phone: &Phone) -> Self {
        let (received, answers): (Arc<Mutex<Vec<_>>>, Arc<Mutex<VecDeque<Reply_>>>) = Default::default();
        let (log, next) = (received.clone(), answers.clone());
        let handler: Handler = Arc::new(move |request| {
            log.lock().unwrap().push(request);
            let answer = next.lock().unwrap().pop_front().unwrap_or(status(201));
            Box::pin(async move { Response { status: answer.status, kind: "text/plain".into(), headers: answer.headers.iter().map(|(name, value)| (name.to_string(), value.clone())).collect(), body: answer.body.into() } })
        });
        let server = Server::start(Ipv4Addr::LOCALHOST, port, None, handler).await.unwrap();
        *phone.live.as_ref().unwrap().transport.lock().unwrap() = Arc::new(move |mut request| {
            let path = request.url.split_once("//").unwrap().1.split_once('/').unwrap().1;
            request.url = format!("http://127.0.0.1:{port}/{path}");
            transport()(request)
        });
        Service { _server: server, received, answers }
    }

    fn prepare(&self, answers: impl IntoIterator<Item = Reply_>) {
        *self.answers.lock().unwrap() = answers.into_iter().collect();
        self.received.lock().unwrap().clear();
    }

    /// 等到收到 count 次请求；再稍候片刻，确认没有更多
    async fn arrive(&self, count: usize) -> Vec<super::super::server::Request> {
        for _ in 0..150 {
            if self.received.lock().unwrap().len() >= count { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        self.received.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn phones_subscribe_and_receive() {
    let rig = Rig::new().await;
    let service = Service::start(rig.port + 2, &rig.phone).await;
    let live = rig.phone.live.as_ref().unwrap();
    let waits: Arc<Mutex<Vec<f64>>> = Arc::default();
    let quick = {
        let waits = waits.clone();
        Arc::new(move |seconds| -> Pin<Box<dyn Future<Output = ()> + Send>> {
            waits.lock().unwrap().push(seconds);
            Box::pin(async {})
        })
    };
    *live.pause.lock().unwrap() = quick.clone();
    // 两部手机；第一部的通行密钥同步到了另一台设备，各有登录
    let (mobile, other) = (Authenticator::new(), Authenticator::new());
    let handset = rig.finish(&rig.token(), &mobile).await.cookie.unwrap();
    let second = rig.finish(&rig.token(), &other).await.cookie.unwrap();
    let tablet = rig.login(&mobile, None, None).await.0.cookie.unwrap();
    let (handset, tablet, second) = (Some(handset.as_str()), Some(tablet.as_str()), Some(second.as_str()));
    let receives = || rig.state().devices.iter().map(|device| device.receives).collect::<Vec<_>>();

    let mut browser = Browser::new();
    for (path, body) in [("/api/push", browser.body()), ("/api/push/off", json!({})), ("/api/push/test", json!({}))] {
        assert_eq!((rig.post(path, body.clone(), None).await.status, rig.post(path, body, Some("编造")).await.status), (401, 401));
    }
    let before = rig.get("/api/push", handset).await;
    let key = before.body["key"].as_str().unwrap().to_string();
    assert!(before.body["on"] == false && before.body["mode"] == "always" && raw(&key).len() == 65 && rig.get("/api/push", tablet).await.body["key"] == key.as_str(), "首次需要时生成密钥，此后不变");
    assert_eq!(rig.post("/api/push/test", json!({}), handset).await.status, 400);
    let mut stray = browser.body();
    stray["endpoint"] = "https://evil.example/x".into();
    assert_eq!((rig.post("/api/push", stray, handset).await.status, rig.post("/api/push", json!({ "endpoint": browser.endpoint }), handset).await.status), (400, 400));
    assert!(!rig.phone.reaches());

    assert_eq!(rig.post("/api/push", browser.body(), handset).await.body["ok"], true);
    assert!(rig.get("/api/push", handset).await.body["on"] == true && rig.get("/api/push", tablet).await.body["on"] == false && receives() == [true, false] && rig.phone.reaches());
    let tested = rig.post("/api/push/test", json!({}), handset).await;
    let sample = service.arrive(1).await.remove(0);
    let header = |name: &str| sample.headers.get(name).map(String::as_str);
    assert!(tested.body["ok"] == true && sample.method == "POST" && browser.endpoint.ends_with(&sample.path));
    assert_eq!(claims(header("authorization").unwrap(), &key).unwrap()["aud"], "https://web.push.apple.com");
    assert_eq!([header("content-encoding"), header("ttl"), header("urgency"), header("user-agent"), header("accept-language"), header("cookie")], [Some("aes128gcm"), Some("43200"), Some("high"), Some("SessionHelper"), Some("*"), None]);
    assert!(header("topic").unwrap().len() == 32 && browser.title(&sample.body) == "测试通知");
    // 内容所用的语言随手机
    service.prepare([]);
    rig.ask(&rig.phone, "POST", "/api/push/test", Some(json!({})), handset, &[("accept-language", "en")]).await;
    assert_eq!(browser.read(&service.arrive(1).await[0].body)["notification"]["lang"], "en");

    // 设置为关闭，或尚未离开电脑时不发送
    let send = |title: &str, tag: &str| rig.phone.send(message(title, "乙", tag));
    service.prepare([]);
    rig.set(|settings| settings.phone.notify = PhoneNotify::Off);
    send("甲", "x");
    rig.set(|settings| settings.phone.notify = PhoneNotify::Away);
    send("甲", "x");
    let near = rig.phone.reaches();
    assert!(service.arrive(0).await.is_empty() && !near);
    *rig.machine.locked.lock().unwrap() = Some(true);
    send("甲", "x");
    assert_eq!(service.arrive(1).await.len(), 1, "锁定即视为离开");
    rig.set(|settings| settings.phone.notify = PhoneNotify::Always);

    // 繁忙时至多再试两次，并遵守对方要求的间隔；要求等待过久、被拒绝或要求重定向时不再试
    let retry = |status: u16, seconds: &str| Reply_ { status, headers: vec![("Retry-After", seconds.into())], body: "" };
    let away = Reply_ { status: 307, headers: vec![("Location", format!("http://127.0.0.1:{}/other", rig.port + 2))], body: "" };
    let denied = Reply_ { status: 403, headers: vec![], body: "{\"reason\":\"BadJwtToken\"}" };
    for (answers, count, waited) in [
        (vec![status(503), retry(429, "45")], 3, vec![2.0, 45.0]),
        (vec![status(500), status(500), status(500), status(500)], 3, vec![2.0, 10.0]),
        (vec![retry(429, "7200")], 1, vec![]),
        (vec![denied.clone()], 1, vec![]),
        (vec![away], 1, vec![]),
    ] {
        service.prepare(answers);
        waits.lock().unwrap().clear();
        send("甲", "x");
        assert_eq!((service.arrive(count).await.len(), waits.lock().unwrap().clone()), (count, waited));
    }
    service.prepare([denied]);
    let reason = rig.post("/api/push/test", json!({}), handset).await;
    assert_eq!((reason.status, reason.body["error"].as_str()), (503, Some("推送服务未接受通知（403 BadJwtToken）")));
    let network = std::mem::replace(&mut *live.transport.lock().unwrap(), Arc::new(|_| Box::pin(async { Err(t!("连接超时")) })));
    assert_eq!(rig.post("/api/push/test", json!({}), handset).await.body["error"], "无法连接推送服务：连接超时");
    *live.transport.lock().unwrap() = network;

    // 等待重试期间已关闭，或已有同类的新通知时，不再发送
    let app = rig.app.clone();
    *live.pause.lock().unwrap() = Arc::new(move |_| {
        app.settings.update(|settings, _| settings.phone.notify = PhoneNotify::Off).unwrap();
        Box::pin(async {})
    });
    service.prepare([status(503)]);
    send("甲", "x");
    assert_eq!(service.arrive(1).await.len(), 1);
    rig.set(|settings| settings.phone.notify = PhoneNotify::Always);
    let (phone, back) = (rig.phone.clone(), quick.clone());
    *live.pause.lock().unwrap() = Arc::new(move |_| {
        let (phone, back) = (phone.clone(), back.clone());
        Box::pin(async move {
            *phone.live.as_ref().unwrap().pause.lock().unwrap() = back;
            phone.send(message("较新", "", "x"));
            tokio::time::sleep(Duration::from_millis(200)).await;
        })
    });
    service.prepare([status(503)]);
    send("甲", "x");
    let titles: Vec<String> = service.arrive(2).await.iter().map(|request| browser.title(&request.body)).collect();
    assert_eq!(titles, ["甲", "较新"]);

    // 同一浏览器重新登录后，仍接收通知；重新启动后密钥与订阅不变
    let fresh = rig.login(&mobile, None, handset).await.0.cookie.unwrap();
    let fresh = Some(fresh.as_str());
    assert!(rig.get("/api/push", fresh).await.body["on"] == true && rig.get("/api/push", handset).await.status == 401);
    {
        rig.set(|settings| settings.phone.enabled = false);
        rig.phone.apply().await;
        rig.set(|settings| settings.phone.enabled = true);
        let again = rig.reopen().await;
        let restarted = rig.ask(&again, "GET", "/api/push", None, fresh, &[]).await;
        assert!(restarted.body["on"] == true && restarted.body["key"] == key.as_str());
        again.stop();
        tokio::time::sleep(Duration::from_millis(100)).await;
        rig.phone.apply().await;
    }
    // 同一浏览器的订阅只记在最近登录的手机名下，不会重复收到
    let mut pad = Browser::new();
    pad.endpoint = "https://fcm.googleapis.com/fcm/send/pad".into();
    rig.post("/api/push", pad.body(), tablet).await;
    service.prepare([]);
    send("甲", "x");
    assert_eq!(service.arrive(2).await.len(), 2);
    rig.post("/api/push", pad.body(), second).await;
    let places: Vec<Vec<String>> = live.lock().record.devices.iter().map(|device| device.push.iter().map(|item| item.endpoint.clone()).collect()).collect();
    assert_eq!(places, [[browser.endpoint.clone()], [pad.endpoint.clone()]]);

    // 推送服务告知已失效时，删除订阅；关闭、退出或移除后不再接收
    service.prepare([status(410), status(410)]);
    send("甲", "x");
    service.arrive(2).await;
    // 请求到达时应答尚未处理完，稍候才删除
    let began = std::time::Instant::now();
    while receives() != [false, false] && began.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(receives(), [false, false]);
    browser.endpoint = format!("{}-2", browser.endpoint);
    rig.post("/api/push", browser.body(), fresh).await;
    rig.post("/api/push", pad.body(), second).await;
    assert_eq!(rig.post("/api/push/off", json!({}), fresh).await.body["ok"], true);
    assert_eq!(receives(), [false, true]);
    rig.post("/api/push", browser.body(), fresh).await;
    rig.post("/api/logout", json!({}), fresh).await;
    assert_eq!(receives(), [false, true]);
    let phone = rig.phone.clone();
    *live.pause.lock().unwrap() = Arc::new(move |_| {
        let id = phone.state().borrow().devices[1].id.clone();
        phone.remove(&id).unwrap();
        Box::pin(async {})
    });
    service.prepare([status(503)]);
    send("甲", "x");
    assert_eq!((service.arrive(1).await.len(), rig.state().devices.len()), (1, 1), "移除手机后，尚在重试的也不再发送");
    rig.post("/api/push", browser.body(), tablet).await;
    assert!(rig.phone.reaches());
    rig.phone.sign_out().unwrap();
    assert!(!rig.phone.reaches() && rig.state().devices.len() == 1 && rig.get("/api/me", tablet).await.body["signedIn"] == false);
}
