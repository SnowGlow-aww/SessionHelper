//! 手机访问的开关、添加手机与转发通知。移植自原版 `PhoneAccess.swift`；对各请求的应答在 [`super::api`]，记录在 [`super::record`]。
//!
//! 添加手机须在本机上发起：页面凭一次性的口令登记通行密钥，口令十分钟内有效，用后即废。
//! 登录后的凭据只存摘要；移除手机时，其登录同时失效。

use super::certificate::Certificate;
use super::mdns::{self, Responder};
use super::pages::Pages;
use super::push::{self, Identity, Subscription, Transport};
use super::record::{Device, Record};
use super::server::{Handler, Response, Server};
use super::vault;
use crate::alerts::{PushMessage, Relay};
use crate::context::{App, Reply, State, WeakApp};
use crate::contract::*;
use crate::demo::now;
use crate::files::Paths;
use crate::sys::Firewall;
use crate::{i18n, t};
use std::collections::HashMap;
use std::future::Future;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;
use tokio::sync::watch;

/// 重新核对的间隔：适时换用下一张证书、再试未能写入的记录与未能开始的服务、结束到期的添加
const RECHECK: Duration = Duration::from_secs(60);

pub type Pause = Arc<dyn Fn(f64) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

pub struct Phone {
    state: State<PhoneState>,
    /// 演示时没有：内容固定，不监听端口，也不读写记录
    pub(super) live: Option<Live>,
}

pub(super) struct Live {
    this: Weak<Phone>,
    path: PathBuf,
    /// 平时为 0.0.0.0，测试时只在本机内监听，也不应答名称
    address: Ipv4Addr,
    pub pages: Pages,
    app: OnceLock<WeakApp>,
    /// 启动与停止依次进行
    turn: tokio::sync::Mutex<()>,
    stopped: AtomicBool,
    pub inner: Mutex<Inner>,
    /// 向推送服务发送，与重试前的等待；测试时替换
    pub transport: Mutex<Transport>,
    pub pause: Mutex<Pause>,
}

/// 未能监听等的原因。显示时才写成文字，切换语言后随之改变
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Trouble {
    InUse,
    Denied,
    /// 局域网中已有同名的设备
    Conflict(String),
    Other(String),
}

impl Trouble {
    fn of(error: &std::io::Error) -> Self {
        match error.kind() {
            ErrorKind::AddrInUse => Trouble::InUse,
            ErrorKind::PermissionDenied => Trouble::Denied,
            _ => Trouble::Other(error.to_string()),
        }
    }

    fn text(&self) -> String {
        match self {
            Trouble::InUse => t!("端口已被其他程序占用"),
            Trouble::Denied => t!("系统不允许使用此端口，请更换"),
            Trouble::Conflict(host) => t!("局域网中另有名为 {0} 的设备。请关闭手机访问后重新开启，以改用新的名称；已添加的手机须重新添加。", host),
            Trouble::Other(text) => text.clone(),
        }
    }
}

pub(super) struct Opening {
    pub token: String,
    pub expires: Millis,
    /// 由命令行发起，没有窗口可关，到期后自行结束
    unattended: bool,
}

#[derive(Default)]
struct Offering {
    status: Option<Result<bool, Trouble>>,
    server: Option<Server>,
    /// 每次开始或停止加一，较早的开始不再生效
    turn: u32,
}

#[derive(Default)]
pub(super) struct Inner {
    pub record: Record,
    damaged: bool,
    unsaved: Option<String>,
    status: Option<ServiceStatus>,
    trouble: Option<Trouble>,
    /// 正在使用的设置
    active: Option<crate::contract::Phone>,
    server: Option<Server>,
    responder: Option<Responder>,
    /// 正在使用的服务器证书的起始时刻
    leaf: Option<Millis>,
    pub pairing: Option<Opening>,
    offering: Offering,
    /// 最近一次添加成功的手机，用于在本机确认
    pub added: Option<String>,
    firewall: Option<Firewall>,
    /// 已有手机成功访问，足以说明没有被阻止
    reached: bool,
    pub login: super::api::Guard,
    identity: Option<Identity>,
    /// 正在发送的通知中，每部手机每一类最近的一条
    latest: HashMap<String, u64>,
    sent: u64,
}

