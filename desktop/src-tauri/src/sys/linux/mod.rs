//! Linux 的系统层，见 DESIGN.md 第 8 节。
//!
//! 不依赖系统的部分（`parse`、`proc`、`gpu`、`pressure`、`desktop`、`x11`、`draw`）在 `tests/linux/main.rs` 中测试，可在任何系统上运行；
//! 其余由 `tests/linux/mod.rs` 以真实的进程测试。

pub mod activation;
mod bus;
pub mod control;
pub mod desktop;
pub mod draw;
pub mod gpu;
pub mod guard;
pub mod host;
pub mod layer;
mod notify;
mod nvidia;
pub mod parse;
pub mod pressure;
pub mod proc;
pub mod tray;
pub mod x11;

use super::{Ending, ShellEvent, System};
use rustix::time::{clock_gettime, ClockId};
use std::collections::HashSet;
use std::io::Read;
use std::os::fd::IntoRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use zbus::zvariant::OwnedFd;

/// 只建立对象；托盘以 `ksni` 直接实现，首次更新内容时出现。
pub fn connect(app: &tauri::AppHandle, events: UnboundedSender<ShellEvent>) -> System {
    let app = app.clone();
    on_signals(events.clone(), move || app.exit(0));
    on_shutdown(events.clone());
    system(events)
}

/// 不含窗口的各部分，不需要 Tauri；测试由此取得真实的系统
pub fn system(events: UnboundedSender<ShellEvent>) -> System {
    let processes = Arc::new(processes());
    System {
        control: Arc::new(control::Controls::new(processes.clone())),
        processes,
        host: Arc::new(host::Machine::new(events.clone())),
        tray: Arc::new(tray::Icons::new(events.clone())),
        notifications: Arc::new(notify::Notifier::new(events)),
    }
}

/// 本机的 `/proc`
pub fn processes() -> proc::Proc {
    proc::Proc::new(PathBuf::from("/proc"), outside())
}

pub fn outside() -> proc::Outside {
    let namespace = std::fs::read_link("/proc/self/ns/pid").ok();
    proc::Outside {
        user: rustix::process::geteuid().as_raw(),
        own: std::process::id(),
        boot: Box::new(|| {
            let milliseconds = |id| {
                let time = clock_gettime(id);
                time.tv_sec * 1000 + time.tv_nsec / 1_000_000
            };
            milliseconds(ClockId::Realtime) - milliseconds(ClockId::Boottime)
        }),
        domain: machine_id().zip(namespace).map(|(machine, namespace)| format!("linux:{machine}:{}", namespace.display())),
        counters: Box::new(counts),
        displays: Box::new(displays),
        nvidia: Some(Box::new(nvidia::Driver::default())),
    }
}

/// 与桌面的显示服务相连的套接字，即各图形程序所持的一端
fn displays() -> Option<HashSet<u64>> {
    let variable = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let runtime = variable("XDG_RUNTIME_DIR").unwrap_or_else(|| format!("/run/user/{}", rustix::process::geteuid().as_raw()));
    let (wayland, screen) = (variable("WAYLAND_DISPLAY"), variable("DISPLAY").and_then(|name| x11::display(&name)));
    connected(|name| parse::is_display(name, &runtime, wayland.as_deref(), screen))
}

/// 连接到所选名称的 UNIX 套接字的各套接字，由内核一次列出。内核没有 `unix_diag` 模块时为 `None`
pub fn connected(wanted: impl Fn(&[u8]) -> bool) -> Option<HashSet<u64>> {
    use rustix::net::{self, sockopt};
    let socket = net::socket_with(net::AddressFamily::NETLINK, net::SocketType::DGRAM, net::SocketFlags::CLOEXEC, Some(net::netlink::SOCK_DIAG)).ok()?;
    sockopt::set_socket_timeout(&socket, sockopt::Timeout::Recv, Some(Duration::from_secs(1))).ok()?;
    net::send(&socket, &parse::ask_sockets(), net::SendFlags::empty()).ok()?;
    let (mut buffer, mut found) = (vec![0u8; 64 << 10], Vec::new());
    loop {
        let (length, _) = net::recv(&socket, &mut buffer[..], net::RecvFlags::empty()).ok()?;
        if !parse::sockets(buffer.get(..length).filter(|data| !data.is_empty())?, &wanted, &mut found)? {
            return Some(found.into_iter().collect());
        }
    }
}

