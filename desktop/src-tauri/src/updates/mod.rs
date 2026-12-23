//! 自动更新：定时取得清单，核对后下载，在不打扰人时安装，并在新版本没有起来时退回原来的版本。见 DESIGN.md 第 8.9 节。
//!
//! 规则与 macOS 版的 `Sources/Update/` 相同。[`manifest`] 是不联网的核对，[`fetch`] 取数，[`package`] 经由插件安装，
//! [`guard`] 在应用退出之后使其重新运行，[`record`] 为跨越重新启动的记录。演示、命令行与测试中没有 [`Parts`]，不联网也不安装。

mod fetch;
pub mod guard;
mod manifest;
pub mod package;
pub mod record;

use crate::alerts::{Alerts, Meaning};
use crate::context::{App, Reply, State, WeakApp};
use crate::contract::*;
use crate::files::Paths;
use crate::settings::{in_quiet_hours, Store};
use crate::{shell, t};
use guard::{Guard, Mark};
use manifest::{Offer, Source};
use package::Kind;
use record::{Found, Installed, Pending, Problem, Record};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::AppHandle;
use tauri_plugin_window_state::AppHandleExt;
use tokio::sync::watch;

/// 本应用的版本。端到端的测试以较低的版本号建立一份，见 [`Pace`]
#[cfg(not(feature = "update-test"))]
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(feature = "update-test")]
pub const VERSION: &str = match option_env!("SESSIONS_HELPER_TEST_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// 下载页
pub const PAGE: &str = "https://sakimizuki.accr.cc/web/index.html";

const MINUTE: Millis = 60_000;
/// 检查失败，或因网络等原因未能安装的，多久后再试
const RETRY: Millis = 30 * MINUTE;
/// 同一版本第一、二次安装失败后各等待多久；第三次失败后不再自动安装，改为提醒
const DELAYS: [Millis; 2] = [60 * MINUTE, 12 * 60 * MINUTE];
/// 等候空闲超过此时，另行提醒一次：主窗口可能一直开着
const LATE: Millis = 24 * 60 * MINUTE;

/// 各步的间隔
#[derive(Clone, Debug)]
struct Pace {
    /// 启动后多久确认新版本能够运行。须短于守护进程等候的时限
    settle: Duration,
    /// 启动后多久首次检查
    first: Duration,
    /// 多久看一次能否检查、安装
    step: Duration,
    /// 两次检查之间
    interval: Millis,
}

impl Pace {
    fn usual() -> Self {
        Pace { settle: Duration::from_secs(10), first: Duration::from_secs(120), step: Duration::from_secs(60), interval: 6 * 60 * MINUTE }
    }
}

#[cfg(not(feature = "update-test"))]
fn origin() -> (Source, Pace) {
    (Source::released(), Pace::usual())
}

/// 端到端的测试（scripts/update-test.mjs）：由环境变量给出本机的地址与测试用的公钥，并缩短各步的间隔。发布的构建不含此特性
#[cfg(feature = "update-test")]
fn origin() -> (Source, Pace) {
    let Some(given) = std::env::var("SESSIONS_HELPER_UPDATE_TEST").ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else { return (Source::released(), Pace::usual()) };
    let text = |key: &str| given[key].as_str().unwrap_or_default().to_string();
    let source = Source { manifest: text("manifest"), host: "127.0.0.1".into(), secure: false, key: text("key"), minisign: text("minisign") };
    let second = Duration::from_secs(1);
    (source, Pace { settle: second, first: second * 2, step: second, interval: 2000 })
}

/// 应用此刻的情形
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Surroundings {
    /// 开着面板或主窗口，其中的对话框也在内，或正在添加手机。只使自动安装等候
    occupied: bool,
    /// 已暂停的进程数。退出时会恢复它们运行，等于放开失控的进程
    paused: u32,
    /// 正在备份、恢复、导入或重建用量，不可中断
    working: bool,
}

impl Surroundings {
    fn of(app: &App) -> Self {
        Self::from(app.shell.occupied(), &app.phone.state().borrow(), &app.monitor.state().borrow(), &app.backup.state().borrow(), &app.usage.status().borrow())
    }

    fn from(open: bool, phone: &PhoneState, performance: &PerformanceState, backup: &BackupState, usage: &UsageStatus) -> Self {
        Surroundings {
            occupied: open || phone.pairing.is_some(),
            paused: performance.paused.iter().map(|item| item.count).sum(),
            working: backup.working || matches!(usage.job, Some(UsageJob::Rebuild | UsageJob::Import)),
        }
    }

    fn quiet(self) -> bool {
        self == Surroundings::default()
    }
}

pub struct Updates {
    state: State<UpdateState>,
    /// 演示时没有
    parts: Option<Parts>,
}

struct Parts {
    data: PathBuf,
    source: Source,
    pace: Pace,
    /// 如 `linux-x86_64`，与插件的写法相同
    platform: String,
    kind: Option<Kind>,
    /// 以留下的一份运行，见 [`guard::aside`]
    aside: bool,
    /// 此时安装后的程序，与本次启动时的标记
    installed: Option<(PathBuf, Option<Mark>)>,
    /// 以下三项在测试时代替
    clock: Box<dyn Fn() -> Millis + Send + Sync>,
    around: Box<dyn Fn(&App) -> Surroundings + Send + Sync>,
    perform: Arc<Perform>,
    settings: Arc<Store>,
    alerts: Arc<Alerts>,
    core: Mutex<Core>,
    course: Arc<Mutex<Course>>,
    /// 检查与安装不同时进行
    turn: tokio::sync::Mutex<()>,
}

/// 见 [`Stage::perform`]
type Perform = dyn Fn(Stage, &App) -> Result<Option<Guard>, Problem> + Send + Sync;

impl Parts {
    fn way(&self) -> UpdateWay {
        // 安装后的程序不在本进程所在之处，因此不能由本进程替换
        if self.aside { UpdateWay::Locked } else { package::way(self.kind) }
    }
}

struct Core {
    record: Record,
    offer: Option<Offer>,
    problem: Option<Problem>,
    /// 已经装好、尚待重新启动的（.deb），或用户已重新安装、待由留下的一份换用的
    ready: Option<Ready>,
    /// 上次所见的安装后的程序，见 [`Updates::renewed`]
    seen: Option<Mark>,
    /// 下次检查的时刻
    due: Millis,
    /// 没有连上服务器的，在此之后再试
    hold: Millis,
    /// 以下两项每次运行只进行一次：清理留下的文件，说明正以留下的一份运行
    swept: bool,
    told: bool,
}

struct Ready {
    guard: Guard,
    /// 由用户重新安装的没有：不知其版本
    found: Option<Found>,
}

/// 应用退出与更新的先后。由用户退出的，不再开始安装，也不使应用重新运行
#[derive(Default)]
struct Course {
    closed: bool,
    /// 新版本已就位或安装程序即将启动，此后由守护进程或安装程序使应用重新运行
    handed: bool,
}

/// 此后不可撤回；应用已在退出的为假
fn hand_over(course: &Mutex<Course>) -> bool {
    let mut course = course.lock().unwrap();
    course.handed = !course.closed;
    course.handed
}

/// 在安装之前记下 `pending`，守护进程据此等候
fn begin(course: &Mutex<Course>, data: &Path, mut record: Record, version: &str) -> Result<(), Problem> {
    let mut course = course.lock().unwrap();
    if course.closed {
        return Err(Problem::Busy);
    }
    course.handed = false;
    record.pending = Some(Pending { version: version.into(), problem: None });
    if save(data, &record) { Ok(()) } else { Err(Problem::Disk) }
}

/// 更新之后启动应用的参数：用户要求的照常打开窗口，自行进行的留在后台
fn arguments(app: &App, asked: bool) -> Vec<String> {
    let given: &[&str] = if asked { &[] } else if app.shell.lingers() { &["--background", "--minimized"] } else { &["--background"] };
    given.iter().map(|argument| argument.to_string()).collect()
}

/// at 之前是否仍须等候。most 为当初所定的时长：离得更远的，是时钟曾被调快时记下的，不等
fn waits(now: Millis, at: Millis, most: Millis) -> bool {
    (1..=most).contains(&(at - now))
}

/// 换不回原处、暂以留下的一份运行时，随附内容所在的文件夹
pub fn resources(data: &Path) -> Option<PathBuf> {
    let kept = guard::kept_pages(data);
    (guard::aside(data, Kind::installed().and_then(Kind::program)) && kept.is_dir()).then(|| data.join("update"))
}

impl Updates {
    /// 读取记录，并得出上次的更新是否成功。不联网；定时的检查由 [`Updates::run`] 开始
    pub fn open(paths: &Paths, settings: Arc<Store>, alerts: Arc<Alerts>) -> Arc<Self> {
        let ((source, pace), kind) = (origin(), Kind::installed());
        let aside = guard::aside(&paths.data, kind.and_then(Kind::program));
        Arc::new(Self::build(paths, source, pace, kind, aside, settings, alerts, Box::new(crate::demo::now)))
    }

    #[allow(clippy::too_many_arguments)]
    fn build(paths: &Paths, source: Source, pace: Pace, kind: Option<Kind>, aside: bool, settings: Arc<Store>, alerts: Arc<Alerts>, clock: Box<dyn Fn() -> Millis + Send + Sync>) -> Self {
        let mut record = Record::read(&paths.data);
        let before = record.clone();
        let newer = |version: &str| manifest::version(version) > manifest::version(VERSION);
        if record.pending.as_ref().is_some_and(|pending| pending.version == VERSION) {
            record.updated = Some(VERSION.into());
            // 已经用过。磁盘将满时，腾出的空间足以写下确认
            let _ = fs::remove_file(package_path(&paths.data));
        }
        if !aside {
            // 由留下的一份换用的，事先不知其版本
            if let Some(pending) = record.pending.as_mut().filter(|pending| pending.version.is_empty()) {
                pending.version = VERSION.into();
            }
            // 已重新安装，不过仍低于当时没有启动的版本
            if let Some(failure) = record.failure.as_mut().filter(|failure| failure.problem == Problem::Stranded) {
                failure.problem = Problem::Launch;
            }
        }
        // 没有换上新版本：安装程序没有完成，或已由守护进程换回
        if let Some(pending) = record.pending.take_if(|pending| pending.version != VERSION).filter(|pending| newer(&pending.version)) {
            record.fail(&pending.version, pending.problem.unwrap_or(Problem::Installer), clock());
        }
        // 本版尚未确认时，关于它的记录留待换回之后使用：否则启动后又崩溃的版本每次都只算失败一次，会不停地重新安装
        let trial = record.pending.is_some();
        let kept = |version: &str| newer(version) || trial && version == VERSION;
        record.failure = record.failure.filter(|failure| kept(&failure.version));
        record.found = record.found.filter(|found| kept(&found.version));
        // 新版本启动之后才失败的，已记下更新完成
        record.updated = record.updated.filter(|version| version == VERSION);
        if record != before {
            save(&paths.data, &record);
        }
        let problem = record.failure.as_ref().filter(|failure| failure.version != VERSION).map(|failure| failure.problem);
        let state = UpdateState { version: VERSION.into(), way: UpdateWay::Unknown, phase: UpdatePhase::Idle, progress: 0, last: None, problem: None, available: None, ready: false, installed: None };
        let parts = Parts {
            data: paths.data.clone(),
            source,
            pace,
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            kind,
            aside,
            installed: aside.then(guard::installed).flatten(),
            clock,
            around: Box::new(Surroundings::of),
            perform: Arc::new(Stage::perform),
            settings,
            alerts,
            core: Mutex::new(Core { record, offer: None, problem, ready: None, seen: None, due: 0, hold: 0, swept: false, told: false }),
            course: Arc::default(),
            turn: tokio::sync::Mutex::default(),
        };
        let this = Updates { state: State::new(state), parts: Some(parts) };
        this.tell();
        this
    }

    pub fn demo() -> Arc<Self> {
        Arc::new(Updates { state: State::new(crate::demo::updates()), parts: None })
    }

    pub fn state(&self) -> watch::Receiver<Arc<UpdateState>> {
        self.state.watch()
    }

    /// 是否以留下的一份运行：没有能换回安装的位置
    pub fn aside(&self) -> bool {
        self.parts.as_ref().is_some_and(|parts| parts.aside)
    }

    /// 各部分建立之后调用一次：确认本版能够运行，此后定时检查
    pub fn run(self: &Arc<Self>, app: WeakApp) {
        let Some(pace) = self.parts.as_ref().map(|parts| parts.pace.clone()) else { return };
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(pace.settle).await;
            // 主线程停住的应用没有托盘与窗口，不能算作能够运行，由守护进程换回
            if !responds(&app).await {
                return;
            }
            this.settle();
            this.announce();
            tokio::time::sleep(pace.first.saturating_sub(pace.settle)).await;
            loop {
                let Some(app) = app.upgrade() else { return };
                // 休眠的时间也计入，唤醒后随即补上
                this.step(&app).await;
                drop(app);
                tokio::time::sleep(pace.step).await;
            }
        });
        // 说明的文字随语言改变
        let Some(mut settings) = self.parts.as_ref().map(|parts| parts.settings.watch()) else { return };
        let weak = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            while settings.changed().await.is_ok() {
                settings.borrow_and_update();
                let Some(this) = weak.upgrade() else { return };
                this.tell();
            }
        });
    }

    /// 本版已正常运行，守护进程随即离开
    fn settle(&self) {
        let Some(parts) = &self.parts else { return };
        let mut core = parts.core.lock().unwrap();
        if core.record.pending.as_ref().is_some_and(|pending| pending.version == VERSION) {
            let mut next = Record { pending: None, ..core.record.clone() };
            next.failure = next.failure.filter(|failure| failure.version != VERSION);
            next.found = next.found.filter(|found| found.version != VERSION);
            // 没有写下的，稍后再试：守护进程只看文件
            if save(&parts.data, &next) {
                core.record = next;
            }
        }
    }

    /// 应用退出时调用。刚启动即退出的，也说明本版能够运行；安装途中由用户退出的，撤回记录，守护进程便不使应用重新运行
    pub fn stop(&self) {
        self.settle();
        let Some(parts) = &self.parts else { return };
        let mut course = parts.course.lock().unwrap();
        course.closed = true;
        if !course.handed {
            let core = parts.core.lock().unwrap();
            if Record::read(&parts.data).pending != core.record.pending {
                save(&parts.data, &core.record);
            }
        }
    }

    /// 刚更新到本版的，通知一次；以留下的一份运行的，每次运行说明一次。免打扰时段内留待以后
    fn announce(&self) {
        let Some(parts) = self.parts.as_ref().filter(|parts| !in_quiet_hours(&parts.settings.get().app.alerts, (parts.clock)())) else { return };
        let mut core = parts.core.lock().unwrap();
        if core.record.updated.as_deref() == Some(VERSION) {
            core.record.updated = None;
            save(&parts.data, &core.record);
            drop(core);
            let (title, body) = crate::i18n::as_application(|| (t!("已更新到 {0}", VERSION), t!("更新内容见“设置 › 通用”。")));
            return parts.alerts.leading("update", title, body, Meaning::Page(MainPage::General));
        }
        let stranded = core.record.failure.as_ref().filter(|failure| parts.aside && core.ready.is_none() && failure.problem == Problem::Stranded).map(|failure| failure.version.clone());
        let Some(version) = stranded.filter(|_| !std::mem::replace(&mut core.told, true)) else { return };
        // 同一版本不必再提醒可以更新
        (core.record.announced, core.record.directed) = (Some(version.clone()), Some(version.clone()));
        save(&parts.data, &core.record);
        drop(core);
        let (title, body) = crate::i18n::as_application(|| (t!("{0} 未能启动", format!("Sessions Helper {version}")), t!("暂以原来的版本运行。点按前往下载页，重新安装。")));
        parts.alerts.leading("update", title, body, Meaning::Link(PAGE.into()));
    }

    fn tell(&self) {
        let Some(parts) = &self.parts else { return };
        let core = parts.core.lock().unwrap();
        let found = core.ready.as_ref().map_or(core.record.found.as_ref(), |ready| ready.found.as_ref()).filter(|found| found.version != VERSION);
        let available = found.map(|found| UpdateNotes { version: found.version.clone(), date: found.date, changes: found.changes.clone() });
        let installed = core.record.installed.as_ref().filter(|installed| installed.version == VERSION).map(|installed| UpdateNotes { version: installed.version.clone(), date: None, changes: installed.changes.clone() });
        let (last, problem, way, ready) = (core.record.last, core.problem, parts.way(), core.ready.is_some());
        drop(core);
        // 已经重新安装，不必再请用户前往下载页
        let problem = problem.filter(|problem| !ready || *problem != Problem::Stranded).map(|problem| crate::i18n::as_application(|| problem.text()));
        self.state.change(|state| (state.last, state.problem, state.way, state.ready, state.available, state.installed) = (last, problem, way, ready, available, installed));
    }

    fn phase(&self, phase: UpdatePhase, progress: u32) {
        self.state.change(|state| (state.phase, state.progress) = (phase, progress));
    }

    /// 每分钟一次
    async fn step(&self, app: &App) {
        let Some(parts) = &self.parts else { return };
        // 正在检查或安装的，下次再看
        let Ok(_turn) = parts.turn.try_lock() else { return };
        self.settle();
        self.announce();
        self.renewed(false);
        if parts.core.lock().unwrap().ready.is_some() {
            if (parts.around)(app).quiet() {
                self.relaunch(parts, app, false).await;
            }
            return;
        }
        let (options, now) = (parts.settings.get(), (parts.clock)());
        let mode = options.app.updates.mode;
        let due = {
            let mut core = parts.core.lock().unwrap();
            if core.record.pending.is_none() && !parts.aside {
                guard::discard(&parts.data, core.record.found.is_none() || mode == UpdateMode::Off);
                if !std::mem::replace(&mut core.swept, true) {
                    package::sweep(parts.kind);
                }
            }
            !waits(now, core.due, parts.pace.interval)
        };
        if mode == UpdateMode::Off {
            return;
        }
        if due {
            self.look(parts, true).await;
        }
        let (offer, held, exhausted, late) = {
            let core = parts.core.lock().unwrap();
            let Some(offer) = core.offer.clone() else { return };
            let failures = core.record.failures(&offer.version) as usize;
            let delayed = failures.checked_sub(1).and_then(|index| DELAYS.get(index)).zip(core.record.failure.as_ref()).is_some_and(|(delay, failure)| waits(now, failure.at + delay, *delay));
            let late = core.record.found.as_ref().is_some_and(|found| now - found.at >= LATE);
            (offer, delayed || waits(now, core.hold, RETRY), failures > DELAYS.len(), late)
        };
        let automatic = mode == UpdateMode::Install && !exhausted && self.state.get().way == UpdateWay::Quiet;
        if automatic && !held && (parts.around)(app).quiet() {
            self.carry_out(parts, app, &offer, false, false).await;
        } else if (!automatic || late) && !in_quiet_hours(&options.app.alerts, now) {
            self.remind(parts, &offer.version, exhausted);
        }
    }

    /// 以留下的一份运行时，安装后的程序是否已重新安装；是则备好换用，与装好的 .deb 相同，重新启动后生效。
    /// opened 为用户打开了应用，多在安装完成之后；否则须前后两次所见相同，以免安装仍在进行
    pub fn renewed(&self, opened: bool) -> bool {
        let Some((parts, (program, before))) = self.parts.as_ref().and_then(|parts| Some((parts, parts.installed.as_ref()?))) else { return false };
        let now = guard::mark(program);
        let mut core = parts.core.lock().unwrap();
        let still = std::mem::replace(&mut core.seen, now) == now;
        if core.ready.is_none() {
            if now.is_none() || now == *before || !(opened || still) {
                return false;
            }
            core.ready = Some(Ready { guard: Guard::new(&parts.data, program, Duration::ZERO, vec![]), found: None });
            drop(core);
            self.tell();
        }
        true
    }

    /// 每个版本只提醒一次；先前只说可以更新，而后改为须到下载页取得的，再提醒一次
    fn remind(&self, parts: &Parts, version: &str, exhausted: bool) {
        let elsewhere = exhausted || package::manual(self.state.get().way);
        let mut core = parts.core.lock().unwrap();
        let told = if elsewhere { &core.record.directed } else { &core.record.announced };
        if told.as_deref() == Some(version) {
            return;
        }
        core.record.announced = Some(version.into());
        if elsewhere {
            core.record.directed = Some(version.into());
        }
        save(&parts.data, &core.record);
        drop(core);
        let to = if elsewhere { Meaning::Link(PAGE.into()) } else { Meaning::Page(MainPage::General) };
        crate::i18n::as_application(|| {
            let body = if elsewhere { t!("点按前往下载页。") } else { t!("可在“设置 › 通用”中更新。") };
            parts.alerts.leading("update", t!("{0} 可用", format!("Sessions Helper {version}")), body, to);
        });
    }

    /// 取得清单。quietly 为定时检查：失败时不显示原因，稍后再试
    async fn look(&self, parts: &Parts, quietly: bool) {
        if !quietly {
            parts.core.lock().unwrap().problem = None;
            self.tell();
        }
        self.phase(UpdatePhase::Checking, 0);
        let (source, platform, kind) = (parts.source.clone(), parts.platform.clone(), parts.kind);
        let found = blocking(move || {
            let url = source.manifest.parse().map_err(|_| Problem::Address)?;
            let mut data = vec![];
            // 过大的不会是清单
            let given = fetch::get(&source, &url, manifest::MAXIMUM_MANIFEST, Duration::from_secs(60), &mut data, |_| true);
            given.map_err(|problem| match problem {
                Problem::Package => Problem::Feed,
                Problem::Interrupted => Problem::Network,
                problem => problem,
            })?;
            manifest::read(&data, &source, VERSION, &platform, kind)
        });
        let (found, now) = (found.await, (parts.clock)());
        {
            let mut core = parts.core.lock().unwrap();
            match found {
                Ok(offer) => {
                    // 先前安装失败的原因仍然成立时，继续显示
                    core.problem = core.record.failure.as_ref().filter(|failure| offer.as_ref().is_some_and(|offer| offer.version == failure.version)).map(|failure| failure.problem);
                    // 首次得知的时刻保持不变；时钟曾被调快时记下的除外
                    let since = |offer: &Offer| core.record.found.as_ref().filter(|found| found.version == offer.version).map_or(now, |found| found.at.min(now));
                    core.record.found = offer.as_ref().map(|offer| Found { version: offer.version.clone(), at: since(offer), date: offer.date, changes: offer.changes.clone() });
                    core.offer = offer;
                    core.record.last = Some(now);
                    core.due = now + parts.pace.interval;
                    save(&parts.data, &core.record);
                }
                Err(problem) => {
                    log::info!("检查更新：{problem:?}"); // 不译
                    if !quietly {
                        core.problem = Some(problem);
                    }
                    core.due = now + RETRY.min(parts.pace.interval);
                }
            }
        }
        self.tell();
        self.phase(UpdatePhase::Idle, 0);
    }

    /// 手动检查。结果见状态
    pub async fn check(&self) -> Reply<()> {
        let Some(parts) = &self.parts else {
            self.state.change(|state| state.last = Some(crate::demo::now()));
            return Ok(());
        };
        let Ok(_turn) = parts.turn.try_lock() else { return Err(ErrorInfo::busy()) };
        self.look(parts, false).await;
        Ok(())
    }

    /// 立即更新，不等候窗口关闭；进展见状态。有已暂停的进程而没有写明 force 的不进行，返回其数量，由页面说明后果并确认。
    /// 已经装好、尚待重新启动的，只重新启动
    pub fn install(self: &Arc<Self>, app: &App, force: bool) -> Reply<u32> {
        let Some(parts) = &self.parts else { return Ok(0) };
        {
            let core = parts.core.lock().unwrap();
            if core.ready.is_none() && core.offer.is_none() && core.record.found.is_none() {
                return Err(ErrorInfo::not_found());
            }
            if core.ready.is_none() && package::manual(parts.way()) {
                return Err(ErrorInfo::unsupported());
            }
        }
        let around = (parts.around)(app);
        if around.working {
            return Err(ErrorInfo::new(ErrorCode::Busy, Problem::Busy.text()));
        }
        if around.paused > 0 && !force {
            return Ok(around.paused);
        }
        let (this, app) = (self.clone(), app.clone());
        tauri::async_runtime::spawn(async move {
            let Some(parts) = &this.parts else { return };
            let _turn = parts.turn.lock().await;
            if parts.core.lock().unwrap().ready.is_some() {
                return this.relaunch(parts, &app, true).await;
            }
            let known = || parts.core.lock().unwrap().offer.clone();
            // 重新启动之后还没有检查过的，先取得清单
            if known().is_none() {
                this.look(parts, false).await;
            }
            if let Some(offer) = known() {
                this.carry_out(parts, &app, &offer, true, force).await;
            }
        });
        Ok(0)
    }

    /// 下载、核对并安装。成功后应用退出，由新版本接替；asked 为用户要求的，不等候窗口关闭
    async fn carry_out(&self, parts: &Parts, app: &App, offer: &Offer, asked: bool, force: bool) {
        parts.core.lock().unwrap().problem = None;
        self.tell();
        let problem = match self.attempt(parts, app, offer, asked, force).await {
            // 应用即将退出。此时不可再改动记录，也不可删去守护进程所用的文件，因此不放开 turn
            Ok(None) => return std::future::pending().await,
            Ok(Some(guard)) => return self.finish(parts, app, guard, offer, force).await,
            Err(problem) => problem,
        };
        log::warn!("更新到 {}：{problem:?}", offer.version); // 不译
        let now = (parts.clock)();
        let mut core = parts.core.lock().unwrap();
        if asked || !problem.passes() {
            core.problem = Some(problem);
        }
        if problem == Problem::Network {
            core.hold = now + RETRY.min(parts.pace.interval);
        } else if !problem.passes() {
            core.record.fail(&offer.version, problem, now);
            let _ = fs::remove_file(package_path(&parts.data));
        }
        // 安装之前写下的 pending 随之清除
        save(&parts.data, &core.record);
        drop(core);
        self.tell();
        self.phase(UpdatePhase::Idle, 0);
    }

    /// 新版本已经装好（.deb）。等候授权可能很久，其间有进程被暂停，或开始了备份等的，不随即退出，等到空闲或用户确认时再重新启动
    async fn finish(&self, parts: &Parts, app: &App, guard: Guard, offer: &Offer, force: bool) {
        {
            let mut core = parts.core.lock().unwrap();
            core.record.installed = Some(Installed { version: offer.version.clone(), changes: offer.changes.clone() });
            // 由新版本启动时通知
            core.record.updated = Some(offer.version.clone());
            save(&parts.data, &core.record);
            core.ready = Some(Ready { guard, found: Some(Found { version: offer.version.clone(), at: (parts.clock)(), date: offer.date, changes: offer.changes.clone() }) });
        }
        let around = (parts.around)(app);
        if around.working || around.paused > 0 && !force {
            self.tell();
            return self.phase(UpdatePhase::Idle, 0);
        }
        self.relaunch(parts, app, true).await;
    }

    /// 重新启动，换用已经装好的版本；asked 为用户要求的。应用即将退出，因此不返回
    async fn relaunch(&self, parts: &Parts, app: &App, asked: bool) {
        self.phase(UpdatePhase::Installing, 0);
        let (mut guard, version, record) = {
            let core = parts.core.lock().unwrap();
            let Some(ready) = &core.ready else { return };
            (ready.guard.clone(), ready.found.as_ref().map(|found| found.version.clone()).unwrap_or_default(), core.record.clone())
        };
        guard.arguments = arguments(app, asked);
        let (data, course, app) = (parts.data.clone(), parts.course.clone(), app.clone());
        let done = blocking(move || {
            let begun = begin(&course, &data, record, &version);
            if !hand_over(&course) {
                return Ok(());
            }
            // 新的程序已经就位，没有守护也只能如此
            if begun.is_ok() && guard.start().is_ok() { app.shell.quit(&app) } else { app.shell.restart(&app) }
            Ok(())
        });
        let _ = done.await;
        std::future::pending().await
    }

    /// 返回守护者的，新版本已经装好，尚待重新启动；没有的，应用即将退出
    async fn attempt(&self, parts: &Parts, app: &App, offer: &Offer, asked: bool, force: bool) -> Result<Option<Guard>, Problem> {
        let kind = parts.kind.filter(|_| !package::manual(parts.way())).ok_or(Problem::Place)?;
        self.obtain(parts, offer, kind, asked).await?;
        // 下载期间设置与情形可能已经改变。已下载的留待下次，不必重新下载
        if !asked && parts.settings.get().app.updates.mode != UpdateMode::Install {
            return Err(Problem::Busy);
        }
        let around = (parts.around)(app);
        if around.working {
            return Err(Problem::Busy);
        }
        if if asked { around.paused > 0 && !force } else { !around.quiet() } {
            return Err(if asked { Problem::Paused } else { Problem::Busy });
        }
        self.phase(UpdatePhase::Installing, 0);
        let stage = Stage { data: parts.data.clone(), source: parts.source.clone(), record: parts.core.lock().unwrap().record.clone(), kind, offer: offer.clone(), arguments: arguments(app, asked), course: parts.course.clone() };
        let (app, perform) = (app.clone(), parts.perform.clone());
        blocking(move || perform(stage, &app)).await
    }

    /// 下载到 `update/package`；已经下载的不再下载。先写在旁边，核对后才改名。自动下载的，设置改变时随即停止
    async fn obtain(&self, parts: &Parts, offer: &Offer, kind: Kind, asked: bool) -> Result<(), Problem> {
        let path = package_path(&parts.data);
        let (known, given) = (path.clone(), offer.clone());
        if blocking(move || fs::read(known).map_err(|_| Problem::Disk).and_then(|data| manifest::verify(&given, kind, &data))).await.is_ok() {
            return Ok(());
        }
        self.phase(UpdatePhase::Downloading, 0);
        let (data, source, settings, offer, state) = (parts.data.clone(), parts.source.clone(), parts.settings.clone(), offer.clone(), watch::Sender::new(0));
        let mut progress = state.subscribe();
        let work = blocking(move || {
            let partial = path.with_extension("partial");
            let result = guard::folder(&data).map_err(|_| Problem::Disk).and_then(|_| {
                let _ = fs::remove_file(&partial);
                let mut options = fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                let mut file = options.open(&partial).map_err(|_| Problem::Disk)?;
                // 时限随大小而定，每秒 10 KB 的网络也能下载完；没有进展的由各次读取的时限中断
                let total = Duration::from_secs(300 + offer.size / 10_000);
                fetch::get(&source, &offer.url, offer.size, total, &mut file, |received| {
                    let percent = (received * 100 / offer.size) as u32;
                    state.send_if_modified(|known| percent != std::mem::replace(known, percent));
                    asked || settings.get().app.updates.mode == UpdateMode::Install
                })?;
                drop(file);
                manifest::verify(&offer, kind, &fs::read(&partial).map_err(|_| Problem::Disk)?)?;
                fs::rename(&partial, &path).map_err(|_| Problem::Disk)
            });
            let _ = fs::remove_file(&partial);
            result
        });
        tokio::pin!(work);
        loop {
            tokio::select! {
                result = &mut work => return result,
                changed = progress.changed() => {
                    let percent = *progress.borrow_and_update();
                    if changed.is_ok() { self.phase(UpdatePhase::Downloading, percent) } else { return work.await }
                }
            }
        }
    }
}