impl Phone {
    /// 读取记录。文件无法识别时改名保留，并标明 `damaged`
    pub fn open(paths: &Paths) -> Arc<Self> {
        Self::at(&paths.data.join("phone.json"), &paths.phone, Ipv4Addr::UNSPECIFIED)
    }

    /// address 为回环时供测试使用
    pub(super) fn at(path: &Path, pages: &Path, address: Ipv4Addr) -> Arc<Self> {
        let (record, damaged) = Record::load(path);
        let live = |this: &Weak<Phone>| Live {
            this: this.clone(),
            path: path.into(),
            address,
            pages: Pages::load(pages),
            app: OnceLock::new(),
            turn: tokio::sync::Mutex::default(),
            stopped: AtomicBool::new(false),
            inner: Mutex::new(Inner { record, damaged, ..Inner::default() }),
            transport: Mutex::new(push::transport()),
            pause: Mutex::new(Arc::new(|seconds| Box::pin(tokio::time::sleep(Duration::from_secs_f64(seconds))))),
        };
        let off = PhoneState {
            status: ServiceStatus::Off,
            problem: None,
            host: String::new(),
            address: String::new(),
            devices: vec![],
            pairing: None,
            offering: CertificateOffer { status: ServiceStatus::Off, problem: None, code: None },
            certificate: None,
            just_added: None,
            damaged: false,
            unsaved: None,
            firewall: FirewallState::Unknown,
            firewall_hint: None,
        };
        let phone = Arc::new_cyclic(|this| Phone { state: State::new(off), live: Some(live(this)) });
        phone.publish();
        phone
    }

    /// 固定内容，不监听端口
    pub fn demo() -> Arc<Self> {
        Arc::new(Phone { state: State::new(crate::demo::phone()), live: None })
    }

    /// 应用的各部分都已建立后调用一次：依 `settings.phone` 启动、停止或重新启动服务，并在设置改变时照此办理。
    /// 页面的数据与设置清单由 app 取得；在 Tauri 的 tokio 运行时中执行
    pub fn run(self: &Arc<Self>, app: WeakApp) {
        let Some(live) = &self.live else { return };
        let _ = live.app.set(app);
        let this = self.clone();
        tauri::async_runtime::spawn(async move { this.keep().await });
    }

    async fn keep(self: Arc<Self>) {
        let Some(mut settings) = self.app().map(|app| app.settings.watch()) else { return };
        loop {
            let before = settings.borrow_and_update().app.phone.clone();
            self.apply().await;
            let again = tokio::time::sleep(RECHECK);
            tokio::pin!(again);
            loop {
                tokio::select! {
                    changed = settings.changed() => {
                        // 设置随应用一同释放
                        if changed.is_err() {
                            return;
                        }
                        if settings.borrow_and_update().app.phone != before {
                            break;
                        }
                        // 语言改变后，说明也随之改变
                        self.publish();
                    }
                    () = &mut again => break,
                }
            }
        }
    }

    /// 停止监听，返回后才可退出
    pub fn stop(&self) {
        let Some(live) = &self.live else { return };
        live.stopped.store(true, Ordering::Release);
        let responder = {
            let mut inner = live.lock();
            (inner.server, inner.offering.server) = (None, None);
            inner.responder.take()
        };
        if let Some(responder) = responder {
            responder.stop();
        }
    }

    pub fn state(&self) -> watch::Receiver<Arc<PhoneState>> {
        self.state.watch()
    }

    #[cfg(test)]
    pub(super) fn attach(&self, app: &App) {
        let _ = self.live.as_ref().unwrap().app.set(app.downgrade());
    }

    pub(super) fn app(&self) -> Option<App> {
        self.live.as_ref()?.app.get()?.upgrade()
    }

    // ───────────── 开关 ─────────────

