//! 对手机各请求的应答：页面、登记与登录、数据、设置与订阅。移植自原版 `PhoneAccess.swift` 的“应答”一节，接口与应答的内容相同。

use super::access::{announce, Inner, Phone};
use super::certificate::Certificate;
use super::passkeys::{self, Expected, Problem};
use super::push::Subscription;
use super::record::{Device, Login};
use super::server::{Handler, Request, Response};
use super::{data, digest, vault};
use crate::alerts::PushMessage;
use crate::context::App;
use crate::contract::{ErrorCode, FormValue, Language, LanguageChoice, Millis};
use crate::demo::now;
use crate::form::{self, Audience};
use crate::{i18n, t};
use ring::hmac;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::Arc;

const SESSION: &str = "__Host-session";
const DAY: Millis = 86_400_000;
const LOGINS_PER_DEVICE: usize = 5;
/// 登录与登记的请求，每个地址每分钟至多的次数
const ATTEMPTS: usize = 20;

/// 签发的随机数与登录次数的限制，只在内存中
pub struct Guard {
    /// 签发随机数所用的密钥
    secret: hmac::Key,
    /// 已用过的随机数记到其过期为止
    consumed: HashMap<Vec<u8>, i64>,
    attempts: HashMap<String, Vec<Millis>>,
}

impl Default for Guard {
    fn default() -> Self {
        Guard { secret: hmac::Key::new(hmac::HMAC_SHA256, &vault::random::<32>()), consumed: HashMap::new(), attempts: HashMap::new() }
    }
}

#[derive(Clone, Copy, PartialEq)]
#[repr(u8)]
enum Purpose {
    Register = 1,
    Login = 2,
}

impl Guard {
    fn permits(&mut self, peer: &str) -> bool {
        let now = now();
        self.attempts.retain(|_, times| {
            times.retain(|at| now - at < 60_000);
            !times.is_empty()
        });
        let times = self.attempts.entry(peer.into()).or_default();
        let permitted = times.len() < ATTEMPTS;
        if permitted {
            times.push(now);
        }
        permitted
    }

    /// 随机数自带用途、期限与签名，签发时不留记录，因此他人大量索取也不会挤掉正在使用的
    fn challenge(&self, purpose: Purpose) -> String {
        let expires = (now() / 1000 + 180) as u64;
        let body = [&vault::random::<16>()[..], &[purpose as u8], &expires.to_be_bytes()].concat();
        vault::encode(&[body.as_slice(), hmac::sign(&self.secret, &body).as_ref()].concat())
    }

    /// 取出请求中所用的随机数；每个只能用一次
    fn take(&mut self, client_data: &[u8], purpose: Purpose) -> Result<Vec<u8>, Problem> {
        let object: Map<String, Value> = serde_json::from_slice(client_data).map_err(|_| Problem::Challenge)?;
        let value = object.get("challenge").and_then(Value::as_str).and_then(vault::decode).filter(|value| value.len() == 57).ok_or(Problem::Challenge)?;
        let (body, tag) = value.split_at(25);
        if hmac::verify(&self.secret, body, tag).is_err() || body[16] != purpose as u8 {
            return Err(Problem::Challenge);
        }
        let (expires, now) = (body[17..].iter().fold(0u64, |all, byte| all << 8 | u64::from(*byte)) as i64, now() / 1000);
        self.consumed.retain(|_, expires| *expires > now);
        if expires <= now || self.consumed.contains_key(&value) {
            return Err(Problem::Challenge);
        }
        self.consumed.insert(value.clone(), expires);
        Ok(value)
    }
}

/// 设置中指定了语言的，手机与电脑相同；跟随系统时，以手机浏览器的语言为准
fn language(app: &App, request: &Request) -> Language {
    match app.settings.get().app.appearance.language {
        LanguageChoice::Chinese => Language::Chinese,
        LanguageChoice::English => Language::English,
        LanguageChoice::System => {
            let given = request.headers.get("accept-language").map(String::as_str).unwrap_or_default();
            let wanted: Vec<String> = given.split(',').filter_map(|part| part.split(';').next()).map(|part| part.trim().to_string()).filter(|part| !part.is_empty() && part != "*").collect();
            if wanted.is_empty() { app.settings.get().language } else { i18n::resolve(&wanted) }
        }
    }
}

