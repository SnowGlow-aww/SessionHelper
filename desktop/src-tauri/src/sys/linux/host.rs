//! 系统的状况：内存、运行时间、是否有人在用、语言、桌面应用与防火墙。得不到的如实返回 `None`，由界面隐藏相应的功能。

use super::bus::{self, Service};
use super::{desktop, parse, pressure, x11};
use crate::contract::{GlassBlock, PressureLevel, Tool};
use crate::sys::{Firewall, Host, Load, ShellEvent};
use crate::t;
use resvg::{tiny_skia, usvg};
use rustix::time::{clock_gettime, ClockId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};
use tokio::sync::mpsc::UnboundedSender;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::Connection;

const LOGIND: Service = Service("org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager");
const SCREEN_SAVER: Service = Service("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver", "org.freedesktop.ScreenSaver");
const IDLE_MONITOR: Service = Service("org.gnome.Mutter.IdleMonitor", "/org/gnome/Mutter/IdleMonitor/Core", "org.gnome.Mutter.IdleMonitor");
const PORTAL: Service = Service("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings");
const FIREWALLD: Service = Service("org.fedoraproject.FirewallD1", "/org/fedoraproject/FirewallD1", "org.fedoraproject.FirewallD1.zone");
const FIREWALLD_MAIN: Service = Service(FIREWALLD.0, FIREWALLD.1, "org.fedoraproject.FirewallD1");

/// `XDG_CURRENT_DESKTOP` 中是否列有该桌面环境，如 `ubuntu:GNOME`
pub fn is_desktop(name: &str) -> bool {
    variable("XDG_CURRENT_DESKTOP").is_some_and(|value| value.split(':').any(|part| part.eq_ignore_ascii_case(name)))
}

