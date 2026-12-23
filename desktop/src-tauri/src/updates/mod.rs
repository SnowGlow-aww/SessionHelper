//! 自动更新：定时取得清单，核对后下载，在不打扰人时安装，并在新版本没有起来时退回原来的版本。见 DESIGN.md 第 8.9 节。
//!
//! 规则与 macOS 版的 `Sources/Update/` 相同。[`manifest`] 是不联网的核对，[`fetch`] 取数，[`package`] 经由插件安装，
//! [`guard`] 在应用退出之后使其重新运行，[`record`] 为跨越重新启动的记录。演示、命令行与测试中没有 [`Parts`]，不联网也不安装。

mod fetch;
pub mod guard;
mod manifest;
pub mod package;
pub mod record;

use crate::alerts::Alerts;
use crate::context::{App, Reply, State, WeakApp};
use crate::contract::*;
use crate::files::Paths;
use crate::settings::{in_quiet_hours, Store};
use crate::{shell, t};
use manifest::{Offer, Source};
use package::Kind;
use record::{Installed, Pending, Problem, Record};
use std::fs;
use std::path::PathBuf;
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
    /// 等候安装程序的时限；没有写明时按种类
    wait: Option<Duration>,
}

impl Pace {
    fn usual() -> Self {
        Pace { settle: Duration::from_secs(10), first: Duration::from_secs(120), step: Duration::from_secs(60), interval: 6 * 60 * MINUTE, wait: None }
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
    (source, Pace { settle: second, first: second * 2, step: second, interval: 2000, wait: cfg!(windows).then_some(second * 40) })
}

/// 应用此刻的情形
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Surroundings {
    /// 开着面板或主窗口，其中的对话框也在内
    occupied: bool,
    /// 已暂停的进程数。退出时会恢复它们运行，等于放开失控的进程
    paused: u32,
    /// 正在备份、恢复、导入、重建用量或添加手机
    working: bool,
}

impl Surroundings {
    fn of(app: &App) -> Self {
        Surroundings {
            occupied: app.shell.occupied(),
            paused: app.monitor.state().borrow().paused.iter().map(|item| item.count).sum(),
            working: app.backup.state().borrow().working || app.usage.status().borrow().job.is_some() || app.phone.state().borrow().pairing.is_some(),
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
    /// 测试时代替
    around: fn(&App) -> Surroundings,
    settings: Arc<Store>,
    alerts: Arc<Alerts>,
    core: Mutex<Core>,
    /// 检查与安装不同时进行
    turn: tokio::sync::Mutex<()>,
}

struct Core {
    record: Record,
    offer: Option<Offer>,
    problem: Option<Problem>,
    /// 下次检查的时刻
    due: Millis,
    /// 未能下载的，在此之后再试
    hold: Millis,
}

impl Updates {
    /// 读取记录，并得出上次的更新是否成功。不联网；定时的检查由 [`Updates::run`] 开始
    pub fn open(paths: &Paths, settings: Arc<Store>, alerts: Arc<Alerts>) -> Arc<Self> {
        let (source, pace) = origin();
        Self::build(paths, source, pace, Kind::installed(), settings, alerts, crate::demo::now())
    }

    fn build(paths: &Paths, source: Source, pace: Pace, kind: Option<Kind>, settings: Arc<Store>, alerts: Arc<Alerts>, now: Millis) -> Arc<Self> {
        let mut record = Record::read(&paths.data);
        let before = record.clone();
        let newer = |version: &str| manifest::version(version) > manifest::version(VERSION);
        if record.pending.as_ref().is_some_and(|pending| pending.version == VERSION) {
            record.updated = Some(VERSION.into());
        }
        // 没有换上新版本：安装程序没有完成，或已由守护进程换回
        if let Some(pending) = record.pending.take_if(|pending| pending.version != VERSION).filter(|pending| newer(&pending.version)) {
            record.fail(&pending.version, pending.problem.unwrap_or(Problem::Installer), now);
        }
        record.failure = record.failure.filter(|failure| newer(&failure.version));
        if record != before {
            save(&paths.data, &record);
        }
        let problem = record.failure.as_ref().map(|failure| failure.problem);
        let state = UpdateState { version: VERSION.into(), way: package::way(kind), phase: UpdatePhase::Idle, progress: 0, last: None, problem: None, available: None, installed: None };
        let parts = Parts {
            data: paths.data.clone(),
            source,
            pace,
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            kind,
            around: Surroundings::of,
            settings,
            alerts,
            core: Mutex::new(Core { record, offer: None, problem, due: 0, hold: 0 }),
            turn: tokio::sync::Mutex::default(),
        };
        let this = Arc::new(Updates { state: State::new(state), parts: Some(parts) });
        this.tell();
        this
    }

    pub fn demo() -> Arc<Self> {
        Arc::new(Updates { state: State::new(crate::demo::updates()), parts: None })
    }

    pub fn state(&self) -> watch::Receiver<Arc<UpdateState>> {
        self.state.watch()
    }

    /// 各部分建立之后调用一次：确认本版能够运行，此后定时检查
    pub fn run(self: &Arc<Self>, app: WeakApp) {
        let Some(pace) = self.parts.as_ref().map(|parts| parts.pace.clone()) else { return };
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(pace.settle).await;
            this.settle();
            this.announce(crate::demo::now());
            tokio::time::sleep(pace.first.saturating_sub(pace.settle)).await;
            loop {
                let Some(app) = app.upgrade() else { return };
                // 休眠的时间也计入，唤醒后随即补上
                this.step(&app, crate::demo::now()).await;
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

    /// 本版已正常运行，守护进程随即离开。退出时同样调用：刚启动即退出的，也说明能够运行
    pub fn settle(&self) {
        let Some(parts) = &self.parts else { return };
        let mut core = parts.core.lock().unwrap();
        if core.record.pending.as_ref().is_some_and(|pending| pending.version == VERSION) {
            let next = Record { pending: None, ..core.record.clone() };
            // 没有写下的，稍后再试：守护进程只看文件
            if save(&parts.data, &next) {
                core.record = next;
            }
        }
    }

    /// 刚更新到本版的，通知一次；免打扰时段内留待以后
    fn announce(&self, now: Millis) {
        let Some(parts) = self.parts.as_ref().filter(|parts| !in_quiet_hours(&parts.settings.get().app.alerts, now)) else { return };
        let mut core = parts.core.lock().unwrap();
        let Some(version) = core.record.updated.take() else { return };
        save(&parts.data, &core.record);
        drop(core);
        let (title, body) = crate::i18n::as_application(|| (t!("已更新到 {0}", version), t!("更新内容见“设置 › 通用”。")));
        parts.alerts.plain("update", title, body, false);
    }

    fn tell(&self) {
        let Some(parts) = &self.parts else { return };
        let core = parts.core.lock().unwrap();
        let available = core.offer.as_ref().map(|offer| UpdateNotes { version: offer.version.clone(), date: offer.date, changes: offer.changes.clone() });
        let installed = core.record.installed.as_ref().filter(|installed| installed.version == VERSION).map(|installed| UpdateNotes { version: installed.version.clone(), date: None, changes: installed.changes.clone() });
        let (last, problem, way) = (core.record.last, core.problem, package::way(parts.kind));
        drop(core);
        let problem = problem.map(|problem| crate::i18n::as_application(|| problem.text()));
        self.state.change(|state| (state.last, state.problem, state.way, state.available, state.installed) = (last, problem, way, available, installed));
    }

    fn phase(&self, phase: UpdatePhase, progress: u32) {
        self.state.change(|state| (state.phase, state.progress) = (phase, progress));
    }

    /// 每分钟一次
    async fn step(&self, app: &App, now: Millis) {
        let Some(parts) = &self.parts else { return };
        // 正在检查或安装的，下次再看
        let Ok(_turn) = parts.turn.try_lock() else { return };
        self.settle();
        self.announce(now);
        let options = parts.settings.get();
        let silent = in_quiet_hours(&options.app.alerts, now);
        let due = {
            let core = parts.core.lock().unwrap();
            if core.record.pending.is_none() {
                guard::discard(&parts.data, core.offer.is_none());
                // 每次运行只看一次
                if core.due == 0 {
                    leftovers();
                }
            }
            // 时钟曾被调快时，下次检查可能在很久之后
            now >= core.due || core.due - now > parts.pace.interval
        };
        let mode = options.app.updates.mode;
        if mode == UpdateMode::Off {
            return;
        }
        if due {
            self.look(parts, now, true).await;
        }
        let (offer, ready, exhausted) = {
            let core = parts.core.lock().unwrap();
            let Some(offer) = core.offer.clone() else { return };
            let failures = core.record.failures(&offer.version) as usize;
            let after = failures.checked_sub(1).and_then(|index| DELAYS.get(index)).zip(core.record.failure.as_ref()).map_or(0, |(delay, failure)| failure.at + delay);
            (offer, now >= after.max(core.hold), failures > DELAYS.len())
        };
        if mode == UpdateMode::Install && !exhausted && self.state.get().way == UpdateWay::Quiet {
            if ready && (parts.around)(app).quiet() {
                self.carry_out(parts, app, &offer, false, false).await;
            }
        } else if !silent {
            self.remind(parts, &offer.version, exhausted);
        }
    }

    /// 每个版本只提醒一次
    fn remind(&self, parts: &Parts, version: &str, exhausted: bool) {
        let mut core = parts.core.lock().unwrap();
        if core.record.announced.as_deref() == Some(version) {
            return;
        }
        core.record.announced = Some(version.into());
        save(&parts.data, &core.record);
        drop(core);
        let elsewhere = exhausted || package::manual(self.state.get().way);
        crate::i18n::as_application(|| {
            let body = if elsewhere { t!("点按前往下载页。") } else { t!("可在“设置 › 通用”中更新。") };
            parts.alerts.linked("update", t!("{0} 可用", format!("Sessions Helper {version}")), body, elsewhere.then_some(PAGE));
        });
    }

    /// 取得清单。quietly 为定时检查：失败时不显示原因，稍后再试
    async fn look(&self, parts: &Parts, now: Millis, quietly: bool) {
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
            let given = fetch::get(&source, &url, manifest::MAXIMUM_MANIFEST, Duration::from_secs(60), &mut data, |_| ());
            given.map_err(|problem| if problem == Problem::Package { Problem::Feed } else { problem })?;
            manifest::read(&data, &source, VERSION, &platform, kind)
        });
        let found = found.await;
        {
            let mut core = parts.core.lock().unwrap();
            match found {
                Ok(offer) => {
                    // 先前安装失败的原因仍然成立时，继续显示
                    core.problem = core.record.failure.as_ref().filter(|failure| offer.as_ref().is_some_and(|offer| offer.version == failure.version)).map(|failure| failure.problem);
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
        self.look(parts, crate::demo::now(), false).await;
        Ok(())
    }

    /// 立即更新，不等候窗口关闭；进展见状态。有已暂停的进程而没有写明 force 的不进行，返回其数量，由页面说明后果并确认
    pub fn install(self: &Arc<Self>, app: &App, force: bool) -> Reply<u32> {
        let Some(parts) = &self.parts else { return Ok(0) };
        let offer = parts.core.lock().unwrap().offer.clone().ok_or_else(ErrorInfo::not_found)?;
        if package::manual(self.state.get().way) {
            return Err(ErrorInfo::unsupported());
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
            this.carry_out(parts, &app, &offer, true, force).await;
        });
        Ok(0)
    }

    /// 下载、核对并安装。成功后应用退出，由新版本接替；asked 为用户要求的，不等候窗口关闭
    async fn carry_out(&self, parts: &Parts, app: &App, offer: &Offer, asked: bool, force: bool) {
        parts.core.lock().unwrap().problem = None;
        self.tell();
        let Err(problem) = self.attempt(parts, app, offer, asked, force).await else {
            // 应用即将退出。此时不可再改动记录，也不可删去守护进程所用的文件，因此不放开 turn
            return std::future::pending().await;
        };
        log::warn!("更新到 {}：{problem:?}", offer.version); // 不译
        let now = crate::demo::now();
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

    async fn attempt(&self, parts: &Parts, app: &App, offer: &Offer, asked: bool, force: bool) -> Result<(), Problem> {
        let kind = parts.kind.filter(|kind| !package::manual(package::way(Some(*kind)))).ok_or(Problem::Place)?;
        self.obtain(parts, offer, kind).await?;
        // 下载期间情形可能已经改变。已下载的留待下次，不必重新下载
        let around = (parts.around)(app);
        if around.working {
            return Err(Problem::Busy);
        }
        if if asked { around.paused > 0 && !force } else { !around.quiet() } {
            return Err(if asked { Problem::Paused } else { Problem::Busy });
        }
        self.phase(UpdatePhase::Installing, 0);
        let stage = Stage { data: parts.data.clone(), source: parts.source.clone(), wait: parts.pace.wait.unwrap_or(kind.wait()), record: parts.core.lock().unwrap().record.clone(), kind, offer: offer.clone(), background: !asked };
        let app = app.clone();
        blocking(move || stage.perform(&app)).await
    }

    /// 下载到 `update/package`；已经下载的不再下载。先写在旁边，核对后才改名
    async fn obtain(&self, parts: &Parts, offer: &Offer, kind: Kind) -> Result<(), Problem> {
        let path = package_path(&parts.data);
        let (known, given) = (path.clone(), offer.clone());
        if blocking(move || fs::read(known).map_err(|_| Problem::Disk).and_then(|data| manifest::verify(&given, kind, &data))).await.is_ok() {
            return Ok(());
        }
        self.phase(UpdatePhase::Downloading, 0);
        let (data, source, offer, state) = (parts.data.clone(), parts.source.clone(), offer.clone(), watch::Sender::new(0));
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
                fetch::get(&source, &offer.url, offer.size, Duration::from_secs(1800), &mut file, |received| {
                    let percent = (received * 100 / offer.size) as u32;
                    state.send_if_modified(|known| percent != std::mem::replace(known, percent));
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

fn package_path(data: &std::path::Path) -> PathBuf {
    data.join("update").join("package")
}

/// 返回是否已写下
fn save(data: &std::path::Path, record: &Record) -> bool {
    let written = record.write(data);
    if let Err(error) = &written {
        log::warn!("{}: {error}", record::NAME);
    }
    written.is_ok()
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

/// 插件把安装程序写入系统的临时文件夹，启动之后本进程随即退出，没有机会删除，因此由更新后的应用删去
fn leftovers() {
    if cfg!(windows) {
        for entry in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("Sessions Helper-") && name.contains("-updater-") {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// 安装的一步，在后台线程进行
struct Stage {
    data: PathBuf,
    source: Source,
    wait: Duration,
    record: Record,
    kind: Kind,
    offer: Offer,
    /// 新版本启动时不打开窗口
    background: bool,
}

impl Stage {
    /// 失败时应用照常运行。成功后应用即将退出；在 Windows 上由安装程序启动后，插件随即结束本进程，不返回
    fn perform(mut self, app: &App) -> Result<(), Problem> {
        let handle = app.shell.application().ok_or(Problem::Place)?;
        // 以将要安装的内容为准，再核对一次
        let package = fs::read(package_path(&self.data)).map_err(|_| Problem::Disk)?;
        manifest::verify(&self.offer, self.kind, &package)?;
        let program = self.kind.program().ok_or(Problem::Place)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let leaving = {
            let (app, handle, stopped) = (app.clone(), handle.clone(), stopped.clone());
            // 插件随后直接结束本进程，不经过平常的退出，因此在此做完同样的事：记下窗口的位置、恢复已暂停的进程、停止手机服务
            move || {
                stopped.store(true, Ordering::Release);
                save_window(&handle);
                app.shell.end(&app);
                handle.cleanup_before_exit();
            }
        };
        let update = package::prepare(&handle, &self.source, self.kind, &self.offer, &package, self.background, leaving)?;
        let guard = guard::prepare(&self.data, &program, self.kind, self.wait, self.background)?;
        self.record.pending = Some(Pending { version: self.offer.version.clone(), problem: None });
        self.record.installed = Some(Installed { version: self.offer.version.clone(), changes: self.offer.changes.clone() });
        self.record.write(&self.data).map_err(|_| Problem::Disk)?;

        if cfg!(windows) {
            guard.start()?;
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
            return Ok(());
        }
        if guard.start().is_err() {
            // 新的程序已经就位，只是没有守护
            app.shell.restart(app);
            return Ok(());
        }
        app.shell.quit(app);
        Ok(())
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, Problem> + Send + 'static) -> Result<T, Problem> {
    tauri::async_runtime::spawn_blocking(work).await.unwrap_or(Err(Problem::Disk))
}

#[cfg(test)]
mod tests;