/// 本机的名称
fn computer(app: &App) -> String {
    app.shell.info().borrow().device.clone()
}

/// 在后台线程执行会阻塞的工作，文字仍用手机的语言
async fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let language = i18n::current();
    tokio::task::spawn_blocking(move || i18n::with(language, work)).await.map_err(|error| log::warn!("{error}")).ok()
}

/// 登录凭据的摘要
fn login_of(request: &Request) -> Option<String> {
    request.cookie(SESSION).map(|token| hash(token.as_bytes()))
}

fn hash(data: &[u8]) -> String {
    vault::encode(ring::digest::digest(&ring::digest::SHA256, data).as_ref())
}

fn bytes(body: &Map<String, Value>, key: &str) -> Option<Vec<u8>> {
    body.get(key)?.as_str().and_then(vault::decode)
}

fn done() -> Response {
    Response::json(&json!({ "ok": true }))
}

fn cookie(mut response: Response, value: &str, days: i64) -> Response {
    response.headers.push(("Set-Cookie".into(), format!("{SESSION}={value}; Path=/; Max-Age={}; Secure; HttpOnly; SameSite=Strict", days * 86_400)));
    response
}

/// 由浏览器标识推断的初始名称，可在本机修改
fn device_name(agent: &str) -> String {
    let known = [("iPhone", "iPhone".to_string()), ("iPad", "iPad".into()), ("Android", t!("Android 手机")), ("Macintosh", "Mac".into()), ("Windows", t!("Windows 电脑"))];
    known.into_iter().find(|(mark, _)| agent.contains(mark)).map_or_else(|| t!("手机"), |(_, name)| name)
}

impl Inner {
    /// 有效期以当前的设置为准：缩短后，早先的登录随之提前失效
    fn signed_in(&self, app: &App, request: &Request) -> Option<Device> {
        let digest = login_of(request)?;
        let login = self.record.logins.iter().find(|login| login.digest == digest).filter(|login| is_valid(app, login))?;
        self.record.devices.iter().find(|device| device.id == login.device && Some(&device.host) == self.record.host.as_ref()).cloned()
    }

    /// 口令有 192 位，无从猜测；不因输错而作废，以免局域网中的他人借此打断添加
    fn accepts(&self, body: &Map<String, Value>) -> bool {
        let (Some(pairing), Some(token)) = (self.pairing.as_ref().filter(|pairing| pairing.expires > now()), body.get("token").and_then(Value::as_str)) else { return false };
        // 比较摘要，用时与内容无关
        let hash = |text: &str| ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
        hash(&pairing.token).as_ref().iter().zip(hash(token).as_ref()).fold(0, |all, (a, b)| all | (a ^ b)) == 0
    }
}

fn is_valid(app: &App, login: &Login) -> bool {
    login.since + i64::from(app.settings.get().app.phone.login_days) * DAY > now()
}

/// 发出此请求的手机的订阅
fn subscription(device: &Device, request: &Request) -> Option<Subscription> {
    let login = login_of(request);
    device.push.iter().find(|item| item.login.is_some() && item.login == login).cloned()
}

/// 主题或图标改变后随之改变
fn theme_mark(app: &App) -> String {
    digest(format!("{} {}", app.themes.mark(), app.icons.mark()).as_bytes())
}

fn style(app: &App) -> Response {
    Response::new("text/css", &[("Cache-Control", "no-cache")], app.themes.css())
}