/// 安装系统时生成的标识；个别系统只有 D-Bus 的一份，两者内容相同
pub fn machine_id() -> Option<String> {
    let read = |path| Some(std::fs::read_to_string(path).ok()?.trim().to_string()).filter(|id| !id.is_empty());
    read("/etc/machine-id").or_else(|| read("/var/lib/dbus/machine-id"))
}

/// 显卡的驱动是否写出各进程的占用：打开一次显卡，看自己的 fdinfo。没有任何进程打开着显卡时才需要如此
fn counts() -> bool {
    let cards = std::fs::read_dir("/dev/dri").into_iter().flatten().flatten().map(|card| card.path()).filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("renderD")));
    cards.into_iter().any(|path| {
        let Ok(file) = std::fs::File::open(path) else { return false };
        let info = Path::new("/proc/self/fdinfo").join(std::os::fd::AsRawFd::as_raw_fd(&file).to_string());
        std::fs::read_to_string(info).is_ok_and(|text| gpu::client(&text).is_some())
    })
}

/// 托盘的提示与通知的正文可含标记，因此须转义
pub fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

extern "C" {
    /// 标准库已链接 libc，这里只取这一个函数。处理函数以地址表示，1 为忽略（SIG_IGN）；返回先前的
    fn signal(number: i32, handler: usize) -> usize;
}

/// 信号处理函数中只能做极少的事，因此只写入管道，由另一线程处理
static BELL: AtomicI32 = AtomicI32::new(-1);

extern "C" fn ring(_number: i32) {
    let bell = BELL.load(Ordering::Relaxed);
    if bell >= 0 {
        // SAFETY: 管道的写入端一直保留；write 可在信号处理函数中调用
        let bell = unsafe { rustix::fd::BorrowedFd::borrow_raw(bell) };
        let _ = rustix::io::write(bell, &[1]);
    }
}

/// 发出 [`ShellEvent::Ending`]，至多等待 limit。系统给出的时间：注销时约 90 秒，关机时由 logind 的 InhibitDelayMaxSec 限定，默认 5 秒
fn end(events: &UnboundedSender<ShellEvent>, limit: Duration) {
    let ending = Ending::default();
    if events.send(ShellEvent::Ending(ending.clone())).is_ok() && !ending.wait(limit) {
        log::warn!("未能及时停止"); // 不译
    }
}

/// 注销、关闭所在的终端，或被要求退出（SIGTERM）时，先恢复全部已暂停的进程再退出
pub fn on_signals(events: UnboundedSender<ShellEvent>, exit: impl Fn() + Send + 'static) {
    const HANGUP: i32 = 1;
    const INTERRUPT: i32 = 2;
    const TERMINATE: i32 = 15;
    let Ok((mut reader, writer)) = std::io::pipe() else { return };
    BELL.store(writer.into_raw_fd(), Ordering::Relaxed);
    const IGNORED: usize = 1;
    for number in [HANGUP, INTERRUPT, TERMINATE] {
        // SAFETY: ring 只使用原子变量与 write。启动时已要求忽略的（如 nohup）照旧忽略
        unsafe {
            if signal(number, ring as extern "C" fn(i32) as usize) == IGNORED {
                signal(number, IGNORED);
            }
        }
    }
    std::thread::spawn(move || {
        if reader.read_exact(&mut [0]).is_ok() {
            end(&events, Duration::from_secs(4));
            exit();
            // 主线程没有响应时也要退出；守护会恢复余下的进程
            std::thread::sleep(Duration::from_secs(3));
            std::process::exit(0);
        }
    });
}

const LOGIND: bus::Service = bus::Service("org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager");

/// 关机与重新启动：请 logind 稍候，恢复完成后再放行。没有 logind 时，由随后的 SIGTERM 处理
fn on_shutdown(events: UnboundedSender<ShellEvent>) {
    bus::spawn(async move {
        let Some(system) = bus::system().await else { return };
        let Some(mut signals) = bus::Signals::listen(&system, "type='signal',sender='org.freedesktop.login1',interface='org.freedesktop.login1.Manager',member='PrepareForShutdown'").await else { return };
        let inhibit = || LOGIND.call::<OwnedFd>(&system, "Inhibit", &("shutdown", "Sessions Helper", "Resume paused processes", "delay"));
        let mut hold = inhibit().await;
        while let Some(message) = signals.next().await {
            if message.body().deserialize::<bool>().unwrap_or(false) {
                let events = events.clone();
                let _ = tokio::task::spawn_blocking(move || end(&events, Duration::from_secs(4))).await;
                hold = None;
            } else if hold.is_none() {
                // 关机已取消
                hold = inhibit().await;
            }
        }
    });
}