    /// 按设置启动、停止，或以新的端口、证书重新启动
    pub(super) async fn apply(self: &Arc<Self>) {
        let (Some(live), Some(app)) = (&self.live, self.app()) else { return };
        let _turn = live.turn.lock().await;
        if live.stopped.load(Ordering::Acquire) {
            return;
        }
        let wanted = app.settings.get().app.phone.clone();
        {
            let mut inner = live.lock();
            if inner.unsaved.is_some() {
                let _ = live.save(&mut inner);
            }
            let expired = inner.pairing.as_ref().is_some_and(|pairing| pairing.unattended && pairing.expires < now());
            if expired {
                inner.end_pairing();
            }
            let conflict = matches!(inner.trouble, Some(Trouble::Conflict(_)));
            let current = inner.certificate().and_then(|certificate| certificate.leaf(now())).map(|leaf| leaf.from);
            let same = inner.active.as_ref().is_some_and(|active| active.port == wanted.port) && inner.server.is_some() && current.is_some() && inner.leaf == current;
            // 重名时等用户关闭后再开启，不自行更换名称：已添加的手机都须重新添加
            if wanted.enabled && (same || conflict) {
                inner.active = Some(wanted);
                drop(inner);
                self.publish();
                self.look_at_firewall(&app);
                return;
            }
            if !wanted.enabled && conflict {
                inner.record.host = None;
                let _ = live.save(&mut inner);
            }
        }
        self.halt(None).await;
        if !wanted.enabled {
            return;
        }
        let prepared = {
            let mut inner = live.lock();
            (inner.status, inner.active) = (Some(ServiceStatus::Starting), Some(wanted.clone()));
            live.prepare(&mut inner)
        };
        self.publish();
        let (host, tls) = match prepared {
            Ok(prepared) => prepared,
            Err(text) => return self.halt(Some(Trouble::Other(text))).await,
        };
        let port = wanted.port as u16;
        let server = match Server::start(live.address, port, Some(tls), self.handler()).await {
            Ok(server) => server,
            Err(error) => return self.halt(Some(Trouble::of(&error))).await,
        };
        let responder = if live.address.is_loopback() {
            None
        } else {
            let this = Arc::downgrade(self);
            let name = host.clone();
            let conflict = move || {
                let Some(this) = this.upgrade() else { return };
                tauri::async_runtime::spawn(async move {
                    let Some(live) = &this.live else { return };
                    let _turn = live.turn.lock().await;
                    // 其间可能已关闭
                    if live.lock().server.is_some() {
                        this.halt(Some(Trouble::Conflict(name))).await;
                    }
                });
            };
            // 不能应答时，由系统服务应答的电脑仍可连接，因此照常提供
            Responder::start(&host, port, conflict).map_err(|error| log::warn!("mDNS: {error}")).ok()
        };
        {
            let mut inner = live.lock();
            // 其间应用已开始退出的，两者随即释放
            if live.stopped.load(Ordering::Acquire) {
                return;
            }
            (inner.server, inner.responder, inner.status) = (Some(server), responder, Some(ServiceStatus::Running));
        }
        self.publish();
        self.look_at_firewall(&app);
    }

    /// 停止服务，等端口放开；trouble 为原因，没有即为已关闭
    async fn halt(&self, trouble: Option<Trouble>) {
        let Some(live) = &self.live else { return };
        let (servers, _responder) = {
            let mut inner = live.lock();
            inner.pairing = None;
            inner.offering.turn += 1;
            inner.offering.status = None;
            inner.leaf = None;
            inner.active = inner.active.take().filter(|_| trouble.is_some());
            inner.status = Some(if trouble.is_some() { ServiceStatus::Failed } else { ServiceStatus::Off });
            inner.trouble = trouble;
            ([inner.server.take(), inner.offering.server.take()], inner.responder.take())
        };
        self.publish();
        for server in servers.into_iter().flatten() {
            server.stop().await;
        }
    }

    fn handler(self: &Arc<Self>) -> Handler {
        let phone = Arc::downgrade(self);
        Arc::new(move |request| {
            let phone = phone.upgrade();
            Box::pin(async move {
                match phone {
                    Some(phone) => phone.answer(request).await,
                    None => Response::problem(404, ""),
                }
            })
        })
    }

    /// 在后台询问系统，随后更新状态
    fn look_at_firewall(self: &Arc<Self>, app: &App) {
        let Some(live) = &self.live else { return };
        let Some(port) = live.lock().active.as_ref().map(|active| active.port as u16) else { return };
        let (this, host) = (self.clone(), app.system.host.clone());
        tokio::task::spawn_blocking(move || {
            let found = host.firewall([port, port + 1]);
            if let Some(live) = &this.live {
                live.lock().firewall = Some(found);
            }
            this.publish();
        });
    }