impl Phone {
    pub async fn answer(self: &Arc<Self>, request: Request) -> Response {
        let Some(app) = self.app() else { return Response::problem(404, "") };
        let about = format!("{} {}", request.method, request.path);
        let response = i18n::answer_in(language(&app, &request), self.handle(&app, request)).await;
        // 调试级别，平时不写入磁盘；路径中没有机密
        log::debug!("{about} {} {}", response.status, response.body.len());
        response
    }

    async fn handle(self: &Arc<Self>, app: &App, request: Request) -> Response {
        let Some(live) = &self.live else { return Response::problem(404, "") };
        let (authority, address) = {
            let inner = live.lock();
            (inner.authority(inner.port()), inner.address(inner.port()))
        };
        let header = |name: &str| request.headers.get(name).map(String::as_str).unwrap_or_default();
        // 只接受以本机名称发来的请求，防止其他网站把自己的域名指向本机
        if header("host").to_lowercase() != authority {
            return Response::problem(403, t!("请使用 {0} 访问", address));
        }
        let post = request.method == "POST";
        if request.path.starts_with("/api/") {
            if post && (header("origin") != address || !header("content-type").starts_with("application/json")) {
                return Response::problem(403, t!("请求来源无效"));
            }
            return self.api(app, &request, &address).await;
        }
        if post {
            return Response::problem(405, "");
        }
        let device = computer(app);
        match request.path.as_str() {
            "/theme.css" => style(app),
            "/" => live.pages.index(&device, &theme_mark(app)).unwrap_or_else(|| Response::problem(404, "")),
            "/strings.js" => live.pages.strings(&device),
            path => match path.strip_prefix("/icons/") {
                // 可能是用户自选的图片，因此登录后才提供
                Some(_) if live.lock().signed_in(app, &request).is_none() => Response::problem(401, t!("请先登录")),
                Some(name) => match app.icons.file(name) {
                    Some((kind, data)) => Response::new(kind, &[("Cache-Control", "max-age=86400"), ("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'")], data),
                    None => Response::problem(404, ""),
                },
                None => live.pages.file(path).cloned().unwrap_or_else(|| Response::problem(404, t!("没有此页面"))),
            },
        }
    }

