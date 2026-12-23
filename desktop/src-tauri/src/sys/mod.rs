//! 与操作系统打交道的全部接口。其他模块只依赖这里的 trait，不直接调用系统接口，因此都能在任何系统上以演示数据测试。
//!
//! 实现分别在 `linux/`、`windows/` 与 `demo.rs`，各自提供
//! `pub fn connect(app: &tauri::AppHandle, events: UnboundedSender<ShellEvent>) -> System`。
//! 除注明的以外，方法都可能阻塞数毫秒至数十毫秒，只在后台线程调用。

pub mod demo;
#[cfg(target_os = "linux")]
pub mod linux;
// 其中不调用系统接口的部分在任何系统上都一并测试
#[cfg(any(windows, test))]
pub mod windows;

use crate::contract::{GlassBlock, MainPage, Millis, NotifyState, PressureLevel, ProcessKey, Tool, TrayKind};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// 本系统是否已通过 `tests/processes.rs` 的真实进程测试（DESIGN.md 第 1.1、5.2 节）。识别命令、暂停、核对启动时间三项没有通过之前，
/// 不提供暂停与自动干预，只提醒，并可手动结束。2026-12-23 起两个系统都已在工作流中通过；日后某个系统不再通过时，在此改为假，
/// 并在四份 README 中写明。测试时一律视为已通过，否则测不到
pub const VERIFIED: bool = cfg!(any(windows, target_os = "linux", feature = "process-tests"));

/// 本系统的实现；演示时，以及在 Windows 与 Linux 以外的系统上，为 `demo`。只建立对象，托盘图标在首次更新内容时出现。
pub fn connect(app: &tauri::AppHandle, events: UnboundedSender<ShellEvent>, demo: bool) -> System {
    #[cfg(windows)]
    if !demo {
        return windows::connect(app, events);
    }
    #[cfg(target_os = "linux")]
    if !demo {
        return linux::connect(app, events);
    }
    let _ = (app, events, demo);
    demo::system()
}