pub fn is_wayland() -> bool {
    variable("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()) || variable("XDG_SESSION_TYPE").is_some_and(|value| value == "wayland")
}

pub fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

pub fn home() -> PathBuf {
    variable("HOME").map(PathBuf::from).unwrap_or_default()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

pub struct Machine {
    level: Mutex<PressureLevel>,
    /// 门户给出的对比度；首次询问之前为空，此后随信号更新
    contrast: Arc<OnceLock<Mutex<bool>>>,
}

impl Machine {
    /// 对比度改变时发出 [`ShellEvent::Changed`]
    pub fn new(events: UnboundedSender<ShellEvent>) -> Self {
        let contrast = Arc::new(OnceLock::new());
        bus::spawn(follow_contrast(contrast.clone(), events));
        Machine { level: Mutex::new(PressureLevel::Normal), contrast }
    }

    fn x11() -> Option<x11::Client> {
        let name = variable("DISPLAY").filter(|_| !is_wayland())?;
        x11::Client::connect(&name, &home(), variable("XAUTHORITY").map(PathBuf::from), read("/proc/sys/kernel/hostname").trim()).map_err(|error| log::debug!("X11: {error}")).ok()
    }
}

async fn high_contrast(session: &Connection) -> bool {
    // 应用另有一项自己的设置，较早的 GNOME 只有后者
    for (group, name) in [("org.freedesktop.appearance", "contrast"), ("org.gnome.desktop.a11y.interface", "high-contrast")] {
        // 旧版门户只有 Read，其结果多包了一层
        let value = match PORTAL.call::<OwnedValue>(session, "ReadOne", &(group, name)).await {
            Some(value) => Some(value),
            None => PORTAL.call::<OwnedValue>(session, "Read", &(group, name)).await,
        };
        if value.is_some_and(|value| is_set(&value)) {
            return true;
        }
    }
    false
}

fn is_set(value: &zbus::zvariant::Value<'_>) -> bool {
    match value {
        zbus::zvariant::Value::U32(value) => *value == 1,
        zbus::zvariant::Value::Bool(value) => *value,
        zbus::zvariant::Value::Value(inner) => is_set(inner),
        _ => false,
    }
}

async fn follow_contrast(contrast: Arc<OnceLock<Mutex<bool>>>, events: UnboundedSender<ShellEvent>) {
    let Some(session) = bus::session().await else { return };
    // 先订阅再读取，其间的改变才不会遗漏
    let Some(mut signals) = bus::Signals::listen(&session, "type='signal',sender='org.freedesktop.portal.Desktop',interface='org.freedesktop.portal.Settings',member='SettingChanged'").await else { return };
    let mut now = high_contrast(&session).await;
    if contrast.set(Mutex::new(now)).is_err() {
        *contrast.get().unwrap().lock().unwrap() = now;
    }
    if now {
        let _ = events.send(ShellEvent::Changed);
    }
    while let Some(message) = signals.next().await {
        let concerned = message.body().deserialize::<(String, String, OwnedValue)>().is_ok_and(|(_, name, _)| name == "contrast" || name == "high-contrast");
        if concerned {
            let next = high_contrast(&session).await;
            if next != now {
                now = next;
                *contrast.get().unwrap().lock().unwrap() = now;
                let _ = events.send(ShellEvent::Changed);
            }
        }
    }
}

/// logind 中本用户的图形会话。由桌面环境启动的应用不属于任何登录会话，因此不能直接问“自己的会话”
async fn login_session(system: &Connection) -> Option<OwnedObjectPath> {
    if let Some(id) = variable("XDG_SESSION_ID").filter(|id| !id.is_empty()) {
        if let Some(path) = LOGIND.call(system, "GetSession", &(id,)).await {
            return Some(path);
        }
    }
    let user: OwnedObjectPath = LOGIND.call(system, "GetUser", &(rustix::process::getuid().as_raw(),)).await?;
    let value: OwnedValue = get(system, &user, "org.freedesktop.login1.User", "Display").await?;
    Some(<(String, OwnedObjectPath)>::try_from(value).ok()?.1)
}

async fn get(system: &Connection, path: &OwnedObjectPath, interface: &str, name: &str) -> Option<OwnedValue> {
    let reply = system.call_method(Some(LOGIND.0), path, Some("org.freedesktop.DBus.Properties"), "Get", &(interface, name)).await.ok()?;
    reply.body().deserialize().ok()
}

async fn locked_hint() -> Option<bool> {
    let system = bus::system().await?;
    let path = login_session(&system).await?;
    get(&system, &path, "org.freedesktop.login1.Session", "LockedHint").await?.try_into().ok()
}

async fn screen_saver_active() -> Option<bool> {
    let session = bus::session().await?;
    if !SCREEN_SAVER.running(&session).await {
        return None;
    }
    SCREEN_SAVER.call(&session, "GetActive", &()).await
}

/// 各工具的桌面应用。以能打开其协议的为准；没有登记协议的，看这些名称
fn names(tool: Tool) -> (&'static str, &'static [&'static str]) {
    match tool {
        Tool::Claude => ("claude", &["claude-desktop", "claude"]),
        Tool::Codex => ("codex", &["codex-desktop", "codex"]),
        Tool::Antigravity => ("antigravity", &["antigravity"]),
        // 不读取其图标，也没有可打开会话的链接
        _ => ("", &[]),
    }
}

/// 窗口的类别或其程序的名称属于哪个工具，规则与原版以应用标识判断的相同
fn tool_of(names: &[String]) -> Option<Tool> {
    let has = |part: &str| names.iter().any(|name| name.to_lowercase().contains(part));
    [("claude", Tool::Claude), ("codex", Tool::Codex), ("antigravity", Tool::Antigravity)].into_iter().find(|(name, _)| has(name)).map(|(_, tool)| tool)
}

/// 矢量图标转为位图
fn rasterized(data: &[u8]) -> Option<Vec<u8>> {
    const EDGE: u32 = 512;
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = EDGE as f32 / width.max(height);
    let mut image = tiny_skia::Pixmap::new(EDGE, EDGE)?;
    let place = tiny_skia::Transform::from_translate((EDGE as f32 - width * scale) / 2.0, (EDGE as f32 - height * scale) / 2.0).pre_scale(scale, scale);
    resvg::render(&tree, place, &mut image.as_mut());
    image.encode_png().ok()
}

/// firewalld 中通往局域网的各区域是否放行。查询不需要管理员权限
async fn firewalld(ports: [u16; 2]) -> Option<Firewall> {
    let system = bus::system().await?;
    if !FIREWALLD.running(&system).await {
        return None;
    }
    let active: HashMap<String, HashMap<String, Vec<String>>> = FIREWALLD.call(&system, "getActiveZones", &()).await.unwrap_or_default();
    let mut zones: Vec<String> = active.into_iter().filter(|(_, kinds)| kinds.get("interfaces").is_some_and(|names| names.iter().any(|name| !desktop::is_virtual(name)))).map(|(zone, _)| zone).collect();
    if zones.is_empty() {
        zones.push(FIREWALLD_MAIN.call(&system, "getDefaultZone", &()).await?);
    }
    zones.sort();
    let mut commands = Vec::new();
    for zone in zones {
        let pairs: Vec<Vec<String>> = FIREWALLD.call(&system, "getPorts", &(&zone,)).await?;
        let pairs: Vec<(String, String)> = pairs.into_iter().filter_map(|pair| <[String; 2]>::try_from(pair).ok()).map(|[range, kind]| (range, kind)).collect();
        let services: Vec<String> = FIREWALLD.call(&system, "getServices", &(&zone,)).await?;
        let mut missing: Vec<String> = ports.iter().filter(|port| !desktop::covers(&pairs, **port, "tcp")).map(|port| format!("--add-port={port}/tcp")).collect();
        // 手机以 .local 名称访问，因此还须能收到询问名称的请求
        if !services.iter().any(|name| name == "mdns") && !desktop::covers(&pairs, 5353, "udp") {
            missing.push("--add-service=mdns".into());
        }
        // 该区域可能本就接受全部
        let target: Option<String> = FIREWALLD.call::<HashMap<String, OwnedValue>>(&system, "getZoneSettings2", &(&zone,)).await.and_then(|mut settings| settings.remove("target")?.try_into().ok());
        if !missing.is_empty() && target.as_deref() != Some("ACCEPT") {
            commands.push(format!("sudo firewall-cmd --permanent --zone={zone} {}", missing.join(" ")));
        }
    }
    if commands.is_empty() {
        return Some(Firewall::Open);
    }
    commands.push("sudo firewall-cmd --reload".into());
    Some(Firewall::Blocked(Some(commands.join(" && "))))
}

impl Host for Machine {
    fn load(&self) -> Load {
        let memory = parse::memory(&read("/proc/meminfo"));
        // 内核没有开启 PSI 时没有此文件，或读取时出错
        let stall = parse::stall(&read("/proc/pressure/memory"));
        let mut level = self.level.lock().unwrap();
        let (percent, now) = pressure::assess(&memory, stall, *level);
        *level = now;
        Load { memory: memory.total, available: memory.available + memory.swap_free, swap: memory.swap.saturating_sub(memory.swap_free), percent, level: now }
    }

    fn uptime(&self) -> Duration {
        let now = clock_gettime(ClockId::Monotonic);
        Duration::new(now.tv_sec.max(0) as u64, now.tv_nsec as u32)
    }

    /// GNOME 由其合成器得知；X11 由服务器得知；其他 Wayland 环境没有公开的办法
    fn idle(&self) -> Option<Duration> {
        let mutter = bus::ask(async {
            let session = bus::session().await?;
            if !IDLE_MONITOR.running(&session).await {
                return None;
            }
            IDLE_MONITOR.call::<u64>(&session, "GetIdletime", &()).await
        });
        if let Some(milliseconds) = mutter {
            return Some(Duration::from_millis(milliseconds));
        }
        if is_wayland() {
            return None;
        }
        if let Some(idle) = Self::x11().and_then(|mut client| client.idle().ok().flatten()) {
            return Some(idle);
        }
        // 服务器没有相应的扩展时，KDE 另有一处可问；以毫秒计
        let kde = is_desktop("KDE").then(|| {
            bus::ask(async {
                let session = bus::session().await?;
                SCREEN_SAVER.call::<u32>(&session, "GetSessionIdleTime", &()).await
            })
        });
        kde.flatten().map(|milliseconds| Duration::from_millis(milliseconds.into()))
    }

    fn locked(&self) -> Option<bool> {
        bus::ask(async {
            let hint = locked_hint().await;
            // KDE 的锁屏不一定写入 logind
            let active = if is_desktop("KDE") { screen_saver_active().await } else { None };
            match (hint, active) {
                (None, None) => None,
                (hint, active) => Some(hint == Some(true) || active == Some(true)),
            }
        })
    }

    fn frontmost(&self) -> Option<Option<Tool>> {
        let active = Self::x11()?.active().ok()?;
        Some(active.and_then(|(mut names, pid)| {
            let program = pid.and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok());
            names.extend(program.and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned())));
            tool_of(&names)
        }))
    }

    fn languages(&self) -> Vec<String> {
        let found = desktop::languages(variable);
        if !found.is_empty() {
            return found;
        }
        // 环境中没有写明，例如由没有载入登录设置的程序启动
        let saved = ["/etc/locale.conf", "/etc/default/locale"].map(|path| desktop::assignments(&read(path)));
        desktop::languages(|name| saved.iter().find_map(|values| values.get(name)).cloned())
    }

    fn glass_block(&self) -> Option<GlassBlock> {
        let known = self.contrast.get().map(|contrast| *contrast.lock().unwrap());
        // 刚启动时尚未问到：先等一次，以免首次绘制之后又改变
        let contrast = known.or_else(|| {
            let answer = bus::ask(async { Some(high_contrast(&bus::session().await?).await) }).unwrap_or(false);
            let _ = self.contrast.set(Mutex::new(answer));
            Some(answer)
        });
        contrast.filter(|contrast| *contrast).map(|_| GlassBlock::Contrast)
    }

    /// 用户为设备取的名称，没有时用主机名
    fn device(&self) -> String {
        let pretty = desktop::assignments(&read("/etc/machine-info")).remove("PRETTY_HOSTNAME").filter(|name| !name.is_empty());
        pretty.unwrap_or_else(|| read("/proc/sys/kernel/hostname").trim().to_string())
    }

    fn machine(&self) -> String {
        super::machine_id().unwrap_or_else(|| self.device())
    }

    fn application_icon(&self, tool: Tool) -> Option<(String, Vec<u8>)> {
        let folders = desktop::data_folders(&home(), variable);
        let (scheme, ids) = names(tool);
        let entries = desktop::entries(&folders);
        let by_scheme = entries.iter().filter(|entry| entry.schemes.iter().any(|name| name == scheme));
        let by_name = ids.iter().flat_map(|id| entries.iter().filter(move |entry| entry.id.eq_ignore_ascii_case(id)));
        let path = by_scheme.chain(by_name).find_map(|entry| desktop::icon(&entry.icon, &folders))?;
        let data = std::fs::metadata(&path).ok()?;
        let changed = data.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(0, |at| at.as_millis());
        let mark = format!("{}:{}:{changed}", path.display(), data.len());
        let content = std::fs::read(&path).ok()?;
        let content = if path.extension() == Some("svg".as_ref()) { rasterized(&content)? } else { content };
        Some((mark, content))
    }

    fn can_open(&self, scheme: &str) -> bool {
        gtk::gio::AppInfo::default_for_uri_scheme(scheme).is_some()
    }

    /// 只看 firewalld 与 ufw；其他规则无从得知，因此没有这两者时为 `Unknown`
    fn firewall(&self, ports: [u16; 2]) -> Firewall {
        if let Some(found) = bus::ask(firewalld(ports)) {
            return found;
        }
        // ufw 的规则只有管理员可读，因此只知道它是否开启
        let enabled = Path::new("/etc/ufw/ufw.conf").exists() && desktop::assignments(&read("/etc/ufw/ufw.conf")).get("ENABLED").is_some_and(|value| value.eq_ignore_ascii_case("yes"));
        if enabled {
            let [first, second] = ports;
            let ports = if second == first + 1 { format!("{first}:{second}") } else { format!("{first},{second}") };
            return Firewall::Blocked(Some(format!("sudo ufw allow {ports}/tcp")));
        }
        Firewall::Unknown
    }

    fn open_firewall(&self, _ports: [u16; 2]) -> Result<(), String> {
        Err(t!("本系统的防火墙须由你自行设置，请在终端执行所列的命令"))
    }
}