    /// 手机成功访问过，便不再提示防火墙。由本机自己打开的不算
    pub(super) fn reached(&self, peer: &str) {
        let Some(live) = &self.live else { return };
        if live.lock().reached || peer.parse::<Ipv4Addr>().is_ok_and(|peer| peer.is_loopback()) || if_addrs::get_if_addrs().is_ok_and(|own| own.iter().any(|own| own.ip().to_string() == peer)) {
            return;
        }
        live.lock().reached = true;
        self.publish();
    }

    // ───────────── 添加手机 ─────────────

    /// 开始添加手机。minutes 为口令的有效期，平时为 10；unattended 为由命令行发起，到期后自行结束
    pub fn pair(self: &Arc<Self>, minutes: u32, unattended: bool) -> Reply<()> {
        let Some(live) = &self.live else {
            self.state.change(|state| state.pairing = Some(crate::demo::phone_codes().pairing));
            return Ok(());
        };
        {
            let mut inner = live.lock();
            if inner.server.is_none() {
                return Err(ErrorInfo::new(ErrorCode::Disabled, t!("手机访问尚未开启")));
            }
            inner.added = None;
            inner.pairing = Some(Opening { token: vault::encode(&vault::random::<24>()), expires: now() + i64::from(minutes) * 60_000, unattended });
        }
        self.publish();
        if unattended { self.offer(true) } else { Ok(()) }
    }

    /// 结束添加，一并停止提供证书，并清除 `just_added`
    pub fn end_pairing(&self) {
        match &self.live {
            Some(live) => {
                let mut inner = live.lock();
                inner.end_pairing();
                inner.added = None;
            }
            None => {
                self.state.change(|state| {
                    (state.pairing, state.just_added) = (None, None);
                    state.offering = CertificateOffer { status: ServiceStatus::Off, problem: None, code: None };
                });
            }
        }
        self.publish();
    }

    /// 在下一个端口以不加密的网页提供根证书，或停止提供。只在添加手机期间开放；证书本身是公开的，但途中可能被调包，因此须核对指纹
    pub fn offer(self: &Arc<Self>, on: bool) -> Reply<()> {
        let Some(live) = &self.live else {
            self.state.change(|state| {
                let status = if on { ServiceStatus::Running } else { ServiceStatus::Off };
                state.offering = CertificateOffer { status, problem: None, code: on.then(|| crate::demo::phone_codes().certificate) };
            });
            return Ok(());
        };
        let (certificate, port, turn) = {
            let mut inner = live.lock();
            if !on {
                inner.stop_offering();
                drop(inner);
                self.publish();
                return Ok(());
            }
            if matches!(inner.offering.status, Some(Ok(_))) {
                return Ok(());
            }
            let (Some(certificate), Some(active), true) = (inner.certificate().cloned(), &inner.active, inner.server.is_some()) else {
                return Err(ErrorInfo::new(ErrorCode::Disabled, t!("手机访问尚未开启")));
            };
            let port = active.port as u16 + 1;
            inner.offering.turn += 1;
            inner.offering.status = Some(Ok(false));
            (certificate, port, inner.offering.turn)
        };
        self.publish();
        let (this, address, handler) = (self.clone(), live.address, self.certificate_handler(certificate));
        tauri::async_runtime::spawn(async move {
            let started = Server::start(address, port, None, handler).await;
            let Some(live) = &this.live else { return };
            let leftover = {
                let mut inner = live.lock();
                if inner.offering.turn != turn {
                    started.ok()
                } else {
                    match started {
                        Ok(server) => (inner.offering.server, inner.offering.status) = (Some(server), Some(Ok(true))),
                        Err(error) => inner.offering.status = Some(Err(Trouble::of(&error))),
                    }
                    None
                }
            };
            if let Some(server) = leftover {
                server.stop().await;
            }
            this.publish();
        });
        Ok(())
    }

    /// 根证书（DER）；尚无证书时为 `None`
    pub fn certificate(&self) -> Option<Vec<u8>> {
        self.live.as_ref()?.lock().certificate().map(|certificate| certificate.root.clone())
    }

