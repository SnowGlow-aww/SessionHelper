//! 面向局域网的小型 HTTP/1.1 服务：`hyper` 的 http1 加 `tokio-rustls`，各项限制与原版 `WebServer.swift` 相同。
//!
//! 只接受来自私有地址的连接；请求的大小、连接的数量与闲置时间都有上限。

use crate::t;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{HeaderValue, CONNECTION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, TRANSFER_ENCODING};
use hyper::service::service_fn;
use hyper::{Method, Version};
use hyper_util::rt::TokioIo;
use serde_json::json;
use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{ready, Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::{sleep_until, timeout, Instant};
use tokio_rustls::TlsAcceptor;

/// 浏览器打开页面约用六条连接，取主屏幕图标时另开一组；同一部手机还可能同时开着几个页面
const MAXIMUM_LINKS: usize = 72;
const MAXIMUM_PER_PEER: usize = 24;
const MAXIMUM_HEADER: usize = 16 << 10;
const MAXIMUM_BODY: usize = 64 << 10;
const MAXIMUM_LINES: usize = 80;
/// 建立连接后，须在此时限内发来首个字节
const FIRST: Duration = Duration::from_secs(10);
/// 处理一个请求的时限
const PATIENCE: Duration = Duration::from_secs(30);
/// 一个请求自首个字节至到齐的时限，也是两次请求之间与发送应答的时限
const IDLE: Duration = Duration::from_secs(40);
/// 每个地址每秒至多约四十次请求，可短时超出。手机正常使用远低于此
const BUDGET: f64 = 160.0;
const REFILL: f64 = 40.0;

/// 已核对过的请求。首部的名称一律小写；重复的首部以逗号相连，长度与主机名重复的已在此前拒绝
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub method: String,
    /// 已解码
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    /// 对方的地址，不含端口
    pub peer: String,
}

impl Request {
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.headers.get("cookie")?.split(';').filter_map(|part| part.split_once('=')).find(|(key, _)| key.trim() == name).map(|(_, value)| value.trim())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    /// Content-Type，文字类的由服务补上 charset
    pub kind: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(kind: &str, headers: &[(&str, &str)], body: impl Into<Vec<u8>>) -> Self {
        Response { status: 200, kind: kind.into(), headers: headers.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect(), body: body.into() }
    }

    pub fn json(value: &serde_json::Value) -> Self {
        Self::new("application/json", &[("Cache-Control", "no-store")], value.to_string())
    }

