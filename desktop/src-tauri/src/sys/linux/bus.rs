//! D-Bus。各项查询与信号都在自己的一条线程上进行：调用方可能是主线程，也可能在 Tauri 的异步任务之中，两处都不能直接等待异步的结果。

use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::sync::{mpsc, LazyLock};
use std::time::Duration;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::OnceCell;
use zbus::export::futures_core::Stream;
use zbus::zvariant::{DynamicDeserialize, DynamicType};
use zbus::{Connection, Message, MessageStream};

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| Builder::new_multi_thread().worker_threads(1).thread_name("dbus").enable_all().build().expect("dbus"));
static SESSION: OnceCell<Connection> = OnceCell::const_new();
static SYSTEM: OnceCell<Connection> = OnceCell::const_new();

/// 应答的时限。服务没有应答时按没有此项服务处理
const LIMIT: Duration = Duration::from_millis(1500);

/// 会话总线；没有时（例如没有桌面环境）为 `None`，下次再试
pub async fn session() -> Option<Connection> {
    SESSION.get_or_try_init(Connection::session).await.ok().cloned()
}

pub async fn system() -> Option<Connection> {
    SYSTEM.get_or_try_init(Connection::system).await.ok().cloned()
}

pub fn spawn(work: impl Future<Output = ()> + Send + 'static) {
    RUNTIME.spawn(work);
}

/// 在该线程上执行并等待结果，超过时限为 `None`。不得在 [`spawn`] 的任务中调用
pub fn ask<T: Send + 'static>(work: impl Future<Output = Option<T>> + Send + 'static) -> Option<T> {
    let (sender, receiver) = mpsc::sync_channel(1);
    RUNTIME.spawn(async move {
        let _ = sender.send(tokio::time::timeout(LIMIT, work).await.ok().flatten());
    });
    receiver.recv_timeout(LIMIT + Duration::from_millis(500)).ok().flatten()
}

/// 一项服务：名称、路径与接口
#[derive(Clone, Copy)]
pub struct Service(pub &'static str, pub &'static str, pub &'static str);

const BUS: Service = Service("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus");

impl Service {
    /// 应答的内容；没有此项服务、内容不符或超时为 `None`
    pub async fn call<T>(self, connection: &Connection, method: &str, body: &(impl serde::Serialize + DynamicType)) -> Option<T>
    where
        T: for<'d> DynamicDeserialize<'d>,
    {
        let request = connection.call_method(Some(self.0), self.1, Some(self.2), method, body);
        match tokio::time::timeout(LIMIT, request).await {
            Ok(Ok(reply)) => reply.body().deserialize().ok(),
            Ok(Err(error)) => {
                log::debug!("{} {method}: {error}", self.0);
                None
            }
            Err(_) => None,
        }
    }

    /// 正在运行。先行核对，以免因询问而启动一项服务
    pub async fn running(self, connection: &Connection) -> bool {
        BUS.call(connection, "NameHasOwner", &(self.0,)).await.unwrap_or(false)
    }

    /// 正在运行，或可由总线启动
    pub async fn available(self, connection: &Connection) -> bool {
        self.running(connection).await || BUS.call::<Vec<String>>(connection, "ListActivatableNames", &()).await.is_some_and(|names| names.iter().any(|name| name == self.0))
    }
}

pub struct Signals(MessageStream);

impl Signals {
    /// rule 的写法见 D-Bus 规范的 Match Rules。总线据其中的 sender 筛选，因此其他程序不能冒充
    pub async fn listen(connection: &Connection, rule: &str) -> Option<Self> {
        MessageStream::for_match_rule(rule, connection, Some(64)).await.map_err(|error| log::warn!("{rule}: {error}")).ok().map(Signals)
    }

    /// 某项服务的启动与退出
    pub async fn owner_of(connection: &Connection, name: &str) -> Option<Self> {
        Self::listen(connection, &format!("type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{name}'")).await
    }

    /// 下一个信号；总线断开后为 `None`
    pub async fn next(&mut self) -> Option<Message> {
        loop {
            match poll_fn(|context| Pin::new(&mut self.0).poll_next(context)).await? {
                Ok(message) => return Some(message),
                Err(error) => log::debug!("{error}"),
            }
        }
    }
}