    async fn api(self: &Arc<Self>, app: &App, request: &Request, address: &str) -> Response {
        let Some(live) = &self.live else { return Response::problem(404, "") };
        let body: Map<String, Value> = serde_json::from_slice(&request.body).unwrap_or_default();
        let limited = |work: &dyn Fn() -> Response| {
            let permitted = live.lock().login.permits(&request.peer);
            if permitted { work() } else { Response::problem(429, t!("尝试过于频繁，请一分钟后再试")) }
        };
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/api/me") => {
                let inner = live.lock();
                let known = inner.record.devices.iter().any(|device| Some(&device.host) == inner.record.host.as_ref());
                let me = json!({ "signedIn": inner.signed_in(app, request).is_some(), "hasDevices": known });
                drop(inner);
                return self.marked(app, Response::json(&me));
            }
            ("POST", "/api/pair/start") => return limited(&|| self.start_pairing(app, &body)),
            ("POST", "/api/pair/finish") => return limited(&|| self.finish_pairing(app, &body, request, address)),
            ("POST", "/api/login/start") => return limited(&|| self.start_login()),
            ("POST", "/api/login/finish") => return limited(&|| self.finish_login(app, &body, request, address)),
            ("POST", "/api/logout") => {
                self.sign_out_one(request);
                return cookie(done(), "", 0);
            }
            _ => {}
        }
        let Some(device) = live.lock().signed_in(app, request) else { return Response::problem(401, t!("请先登录")) };
        self.reached(&request.peer);
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/api/sessions") => self.marked(app, Response::json(&data::sessions(app))),
            ("GET", "/api/performance") => self.marked(app, Response::json(&data::performance(app))),
            ("GET", "/api/usage") => match data::range(&request.query, now()) {
                Some(range) => self.marked(app, Response::json(&data::usage(app, range, data::metric(&request.query)).await)),
                None => Response::problem(400, t!("时间范围无效")),
            },
            ("GET", "/api/settings") => self.marked(app, settings(app).await),
            ("POST", "/api/settings") => {
                let value = body.get("value").and_then(|value| serde_json::from_value::<FormValue>(value.clone()).ok());
                let (Some(path), Some(value)) = (body.get("path").and_then(Value::as_str).map(String::from), value) else { return Response::problem(400, t!("填写的内容无效")) };
                let own = app.clone();
                match aside(move || form::change(&own, Audience::Phone, &path, value)).await {
                    Some(Ok(())) => self.marked(app, settings(app).await),
                    None => Response::problem(503, ""),
                    Some(Err(error)) => Response::problem(if error.code == ErrorCode::Locked { 403 } else { 400 }, error.message),
                }
            }
            ("GET", "/api/push") => {
                let Some(key) = self.push_key() else { return Response::problem(503, t!("通知无法加密")) };
                // 新生成密钥时，原有的订阅已一并清除
                let on = live.lock().record.device(&device.id).is_some_and(|device| subscription(device, request).is_some());
                Response::json(&json!({ "key": key, "on": on, "mode": app.settings.get().app.phone.notify }))
            }
            ("POST", "/api/push") => self.subscribe(&body, &device, request),
            ("POST", "/api/push/off") => {
                if let Some(own) = subscription(&device, request) {
                    let mut inner = live.lock();
                    inner.record.unsubscribe(|item| *item == own);
                    let _ = live.save(&mut inner);
                    drop(inner);
                    self.publish();
                }
                done()
            }
            ("POST", "/api/push/test") => self.test(&device, request).await,
            _ => Response::problem(404, t!("没有此接口")),
        }
    }

    /// 时间另放在首部，使内容未变时正文完全相同，手机不必重画。页面与主题改变后，手机据此重新载入
    fn marked(&self, app: &App, mut response: Response) -> Response {
        let Some(live) = &self.live else { return response };
        response.headers.extend([
            ("X-Now".into(), format!("{:.3}", now() as f64 / 1000.0)),
            ("X-Page".into(), live.pages.mark(&computer(app))),
            ("X-Theme".into(), theme_mark(app)),
        ]);
        response
    }

    // ───────────── 登记 ─────────────

    fn expired(app: &App) -> Response {
        Response::problem(403, t!("二维码已失效，请在 {0} 上重新添加", computer(app)))
    }

    fn start_pairing(&self, app: &App, body: &Map<String, Value>) -> Response {
        let Some(live) = &self.live else { return Response::problem(404, "") };
        let inner = live.lock();
        let Some(host) = inner.record.host.as_ref().filter(|_| inner.accepts(body)) else { return Self::expired(app) };
        let known = inner.record.devices.iter().filter(|device| device.host == *host).map(|device| json!({ "type": "public-key", "id": vault::encode(&device.credential.id) }));
        Response::json(&json!({
            "challenge": inner.login.challenge(Purpose::Register),
            "rp": { "id": host, "name": "Sessions Helper" },
            "user": { "id": vault::encode(&inner.record.user), "name": "Sessions Helper", "displayName": computer(app) },
            "pubKeyCredParams": [{ "type": "public-key", "alg": -7 }],
            "authenticatorSelection": { "residentKey": "required", "requireResidentKey": true, "userVerification": "required" },
            "excludeCredentials": known.collect::<Vec<_>>(),
            "attestation": "none", "timeout": 120_000,
        }))
    }

    fn finish_pairing(&self, app: &App, body: &Map<String, Value>, request: &Request, address: &str) -> Response {
        let Some(live) = &self.live else { return Response::problem(404, "") };
        let mut inner = live.lock();
        let Some(host) = inner.record.host.clone().filter(|_| inner.accepts(body)) else { return Self::expired(app) };
        let (Some(client_data), Some(attestation)) = (bytes(body, "clientData"), bytes(body, "attestation")) else { return Response::problem(400, Problem::Malformed.text()) };
        let made = inner.login.take(&client_data, Purpose::Register).and_then(|challenge| passkeys::register(&client_data, &attestation, Expected { challenge: &challenge, origin: address, host: &host }));
        let credential = match made {
            Ok(credential) => credential,
            Err(problem) => return Response::problem(400, problem.text()),
        };
        if inner.record.devices.iter().any(|device| device.credential.id == credential.id) {
            return Response::problem(400, t!("此通行密钥已登记"));
        }
        let agent = request.headers.get("user-agent").map(String::as_str).unwrap_or_default();
        let device = Device { id: uuid::Uuid::new_v4().to_string(), name: i18n::as_application(|| device_name(agent)), host, credential, added: now(), last_used: Some(now()), push: vec![] };
        let (id, name) = (device.id.clone(), device.name.clone());
        inner.record.devices.push(device);
        inner.added = Some(id.clone());
        inner.end_pairing();
        let token = Self::sign_in(live, &mut inner, app, &id, request);
        drop(inner);
        self.publish();
        self.reached(&request.peer);
        announce(app, &name);
        cookie(done(), &token, 400)
    }

    // ───────────── 登录 ─────────────

    fn start_login(&self) -> Response {
        let Some(live) = &self.live else { return Response::problem(404, "") };
        let inner = live.lock();
        Response::json(&json!({ "challenge": inner.login.challenge(Purpose::Login), "rpId": inner.record.host, "userVerification": "required", "timeout": 120_000 }))
    }

    fn finish_login(&self, app: &App, body: &Map<String, Value>, request: &Request, address: &str) -> Response {
        let Some(live) = &self.live else { return Response::problem(404, "") };
        let (Some(id), Some(client_data), Some(authenticator), Some(signature)) = (bytes(body, "id"), bytes(body, "clientData"), bytes(body, "authenticatorData"), bytes(body, "signature")) else {
            return Response::problem(400, Problem::Malformed.text());
        };
        let mut inner = live.lock();
        let challenge = match inner.login.take(&client_data, Purpose::Login) {
            Ok(challenge) => challenge,
            Err(problem) => return Response::problem(401, problem.text()),
        };
        let host = inner.record.host.clone().unwrap_or_default();
        let Some(device) = inner.record.devices.iter_mut().find(|device| device.credential.id == id && device.host == host) else {
            return Response::problem(401, t!("此通行密钥未登记或已移除，请在 {0} 上重新添加", computer(app)));
        };
        match passkeys::verify(&device.credential, &client_data, &authenticator, &signature, Expected { challenge: &challenge, origin: address, host: &host }) {
            Ok(counter) => (device.credential.counter, device.last_used) = (counter, Some(now())),
            Err(problem) => return Response::problem(401, problem.text()),
        }
        let id = device.id.clone();
        let token = Self::sign_in(live, &mut inner, app, &id, request);
        drop(inner);
        self.publish();
        cookie(done(), &token, 400)
    }

    /// 记下新的登录，返回其凭据。有效与否由本机判断；浏览器一律保存到其允许的上限（400 天），以便延长有效期后仍然可用
    fn sign_in(live: &super::access::Live, inner: &mut Inner, app: &App, device: &str, request: &Request) -> String {
        let (token, old) = (vault::encode(&vault::random::<32>()), login_of(request));
        let login = Login { digest: hash(token.as_bytes()), device: device.into(), since: now() };
        // 去掉过期的、由此次取代的，以及同一手机较早的
        let logins = &mut inner.record.logins;
        logins.retain(|login| is_valid(app, login) && Some(&login.digest) != old.as_ref());
        logins.sort_by_key(|login| std::cmp::Reverse(login.since));
        let mut count = 0;
        logins.retain(|login| {
            count += usize::from(login.device == device);
            login.device != device || count < LOGINS_PER_DEVICE
        });
        // 同一浏览器重新登录后，沿用其订阅
        if let Some(device) = inner.record.device(device).filter(|_| old.is_some()) {
            device.push.iter_mut().filter(|item| item.login == old).for_each(|item| item.login = Some(login.digest.clone()));
        }
        inner.record.logins.push(login);
        let _ = live.save(inner);
        token
    }

    /// 未登录者请求退出时不写磁盘
    fn sign_out_one(&self, request: &Request) {
        let (Some(live), Some(digest)) = (&self.live, login_of(request)) else { return };
        let mut inner = live.lock();
        if !inner.record.logins.iter().any(|login| login.digest == digest) {
            return;
        }
        inner.record.logins.retain(|login| login.digest != digest);
        inner.record.unsubscribe(|item| item.login.as_ref() == Some(&digest));
        let _ = live.save(&mut inner);
        drop(inner);
        self.publish();
    }

    // ───────────── 订阅 ─────────────

    fn subscribe(&self, body: &Map<String, Value>, device: &Device, request: &Request) -> Response {
        let Some(live) = &self.live else { return Response::problem(404, "") };
        let item = body.get("endpoint").and_then(Value::as_str).zip(bytes(body, "p256dh")).zip(bytes(body, "auth")).and_then(|((endpoint, key), auth)| Subscription::new(endpoint, key, auth, login_of(request)));
        let Some(item) = item else { return Response::problem(400, t!("订阅无效，或不支持此浏览器的推送服务")) };
        let mut inner = live.lock();
        // 重新添加过的手机，其订阅可能仍记在原先的名下
        inner.record.unsubscribe(|other| other.endpoint == item.endpoint || other.login == item.login);
        let Some(device) = inner.record.device(&device.id) else { return Response::problem(401, t!("请先登录")) };
        device.push.push(item);
        let extra = device.push.len().saturating_sub(LOGINS_PER_DEVICE);
        device.push.drain(..extra);
        let _ = live.save(&mut inner);
        drop(inner);
        self.publish();
        done()
    }

    async fn test(&self, device: &Device, request: &Request) -> Response {
        let Some(phone) = subscription(device, request) else { return Response::problem(400, t!("此手机尚未开启通知")) };
        let message = PushMessage { title: t!("测试通知"), subtitle: None, body: t!("此手机可以收到 Sessions Helper 的通知。"), tag: "test".into(), session: None, language: i18n::current() };
        match self.deliver(message, phone, 1).await {
            Some(problem) => Response::problem(503, problem),
            None => done(),
        }
    }

    // ───────────── 下载证书的网页 ─────────────

    /// 不加密，只提供证书与说明
    pub(super) fn certificate_handler(self: &Arc<Self>, certificate: Certificate) -> Handler {
        let phone = Arc::downgrade(self);
        let certificate = Arc::new(certificate);
        Arc::new(move |request| {
            let (phone, certificate) = (phone.upgrade(), certificate.clone());
            Box::pin(async move {
                let Some((phone, app)) = phone.and_then(|phone| Some((phone.clone(), phone.app()?))) else { return Response::problem(404, "") };
                let Some(live) = &phone.live else { return Response::problem(404, "") };
                if request.method == "POST" {
                    return Response::problem(405, "");
                }
                let missing = || Response::problem(404, "");
                match request.path.as_str() {
                    "/" => i18n::with(language(&app, &request), || live.pages.certificate(&certificate.name, &computer(&app))).unwrap_or_else(missing),
                    "/app.css" => live.pages.file("/app.css").cloned().unwrap_or_else(missing),
                    "/theme.css" => style(&app),
                    "/certificate.cer" => Response::new("application/x-x509-ca-cert", &[("Content-Disposition", "attachment; filename=\"Sessions Helper.cer\""), ("Cache-Control", "no-store")], certificate.root.clone()),
                    _ => missing(),
                }
            })
        })
    }
}

async fn settings(app: &App) -> Response {
    let app = app.clone();
    match aside(move || serde_json::to_value(form::form(&app, Audience::Phone, None)).unwrap_or_default()).await {
        Some(form) => Response::json(&form),
        None => Response::problem(503, ""),
    }
}