    pub fn problem(status: u16, text: impl Into<String>) -> Self {
        Response { status, ..Self::json(&json!({ "error": text.into() })) }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

pub type Handler = Arc<dyn Fn(Request) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync>;

/// 正在监听的服务，丢弃即停止；随即要以同一端口重新开始的，先以 [`Server::stop`] 等它放开端口
pub struct Server {
    shared: Arc<Shared>,
    listening: JoinHandle<()>,
}

impl Server {
    /// tls 为 `None` 时不加密，只用于下载证书；address 平时为 `0.0.0.0`，测试为 `127.0.0.1`。端口被占用等为错误。须在 tokio 运行时中调用
    pub async fn start(address: Ipv4Addr, port: u16, tls: Option<Arc<rustls::ServerConfig>>, handler: Handler) -> std::io::Result<Self> {
        let listener = TcpListener::bind((address, port)).await?;
        let shared = Arc::new(Shared { handler, tls: tls.map(TlsAcceptor::from), links: Mutex::default(), budgets: Mutex::default(), next: AtomicU64::new(0), stopped: AtomicBool::new(false) });
        let listening = tokio::spawn(listen(listener, shared.clone()));
        Ok(Server { shared, listening })
    }

    pub async fn stop(mut self) {
        self.shared.close();
        self.listening.abort();
        // 任务结束时监听的端口才放开
        let _ = (&mut self.listening).await;
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.close();
        self.listening.abort();
    }
}

async fn listen(listener: TcpListener, shared: Arc<Shared>) {
    loop {
        match listener.accept().await {
            Ok((stream, from)) => shared.accept(stream, from),
            // 多为打开的文件过多，稍候再试
            Err(error) => {
                log::warn!("{error}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

/// 本机与私有网段（RFC 1918、链路本地）
pub fn is_local(address: Ipv4Addr) -> bool {
    address.is_private() || address.is_loopback() || address.is_link_local()
}

struct Shared {
    handler: Handler,
    tls: Option<TlsAcceptor>,
    links: Mutex<HashMap<u64, Arc<Link>>>,
    /// 各地址尚可使用的次数，随时间恢复
    budgets: Mutex<HashMap<Ipv4Addr, (f64, Instant)>>,
    next: AtomicU64,
    stopped: AtomicBool,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn close(&self) {
        self.stopped.store(true, Ordering::Release);
        held(&self.links).drain().for_each(|(_, link)| link.closing.notify_one());
    }

    fn accept(self: &Arc<Self>, stream: TcpStream, from: SocketAddr) {
        let SocketAddr::V4(from) = from else { return };
        let peer = *from.ip();
        let mut links = held(&self.links);
        if self.stopped.load(Ordering::Acquire) || !is_local(peer) || !self.spend(4.0, peer) {
            return;
        }
        // 同一地址的连接已满时，让出其中空闲最久的一条；浏览器会按需重新连接
        if links.values().filter(|link| link.peer == peer).count() >= MAXIMUM_PER_PEER {
            let idle = links.iter().filter(|(_, link)| link.peer == peer && !link.is_working()).min_by_key(|(_, link)| link.quiet_since());
            let Some(id) = idle.map(|(id, _)| *id) else { return };
            if let Some(link) = links.remove(&id) {
                link.closing.notify_one();
            }
        }
        // 已满时让出占用最多的地址中空闲最久的一条，不使他人以空连接挡住新来的手机
        if links.len() >= MAXIMUM_LINKS {
            let mut counts: HashMap<Ipv4Addr, usize> = HashMap::new();
            links.values().for_each(|link| *counts.entry(link.peer).or_default() += 1);
            let idle = links.iter().filter(|(_, link)| !link.is_working()).max_by_key(|(_, link)| (counts[&link.peer], std::cmp::Reverse(link.quiet_since())));
            let Some(id) = idle.map(|(id, _)| *id) else { return };
            if let Some(link) = links.remove(&id) {
                link.closing.notify_one();
            }
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        let link = Arc::new(Link { peer, state: Mutex::new(Timing { phase: Phase::Quiet, since: now, deadline: now + FIRST }), closing: Notify::new() });
        links.insert(id, link.clone());
        drop(links);
        let shared = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = shared.serve(stream, &link) => {}
                () = link.expired() => {}
                () = link.closing.notified() => {}
            }
            held(&shared.links).remove(&id);
        });
    }

    fn spend(&self, cost: f64, peer: Ipv4Addr) -> bool {
        let now = Instant::now();
        let mut budgets = held(&self.budgets);
        if budgets.len() > 256 {
            budgets.retain(|_, (_, at)| now.duration_since(*at).as_secs_f64() < BUDGET / REFILL);
        }
        let (left, at) = budgets.get(&peer).copied().unwrap_or((BUDGET, now));
        let left = (left + now.duration_since(at).as_secs_f64() * REFILL).min(BUDGET);
        budgets.insert(peer, ((left - cost).max(0.0), now));
        left >= cost
    }

    async fn serve(self: &Arc<Self>, stream: TcpStream, link: &Arc<Link>) {
        let _ = stream.set_nodelay(true);
        match &self.tls {
            Some(tls) => {
                // 握手也在首个字节的时限之内
                if let Ok(stream) = tls.accept(stream).await {
                    self.converse(stream, link).await;
                }
            }
            None => self.converse(stream, link).await,
        }
    }

    async fn converse(self: &Arc<Self>, stream: impl AsyncRead + AsyncWrite + Unpin, link: &Arc<Link>) {
        let answer = service_fn(|request| async {
            let head = request.method() == Method::HEAD;
            let (response, keep) = self.answer(request, link).await;
            link.enter(Phase::Quiet, IDLE);
            Ok::<_, Infallible>(finish(response, keep, head))
        });
        let mut server = hyper::server::conn::http1::Builder::new();
        // 时限由 Link 统一掌握
        server.header_read_timeout(None).auto_date_header(false).max_headers(MAXIMUM_LINES).max_header_size(MAXIMUM_HEADER).max_buf_size(MAXIMUM_HEADER);
        // 对方断开、请求无效等均为正常情形，后者已由 hyper 作答
        let _ = server.serve_connection(TokioIo::new(Watched { stream, link: link.clone(), wrote: false }), answer).await;
    }

    /// 应答，以及此后是否保持连接
    async fn answer(&self, request: hyper::Request<Incoming>, link: &Link) -> (Response, bool) {
        let request = match receive(request, link.peer).await {
            Ok(request) => request,
            Err((status, text)) => return (Response::problem(status, text), false),
        };
        if !self.spend(1.0, link.peer) {
            return (Response::problem(429, t!("请求过于频繁")), false);
        }
        link.enter(Phase::Working, PATIENCE + Duration::from_secs(5));
        match timeout(PATIENCE, (self.handler)(request)).await {
            Ok(response) => (response, true),
            Err(_) => (Response::problem(503, t!("处理超时")), false),
        }
    }
}

/// 核对并收齐一个请求。含义不明的一律拒绝
async fn receive(request: hyper::Request<Incoming>, peer: Ipv4Addr) -> Result<Request, (u16, String)> {
    let invalid = || (400, t!("请求无效"));
    let (head, body) = request.into_parts();
    let known = [Method::GET, Method::HEAD, Method::POST].contains(&head.method) && [Version::HTTP_10, Version::HTTP_11].contains(&head.version);
    // 只接受以 / 开头的路径，不接受完整的网址
    if !known || head.uri.authority().is_some() || head.uri.scheme().is_some() || !head.uri.path().starts_with('/') {
        return Err(invalid());
    }
    let repeated = |name| head.headers.get_all(name).iter().nth(1).is_some();
    if repeated(HOST) || repeated(CONTENT_LENGTH) {
        return Err(invalid());
    }
    if head.headers.contains_key(TRANSFER_ENCODING) {
        return Err((411, t!("不支持分块传输")));
    }
    let mut headers: HashMap<String, String> = HashMap::new();
    for (name, value) in &head.headers {
        let value = std::str::from_utf8(value.as_bytes()).map_err(|_| invalid())?.trim();
        let separator = if name == COOKIE { "; " } else { ", " };
        headers.entry(name.as_str().into()).and_modify(|all| *all = format!("{all}{separator}{value}")).or_insert_with(|| value.into());
    }
    // hyper 已核对过长度的写法
    if headers.get("content-length").and_then(|length| length.parse::<u64>().ok()).is_some_and(|length| length > MAXIMUM_BODY as u64) {
        return Err((413, t!("请求过大")));
    }
    let query = head.uri.query().unwrap_or_default().split('&').filter(|part| !part.is_empty()).map(|part| {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        Some((decode(name)?, decode(value)?))
    });
    let mut parameters = HashMap::new();
    for pair in query {
        let (name, value) = pair.ok_or_else(invalid)?;
        parameters.entry(name).or_insert(value);
    }
    let path = decode(head.uri.path()).ok_or_else(invalid)?;
    let body = Limited::new(body, MAXIMUM_BODY).collect().await.map_err(|_| invalid())?.to_bytes().to_vec();
    Ok(Request { method: head.method.as_str().into(), path, query: parameters, headers, body, peer: peer.to_string() })
}

/// 还原 %XX；无效或不是 UTF-8 时为 `None`
fn decode(text: &str) -> Option<String> {
    let (mut out, mut rest) = (Vec::with_capacity(text.len()), text.as_bytes());
    while let Some((first, after)) = rest.split_first() {
        rest = after;
        out.push(if *first == b'%' {
            let (pair, after) = rest.split_at_checked(2)?;
            rest = after;
            let digit = |byte: u8| char::from(byte).to_digit(16);
            (digit(pair[0])? * 16 + digit(pair[1])?) as u8
        } else {
            *first
        });
    }
    String::from_utf8(out).ok()
}

fn finish(response: Response, keep: bool, head: bool) -> hyper::Response<Full<Bytes>> {
    let text = response.kind.starts_with("text/") || response.kind.ends_with("json") || response.kind.ends_with("javascript");
    let kind = if text { response.kind + "; charset=utf-8" } else { response.kind };
    let length = response.body.len();
    let mut result = hyper::Response::new(Full::new(if head { Bytes::new() } else { response.body.into() }));
    *result.status_mut() = hyper::StatusCode::from_u16(response.status).unwrap_or(hyper::StatusCode::INTERNAL_SERVER_ERROR);
    let headers = result.headers_mut();
    let own = [("content-type".into(), kind), ("x-content-type-options".into(), "nosniff".into()), ("referrer-policy".into(), "no-referrer".into())];
    for (name, value) in response.headers.into_iter().chain(own) {
        if let (Ok(name), Ok(value)) = (hyper::header::HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(&value)) {
            headers.insert(name, value);
        }
    }
    debug_assert!(headers.contains_key(CONTENT_TYPE));
    headers.insert(CONTENT_LENGTH, length.into());
    if !keep {
        headers.insert(CONNECTION, HeaderValue::from_static("close"));
    }
    result
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// 等待下一个请求，或正在发送应答
    Quiet,
    /// 已收到一个请求的开头，尚未到齐
    Receiving,
    Working,
}

struct Timing {
    phase: Phase,
    /// 最近一次收发的时刻
    since: Instant,
    deadline: Instant,
}

/// 一条连接
struct Link {
    peer: Ipv4Addr,
    state: Mutex<Timing>,
    closing: Notify,
}

impl Link {
    fn is_working(&self) -> bool {
        held(&self.state).phase == Phase::Working
    }

    fn quiet_since(&self) -> Instant {
        held(&self.state).since
    }

    fn enter(&self, phase: Phase, limit: Duration) {
        let now = Instant::now();
        *held(&self.state) = Timing { phase, since: now, deadline: now + limit };
    }

    /// 自收到第一个字节起，整个请求须在时限内到齐；此后逐字节拖延不能延长时限
    fn received(&self) {
        if held(&self.state).phase == Phase::Quiet {
            self.enter(Phase::Receiving, IDLE);
        }
    }

    /// 应答已全部发出，重新计时
    fn sent(&self) {
        if held(&self.state).phase == Phase::Quiet {
            self.enter(Phase::Quiet, IDLE);
        }
    }

    async fn expired(&self) {
        loop {
            let deadline = held(&self.state).deadline;
            if deadline <= Instant::now() {
                return;
            }
            sleep_until(deadline).await;
        }
    }
}

/// 由收发得知连接的进展
struct Watched<S> {
    stream: S,
    link: Arc<Link>,
    /// 上次全部发出之后又写入了内容
    wrote: bool,
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buffer: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let before = buffer.filled().len();
        ready!(Pin::new(&mut self.stream).poll_read(cx, buffer))?;
        if buffer.filled().len() > before {
            self.link.received();
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
        self.wrote = true;
        Pin::new(&mut self.stream).poll_write(cx, data)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        ready!(Pin::new(&mut self.stream).poll_flush(cx))?;
        if std::mem::take(&mut self.wrote) {
            self.link.sent();
        }
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
pub mod tests;