    /// 名称至多 60 个字符，去掉两端的空白；空的不更改
    pub fn rename(&self, id: &str, name: &str) -> Reply<()> {
        let name: String = name.trim().chars().take(60).collect();
        if name.is_empty() {
            return Ok(());
        }
        let Some(live) = &self.live else {
            self.state.change(|state| state.devices.iter_mut().filter(|device| device.id == id).for_each(|device| device.name = name.clone()));
            return Ok(());
        };
        let saved = {
            let mut inner = live.lock();
            inner.record.device(id).ok_or_else(ErrorInfo::not_found)?.name = name;
            live.save(&mut inner)
        };
        self.publish();
        saved
    }

    /// 移除手机，其登录与订阅随即失效
    pub fn remove(&self, id: &str) -> Reply<()> {
        let Some(live) = &self.live else {
            self.state.change(|state| state.devices.retain(|device| device.id != id));
            return Ok(());
        };
        let saved = {
            let mut inner = live.lock();
            inner.record.device(id).ok_or_else(ErrorInfo::not_found)?;
            inner.record.devices.retain(|device| device.id != id);
            inner.record.logins.retain(|login| login.device != id);
            inner.added = inner.added.take().filter(|added| added != id);
            live.save(&mut inner)
        };
        self.publish();
        saved
    }

    /// 退出全部登录与推送
    pub fn sign_out(&self) -> Reply<()> {
        let Some(live) = &self.live else {
            self.state.change(|state| state.devices.iter_mut().for_each(|device| device.receives = false));
            return Ok(());
        };
        let saved = {
            let mut inner = live.lock();
            inner.record.logins.clear();
            inner.record.unsubscribe(|_| true);
            live.save(&mut inner)
        };
        self.publish();
        saved
    }

    /// Windows：请求管理员权限后，只为本程序放行专用网络。会等待用户作答
    pub fn open_firewall(&self) -> Reply<()> {
        let (Some(live), Some(app)) = (&self.live, self.app()) else {
            self.state.change(|state| state.firewall = FirewallState::Open);
            return Ok(());
        };
        let port = app.settings.get().app.phone.port as u16;
        let result = app.system.host.open_firewall([port, port + 1]);
        let found = app.system.host.firewall([port, port + 1]);
        live.lock().firewall = Some(found);
        self.publish();
        result.map_err(|text| ErrorInfo::new(ErrorCode::Denied, text))
    }

    // ───────────── 状态 ─────────────

    /// 由内部的情况得出给页面的状态，其中的说明用应用的语言，不随正在应答的手机。须在放开锁之后调用
    pub(super) fn publish(&self) {
        i18n::as_application(|| self.describe());
    }

    fn describe(&self) {
        let Some(live) = &self.live else { return };
        let inner = live.lock();
        let host = inner.record.host.clone().unwrap_or_default();
        let port = inner.active.as_ref().map(|active| active.port).or_else(|| self.app().map(|app| app.settings.get().app.phone.port)).unwrap_or(8443);
        let address = if host.is_empty() { String::new() } else { inner.address(port) };
        let device = |device: &Device| PhoneDevice { id: device.id.clone(), name: device.name.clone(), host: device.host.clone(), added: device.added, last_used: device.last_used, receives: !device.push.is_empty() };
        let (firewall, hint) = match &inner.firewall {
            _ if inner.reached => (FirewallState::Open, None),
            None | Some(Firewall::Unknown) => (FirewallState::Unknown, None),
            Some(Firewall::Open) => (FirewallState::Open, None),
            Some(Firewall::Blocked(hint)) => (FirewallState::Blocked, hint.clone()),
        };
        let offering = match &inner.offering.status {
            None => CertificateOffer { status: ServiceStatus::Off, problem: None, code: None },
            Some(Ok(false)) => CertificateOffer { status: ServiceStatus::Starting, problem: None, code: None },
            Some(Ok(true)) => CertificateOffer { status: ServiceStatus::Running, problem: None, code: code(&format!("http://{host}:{}", port + 1)) },
            Some(Err(trouble)) => CertificateOffer { status: ServiceStatus::Failed, problem: Some(t!("端口 {0}：{1}", port + 1, trouble.text())), code: None },
        };
        let state = PhoneState {
            status: inner.status.unwrap_or(ServiceStatus::Off),
            problem: inner.trouble.as_ref().map(Trouble::text),
            pairing: inner.pairing.as_ref().and_then(|pairing| Some(Pairing { code: code(&format!("{address}/#{}", pairing.token))?, expires: pairing.expires })),
            offering,
            certificate: inner.certificate().map(Certificate::info),
            devices: inner.record.devices.iter().map(device).collect(),
            just_added: inner.added.as_ref().and_then(|id| inner.record.devices.iter().find(|device| device.id == *id)).map(device),
            damaged: inner.damaged,
            unsaved: inner.unsaved.clone(),
            firewall,
            firewall_hint: hint,
            host,
            address,
        };
        // 持锁更新，使较早的内容不会盖过较新的
        self.state.set(state);
    }