/// 读取另一进程信息的结果。“没有”与“无权读取”须分清：自动干预只在确认之后进行，读不到的一律只计入、不干预。
#[derive(Clone, Debug, PartialEq)]
pub enum Read<T> {
    Value(T),
    Missing,
    Denied,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessInfo {
    pub key: ProcessKey,
    /// 上级；Windows 上只在上级确实早于它启动时才有
    pub parent: Option<u32>,
    /// 进程会话号（getsid）；Windows 没有
    pub group: Option<i32>,
    /// 可执行文件名，已去掉 .exe
    pub name: String,
    pub started_at: Millis,
    /// 用户与系统时间之和（纳秒）
    pub cpu: u64,
    /// 另含已回收的子进程；Windows 取不到，与 cpu 相同
    pub cpu_total: u64,
    /// 显示的内存（字节）
    pub memory: u64,
    /// 判断增长与上限所用的内存。内存吃紧时 memory 会因换出而变小，不能用来判断泄漏是否停止
    pub committed: u64,
    pub paused: bool,
    pub lowered: bool,
    /// 上级已退出
    pub orphaned: bool,
}

pub trait Processes: Send + Sync {
    /// 本用户的全部进程，不含僵尸与本应用自己
    fn list(&self) -> Vec<ProcessInfo>;
    fn arguments(&self, key: ProcessKey) -> Read<Vec<String>>;
    /// 只取列明的变量，其余内容在读取处即丢弃，不返回、不记录
    fn environment(&self, key: ProcessKey, names: &[&str]) -> Read<HashMap<String, String>>;
    fn folder(&self, key: ProcessKey) -> Read<PathBuf>;
    fn executable(&self, key: ProcessKey) -> Read<PathBuf>;
    /// 由桌面环境单独启动的应用的标识：Linux 为所在的 app-*.scope，Windows 为包家族名
    fn application(&self, key: ProcessKey) -> Read<String>;
    /// 以可写方式打开的普通文件；Windows 一律为 Missing，改用 holders
    fn writable(&self, key: ProcessKey) -> Read<Vec<PathBuf>>;
    /// 正打开着各文件的进程。只用于锁文件，不得试图加锁
    fn holders(&self, files: &[PathBuf]) -> HashMap<PathBuf, Vec<ProcessKey>>;
    /// 正在监听 TCP 端口的进程；None 为无法得知，此时一律视为正在监听
    fn listening(&self) -> Option<HashSet<u32>>;
    /// 正在显示窗口的进程：Windows 为拥有可见的顶层窗口的，Linux 为与桌面的显示服务相连的；None 为无法得知，此时一律视为正在显示
    fn windowed(&self) -> Option<HashSet<u32>>;
    /// 自上次调用以来各进程的 GPU 占用（百分比，取最忙的引擎）；首次为空表，None 为本机无法取得
    fn gpu(&self) -> Option<HashMap<u32, f64>>;
    /// Claude Code 的记录与该进程是否为同一个；None 为记录中没有可用的内容，由调用方改以启动时间判断
    fn matches_record(&self, key: ProcessKey, start: Option<&str>, domain: Option<&str>) -> Option<bool>;
}

/// 暂停的结果：实际暂停的进程，以及为各进程一并停下的上级 shell。恢复时先恢复进程，再恢复 shell
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paused {
    pub keys: Vec<ProcessKey>,
    pub holders: HashMap<ProcessKey, Vec<ProcessKey>>,
}

/// 对进程的操作。每次都须在同一句柄上先核对启动时间与所有者，再执行；不符的略过。返回实际生效的进程
pub trait Control: Send + Sync {
    fn exists(&self, key: ProcessKey) -> bool;
    fn is_paused(&self, key: ProcessKey) -> bool;
    fn pause(&self, keys: &[ProcessKey]) -> Paused;
    fn resume(&self, keys: &[ProcessKey]) -> Vec<ProcessKey>;
    fn terminate(&self, keys: &[ProcessKey]) -> Vec<ProcessKey>;
    /// 请求退出后仍未退出的，强制结束
    fn force_quit(&self, keys: &[ProcessKey]);
    fn lower_priority(&self, keys: &[ProcessKey]) -> Vec<ProcessKey>;
    /// 首次暂停之前调用：使本应用意外退出时，清单中的进程得以恢复。返回是否已有保障，为假时不得暂停
    fn guard(&self, list: &Path) -> bool;
    /// 见 contract::Abilities 的同名项
    fn abilities(&self) -> ControlAbilities;
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControlAbilities {
    pub pause: bool,
    pub intervene: bool,
    pub graceful: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    pub memory: u64,
    /// 尚可使用的，用于估计多久用尽
    pub available: u64,
    pub swap: u64,
    /// 内存压力，0–100
    pub percent: u32,
    pub level: PressureLevel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Firewall {
    Unknown,
    Open,
    /// 附需要用户自行执行的命令；为 None 时可由 open_firewall 处理
    Blocked(Option<String>),
}

pub trait Host: Send + Sync {
    fn load(&self) -> Load;
    /// 开机后的运行时间，休眠期间不计
    fn uptime(&self) -> Duration;
    /// 没有键盘与鼠标操作已有多久；None 为无法得知
    fn idle(&self) -> Option<Duration>;
    fn locked(&self) -> Option<bool>;
    /// 用户是否已离开：已锁定，或五分钟没有操作。两项都无从得知时视为离开，宁可多发到手机
    fn away(&self) -> bool {
        match (self.locked(), self.idle()) {
            (None, None) => true,
            (locked, idle) => locked == Some(true) || idle.is_some_and(|idle| idle >= Duration::from_secs(300)),
        }
    }
    /// 前台是哪个工具的桌面应用；外层 None 为无法得知
    fn frontmost(&self) -> Option<Option<Tool>>;
    /// 系统语言，按优先次序
    fn languages(&self) -> Vec<String>;
    /// 系统设置中不宜使用玻璃的原因：降低透明度或高对比度
    fn glass_block(&self) -> Option<GlassBlock>;
    /// 设备名称
    fn device(&self) -> String;
    /// 本机不变的标识，只用于散列，不写入任何文件
    fn machine(&self) -> String;
    /// 桌面应用的图标（图片文件的内容）与据以判断是否改变的标记
    fn application_icon(&self, tool: Tool) -> Option<(String, Vec<u8>)>;
    /// 系统中有应用处理此协议，如 claude、codex
    fn can_open(&self, scheme: &str) -> bool;
    fn firewall(&self, ports: [u16; 2]) -> Firewall;
    fn open_firewall(&self, ports: [u16; 2]) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayMark {
    Normal,
    Waiting,
    Paused,
}

/// 托盘的内容，由 shell 按设置拼好。各系统取其能显示的部分
#[derive(Clone, Debug, PartialEq)]
pub struct TrayContent {
    pub mark: TrayMark,
    /// 画进图标的一个数；为零时不画
    pub count: u32,
    /// 写在图标旁的文字（仅 GNOME 的扩展显示）
    pub label: String,
    /// 悬停提示，首行为应用名，至多 127 个字符
    pub tooltip: String,
    /// 菜单开头的状态行：会话 id（可点按时才有）与文字
    pub lines: Vec<(Option<String>, String)>,
}

/// 都不阻塞；kind 随托盘出现或消失而改变，改变时另发 `ShellEvent::Changed`
pub trait Tray: Send + Sync {
    fn kind(&self) -> TrayKind;
    fn update(&self, content: TrayContent);
}

/// token 由 alerts 签发，只能使用一次；系统接口中只出现 token，不出现进程号与会话的链接
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    /// 相同的后来取代先前
    pub id: String,
    pub group: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub body: String,
    /// default、空，或 NotifyState::sounds 中的名称
    pub sound: String,
    pub urgent: bool,
    pub open: Option<String>,
    /// 点按后只是打开这一网页。Windows 上由系统直接打开，不经由 token：它转交给安装后的程序，而那时可能正是它不能启动
    pub page: Option<String>,
    /// 按钮的文字与 token；系统不支持按钮时略去，点按正文即打开性能页
    pub buttons: Vec<(String, String)>,
}

pub trait Notifications: Send + Sync {
    fn state(&self) -> NotifyState;
    fn post(&self, note: Note);
    fn withdraw(&self, ids: &[String]);
    fn open_settings(&self);
    fn play(&self, sound: &str);
}

/// 物理像素
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 系统一侧发生的事，由 shell 统一处理
#[derive(Clone, Debug, PartialEq)]
pub enum ShellEvent {
    /// near 为图标的位置；没有时面板由窗口管理器放置
    TogglePanel { near: Option<Area> },
    OpenMain(Option<MainPage>),
    OpenSession(String),
    /// 通知被点按，附 Note 中的 token
    Activated(String),
    /// 托盘、语言、透明度、能力等有变，须重新读取
    Changed,
    Quit,
    /// 系统将关机或注销，或收到 SIGTERM：须在返回系统之前恢复全部已暂停的进程，因此发出者随即以 [`Ending::wait`] 等待
    Ending(Ending),
}

/// `shell` 停止各部分之后告知发出者
#[derive(Clone, Default)]
pub struct Ending(Arc<(Mutex<bool>, Condvar)>);

impl Ending {
    /// 阻塞至已停止，或到达时限；返回是否已停止。系统给出的时间有限（Windows 约五秒），时限须短于它
    pub fn wait(&self, limit: Duration) -> bool {
        let (done, signal) = &*self.0;
        *signal.wait_timeout_while(done.lock().unwrap(), limit, |done| !*done).unwrap().0
    }

    pub fn finish(&self) {
        let (done, signal) = &*self.0;
        *done.lock().unwrap() = true;
        signal.notify_all();
    }
}

impl PartialEq for Ending {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Ending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ending")
    }
}

#[derive(Clone)]
pub struct System {
    pub processes: Arc<dyn Processes>,
    pub control: Arc<dyn Control>,
    pub host: Arc<dyn Host>,
    pub tray: Arc<dyn Tray>,
    pub notifications: Arc<dyn Notifications>,
}