fn package_path(data: &Path) -> PathBuf {
    data.join("update").join("package")
}

/// 返回是否已写下
fn save(data: &Path, record: &Record) -> bool {
    let written = record.write(data);
    if let Err(error) = &written {
        log::warn!("{}: {error}", record::NAME);
    }
    written.is_ok()
}

/// 等到主线程有应答；应用已不在的为假
async fn responds(app: &WeakApp) -> bool {
    loop {
        let Some(handle) = app.upgrade().map(|app| app.shell.application()) else { return false };
        if let Some(handle) = handle {
            let (done, answer) = tokio::sync::oneshot::channel();
            return handle.run_on_main_thread(move || done.send(()).unwrap_or_default()).is_ok() && answer.await.is_ok();
        }
        // 仍在建立
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// 须在主线程进行：窗口移动时，插件在主线程等候同一把锁
fn save_window(handle: &AppHandle) {
    let (target, (done, saved)) = (handle.clone(), std::sync::mpsc::channel());
    let _ = handle.run_on_main_thread(move || {
        let _ = target.save_window_state(shell::REMEMBERED);
        let _ = done.send(());
    });
    let _ = saved.recv_timeout(Duration::from_secs(2));
}

/// 安装的一步，在后台线程进行
struct Stage {
    data: PathBuf,
    source: Source,
    record: Record,
    kind: Kind,
    offer: Offer,
    /// 新版本启动时的参数；自动安装的不打开窗口
    arguments: Vec<String>,
    course: Arc<Mutex<Course>>,
}

impl Stage {
    /// 失败时应用照常运行。AppImage 换入之后应用即将退出；.deb 装好之后返回守护者，由调用方决定何时重新启动；
    /// 在 Windows 上由安装程序启动后，插件随即结束本进程，不返回
    fn perform(mut self, app: &App) -> Result<Option<Guard>, Problem> {
        let handle = app.shell.application().ok_or(Problem::Place)?;
        // 以将要安装的内容为准，再核对一次
        let package = fs::read(package_path(&self.data)).map_err(|_| Problem::Disk)?;
        manifest::verify(&self.offer, self.kind, &package)?;
        let program = self.kind.program().ok_or(Problem::Place)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let leaving = {
            let (app, handle, stopped, course) = (app.clone(), handle.clone(), stopped.clone(), self.course.clone());
            // 插件随后直接结束本进程，不经过平常的退出，因此在此做完同样的事：记下窗口的位置、恢复已暂停的进程、停止手机服务
            move || {
                save_window(&handle);
                // 用户恰在此时退出的，不启动安装程序：本进程随即结束
                while !hand_over(&course) {
                    std::thread::park();
                }
                stopped.store(true, Ordering::Release);
                app.shell.end(&app);
                handle.cleanup_before_exit();
            }
        };
        let update = package::prepare(&handle, &self.source, self.kind, &self.offer, &package, !self.arguments.is_empty(), leaving)?;
        let guard = guard::prepare(&self.data, &program, &app.paths.phone, self.kind, self.kind.wait(), std::mem::take(&mut self.arguments))?;
        if self.kind == Kind::Deb {
            return update.install(&package).map(|()| Some(guard)).map_err(package::problem);
        }
        self.record.installed = Some(Installed { version: self.offer.version.clone(), changes: self.offer.changes.clone() });
        begin(&self.course, &self.data, self.record.clone(), &self.offer.version)?;
        // 先于替换启动：其后在任何一步中断，都由它使应用重新运行
        guard.start()?;
        if self.kind == Kind::AppImage {
            // 不用插件的：它先移走原来的文件，再直接写在原处，中断时原处没有能够运行的程序
            let placed = package::place(&program, &mut package.as_slice(), || hand_over(&self.course)).map_err(|error| {
                log::warn!("AppImage: {error}");
                package::denied(&error)
            })?;
            if !placed {
                return Err(Problem::Busy);
            }
            app.shell.quit(app);
            return Ok(None);
        }
        if let Err(error) = update.install(&package) {
            let problem = package::problem(error);
            if !stopped.load(Ordering::Acquire) {
                return Err(problem);
            }
            // 各部分已经停止：退出，由守护进程使原来的版本重新运行，届时记下原因
            self.record.pending = Some(Pending { version: self.offer.version.clone(), problem: Some(problem) });
            save(&self.data, &self.record);
            app.shell.quit(app);
        }
        Ok(None)
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, Problem> + Send + 'static) -> Result<T, Problem> {
    tauri::async_runtime::spawn_blocking(work).await.unwrap_or(Err(Problem::Disk))
}

#[cfg(test)]
mod tests;