    // ───────────── 通知 ─────────────

    fn forwards(&self) -> Option<(App, PhoneNotify)> {
        let app = self.app()?;
        let phone = app.settings.get().app.phone.clone();
        (phone.enabled && phone.notify != PhoneNotify::Off).then_some((app, phone.notify))
    }

    fn subscribers(&self) -> Vec<Subscription> {
        let Some(live) = &self.live else { return vec![] };
        let inner = live.lock();
        inner.record.devices.iter().filter(|device| Some(&device.host) == inner.record.host.as_ref()).flat_map(|device| device.push.clone()).collect()
    }

    /// 本机的推送公钥
    pub(super) fn push_key(&self) -> Option<String> {
        let live = self.live.as_ref()?;
        let (key, made) = {
            let mut inner = live.lock();
            let made = inner.identity(live)?;
            (inner.identity.as_ref()?.public_key(), made)
        };
        if made {
            self.publish();
        }
        Some(key)
    }

    /// 送达推送服务时为 `None`，否则为原因。推送服务繁忙或无法连接时再试；其间已移除手机、已关闭，或已有同类的新通知时，不再发送
    pub(super) async fn deliver(&self, message: PushMessage, phone: Subscription, attempts: u32) -> Option<String> {
        /// 须等待更久才可重试的，放弃
        const LONGEST: f64 = 300.0;
        let live = self.live.as_ref()?;
        let kind = format!("{} {}", phone.endpoint, message.tag);
        let (request, id) = {
            let mut inner = live.lock();
            inner.sent += 1;
            let id = inner.sent;
            inner.latest.insert(kind.clone(), id);
            let address = inner.address(inner.active.as_ref().map_or(8443, |active| active.port));
            let made = inner.identity(live);
            let request = match (made, inner.identity.as_mut()) {
                (Some(_), Some(identity)) => push::request(&message, &phone, &address, identity, now() / 1000),
                _ => Err(t!("通知无法加密")),
            };
            (request, id)
        };
        let mut problem = String::new();
        match request {
            Err(text) => problem = text,
            Ok(request) => {
                let (transport, pause) = (held(&live.transport).clone(), held(&live.pause).clone());
                for attempt in 1..=attempts {
                    let mut wait: f64 = if attempt == 1 { 2.0 } else { 10.0 };
                    match transport(request.clone()).await {
                        Ok(reply) if (200..300).contains(&reply.status) => {
                            live.lock().finish(&kind, id);
                            return None;
                        }
                        Ok(reply) if [404, 410].contains(&reply.status) => {
                            let mut inner = live.lock();
                            inner.record.unsubscribe(|item| item.endpoint == phone.endpoint);
                            let _ = live.save(&mut inner);
                            problem = t!("此手机的订阅已失效，请重新开启通知");
                            break;
                        }
                        Ok(reply) => {
                            problem = push::refusal(&reply);
                            if reply.status != 429 && reply.status < 500 {
                                break;
                            }
                            if let Some(given) = reply.headers.get("retry-after").and_then(|given| push::delay(given, now() / 1000)) {
                                wait = wait.max(given);
                            }
                        }
                        Err(text) => problem = t!("无法连接推送服务：{0}", text),
                    }
                    if attempt == attempts || wait > LONGEST {
                        break;
                    }
                    pause(wait).await;
                    let superseded = live.lock().latest.get(&kind) != Some(&id);
                    if superseded || self.forwards().is_none() || !self.subscribers().iter().any(|item| item.endpoint == phone.endpoint) {
                        break;
                    }
                }
            }
        }
        live.lock().finish(&kind, id);
        self.publish();
        log::warn!("推送未送达：{problem}"); // 不译
        Some(problem)
    }
}

impl Relay for Phone {
    fn reaches(&self) -> bool {
        let Some((app, notify)) = self.forwards() else { return false };
        !self.subscribers().is_empty() && (notify == PhoneNotify::Always || app.system.host.away())
    }

    /// 发给每部已订阅的手机。一部失败时不影响其他手机与电脑上的通知
    fn send(&self, message: PushMessage) {
        let Some(this) = self.live.as_ref().and_then(|live| live.this.upgrade()).filter(|_| self.reaches()) else { return };
        for phone in self.subscribers() {
            let (this, message) = (this.clone(), message.clone());
            tauri::async_runtime::spawn(async move { this.deliver(message, phone, 3).await });
        }
    }
}

pub(super) fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Live {
    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        held(&self.inner)
    }

    /// 写入失败时更改在本次运行中仍有效，并记下原因：移除手机等更改在重新启动后会失效
    pub fn save(&self, inner: &mut Inner) -> Reply<()> {
        let result = inner.record.save(&self.path);
        inner.unsaved = result.as_ref().err().map(ToString::to_string);
        result.map_err(Into::into)
    }

    /// 首次开启时生成名称与证书；证书全部到期后重新签发
    fn prepare(&self, inner: &mut Inner) -> Result<(String, Arc<rustls::ServerConfig>), String> {
        let (host, at) = (inner.record.host.clone(), now());
        if host.is_none() || inner.certificate().and_then(|certificate| certificate.leaf(at)).is_none() {
            let host = inner.record.host.get_or_insert_with(mdns::new_host).clone();
            let certificate = Certificate::issue(&host, at)?;
            inner.record.certificates.insert(host, certificate);
            let _ = self.save(inner);
        }
        let (Some(host), Some(certificate)) = (&inner.record.host, inner.certificate()) else { return Err(t!("证书无法载入")) };
        let leaf = certificate.leaf(at).ok_or_else(|| t!("证书已到期"))?;
        let (tls, from) = (certificate.tls(leaf)?, leaf.from);
        let host = host.clone();
        inner.leaf = Some(from);
        Ok((host, tls))
    }
}

impl Inner {
    pub fn certificate(&self) -> Option<&Certificate> {
        self.record.certificates.get(self.record.host.as_ref()?)
    }

    /// 正在使用的地址中的主机名与端口
    pub fn authority(&self, port: i32) -> String {
        let host = self.record.host.as_deref().unwrap_or("localhost");
        if port == 443 { host.into() } else { format!("{host}:{port}") }
    }

    pub fn address(&self, port: i32) -> String {
        format!("https://{}", self.authority(port))
    }

    pub fn port(&self) -> i32 {
        self.active.as_ref().map_or(8443, |active| active.port)
    }

    /// 结束添加，停止提供证书；`just_added` 仍保留，供在本机确认
    pub fn end_pairing(&mut self) {
        self.pairing = None;
        self.stop_offering();
    }

    fn stop_offering(&mut self) {
        self.offering.turn += 1;
        (self.offering.status, self.offering.server) = (None, None);
    }

    /// 取得签名的密钥，返回是否为新生成的
    fn identity(&mut self, live: &Live) -> Option<bool> {
        if self.identity.is_some() {
            return Some(false);
        }
        self.identity = self.record.vapid.clone().and_then(Identity::open);
        if self.identity.is_some() {
            return Some(false);
        }
        let made = Identity::generate()?;
        self.record.vapid = Some(made.secret.clone());
        self.identity = Some(made);
        // 订阅与密钥绑定，原有的不再有效；手机下次打开页面时重新订阅
        self.record.unsubscribe(|_| true);
        let _ = live.save(self);
        Some(true)
    }

    fn finish(&mut self, kind: &str, id: u64) {
        if self.latest.get(kind) == Some(&id) {
            self.latest.remove(kind);
        }
    }
}

/// 二维码：以格为单位的 SVG 路径，每行相连的深色格合为一段；四周各留一格
fn code(text: &str) -> Option<QrCode> {
    let code = qrcode::QrCode::new(text).ok()?;
    let (width, colors) = (code.width(), code.to_colors());
    let mut path = String::new();
    for (y, row) in colors.chunks(width).enumerate() {
        let mut x = 0;
        while x < width {
            let run = row[x..].iter().take_while(|color| **color == qrcode::Color::Dark).count();
            if run > 0 {
                path += &format!("M{} {}h{run}v1H{}z", x + 1, y + 1, x + 1);
            }
            x += run.max(1);
        }
    }
    Some(QrCode { text: text.into(), path, size: width as u32 + 2 })
}

/// 添加成功后通知，以便发现并非本人所为的；免打扰时段内也不例外
pub(super) fn announce(app: &App, name: &str) {
    i18n::as_application(|| {
        let body = if app.settings.get().app.phone.can_change {
            t!("它可以查看会话、性能与用量，并修改设置。如非本人操作，请在“设置 › 手机访问”中移除。")
        } else {
            t!("它可以查看会话、性能与用量。如非本人操作，请在“设置 › 手机访问”中移除。")
        };
        app.alerts.plain("phone", t!("已添加手机：{0}", name), body, true);
    });
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Authenticator, Rig};
    use super::*;

    /// 重名时停止服务，等用户关闭后再开启才换用新的名称，不自行使已添加的手机失效
    #[tokio::test]
    async fn a_taken_name_waits_for_the_user() {
        let rig = Rig::new().await;
        rig.finish(&rig.token(), &Authenticator::new()).await;
        let before = rig.state();
        rig.phone.halt(Some(Trouble::Conflict(before.host.clone()))).await;
        for _ in 0..2 {
            let state = rig.state();
            assert!(state.status == ServiceStatus::Failed && state.problem.as_ref().unwrap().contains(&before.host) && state.host == before.host);
            assert!(tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, rig.port)).await.is_err());
            // 每分钟的核对不改变现状
            rig.phone.apply().await;
        }
        for on in [false, true] {
            rig.set(|settings| settings.phone.enabled = on);
            rig.phone.apply().await;
        }
        let after = rig.state();
        assert!(after.status == ServiceStatus::Running && after.problem.is_none() && after.host != before.host && after.certificate != before.certificate);
        assert_eq!(after.devices[0].host, before.host, "原有的手机仍列出，标明登记时的名称");
        assert_eq!(rig.get("/api/me", None).await.body["hasDevices"], false);
    }

    /// 原因以类别保存，切换语言后重新写出；手机的语言不影响电脑上的说明
    #[tokio::test]
    async fn reasons_follow_the_language_of_the_computer() {
        let rig = Rig::new().await;
        rig.phone.halt(Some(Trouble::InUse)).await;
        i18n::with(Language::English, || rig.phone.publish());
        assert_eq!(rig.state().problem.as_deref(), Some("端口已被其他程序占用"));
        assert_eq!(i18n::with(Language::English, || Trouble::InUse.text()), "The port is in use by another program");
    }

    #[test]
    fn codes_are_drawn_as_paths() {
        let code = code("http://sessions-4f2a.local:8444").unwrap();
        // 版本 3 为 29 格，另加四周各一格；左上角的定位图形由 (1, 1) 起，首行七格
        assert!(code.size == 31 && code.path.starts_with("M1 1h7v1H1z") && !code.path.contains("h0"));
        let dark: usize = code.path.split('h').skip(1).map(|part| part.split('v').next().unwrap().parse::<usize>().unwrap()).sum();
        assert!((29 * 29 * 2 / 5..29 * 29 * 3 / 5).contains(&dark), "{dark}");
        assert!(super::code(&"x".repeat(4000)).is_none());
    }

    /// 手机访问过，便知道没有被阻止；本机自己打开的不算
    #[tokio::test]
    async fn a_visit_shows_the_way_is_open() {
        let rig = Rig::new().await;
        let live = rig.phone.live.as_ref().unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        live.lock().firewall = Some(Firewall::Blocked(Some("sudo ufw allow 8443/tcp".into())));
        rig.phone.reached("127.0.0.1");
        rig.phone.publish();
        assert_eq!((rig.state().firewall, rig.state().firewall_hint.as_deref()), (FirewallState::Blocked, Some("sudo ufw allow 8443/tcp")));
        rig.phone.reached("192.168.77.8");
        assert_eq!((rig.state().firewall, rig.state().firewall_hint.as_deref()), (FirewallState::Open, None));
    }
}
