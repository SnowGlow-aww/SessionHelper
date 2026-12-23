//! 备份与恢复。移植自原版 `Live/Backup.swift`、`BackupModel.swift`，见 DESIGN.md 第 4 节。
//!
//! [`archive`] 建立、列出与核对备份文件，[`restore`] 在启动时换入，[`Backups`] 定期备份并持有页面所见的状态。

pub mod archive;
pub mod restore;

pub use restore::{confirm_restore, finish_restore, undo_restore};

use crate::alerts::Alerts;
use crate::context::{Reply, State};
use crate::contract::{BackupItem, BackupSchedule, BackupState, ErrorCode, ErrorInfo, Language, Millis, SettingsState};
use crate::files::{self, Paths};
use crate::settings::Store;
use crate::sys::System;
use crate::t;
use crate::usage::Usage;
use archive::{Contents, Problem, Vault};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// 上次备份的时刻与失败的原因，重新启动后仍然显示
const RECORD: &str = "backup.json";

/// 最近一次操作的结果。文字在显示时写成，因此随界面语言改变；原因为当时的文字
#[derive(Clone, Debug, PartialEq)]
enum Report {
    Done,
    Failed(String),
    Restored,
    /// 原因，与原有的文件未能移回时所在的文件夹
    RestoreFailed(String, Option<String>),
    Unreadable(String),
}

impl Report {
    fn text(&self) -> String {
        match self {
            Report::Done => t!("备份完成"),
            Report::Failed(reason) => t!("备份失败：{0}", reason),
            Report::Restored => t!("已从备份恢复，原有的数据保留在数据文件夹的“恢复前”文件夹中"),
            Report::RestoreFailed(reason, None) => t!("恢复失败：{0}", reason),
            Report::RestoreFailed(reason, Some(folder)) => t!("恢复失败：{0}。部分原有的数据仍在数据文件夹的“{1}”中，可退出应用后手动移回", reason, folder),
            Report::Unreadable(reason) => t!("无法读取备份文件夹：{0}", reason),
        }
    }

    fn failed(&self) -> bool {
        !matches!(self, Report::Done | Report::Restored)
    }
}

struct Parts {
    data: PathBuf,
    home: PathBuf,
    /// 本机的子文件夹名
    machine: String,
    settings: Arc<Store>,
    usage: Arc<Usage>,
    alerts: Arc<Alerts>,
    report: Mutex<Option<Report>>,
    /// 自动备份失败后，一小时之内不再尝试
    retry_after: Mutex<Millis>,
    /// 正在备份或恢复
    turn: AtomicBool,
}

pub struct Backups {
    state: State<BackupState>,
    /// 演示时没有
    parts: Option<Parts>,
}

/// 占用期间不开始另一次备份或恢复
struct Turn<'a>(&'a Backups, bool);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        if let Some(parts) = self.0.parts.as_ref().filter(|_| !self.1) {
            parts.turn.store(false, Ordering::Release);
            self.0.state.change(|state| state.working = false);
        }
    }
}

impl Backups {
    /// 按 `backups.schedule` 自动备份：启动一分钟后首次检查，此后每十分钟一次；未选文件夹时不进行。首次失败时通知
    pub fn start(system: &System, paths: &Paths, settings: Arc<Store>, usage: Arc<Usage>, alerts: Arc<Alerts>) -> Arc<Self> {
        let this = Self::open(archive::machine_name(&system.host.device(), &system.host.machine()), paths, settings, usage, alerts, restore::outcome());
        let weak = Arc::downgrade(&this);
        tauri::async_runtime::spawn(async move {
            // 启动后稍候再检查，避开首次扫描
            tokio::time::sleep(Duration::from_secs(60)).await;
            while let Some(this) = weak.upgrade() {
                this.run_if_due(crate::demo::now()).await;
                drop(this);
                tokio::time::sleep(Duration::from_secs(600)).await;
            }
        });
        let (weak, mut settings) = (Arc::downgrade(&this), this.parts.as_ref().unwrap().settings.watch());
        tauri::async_runtime::spawn(async move {
            let mut known: Option<(String, Language)> = None;
            loop {
                let now = { let value = settings.borrow_and_update(); (value.app.backups.folder.clone(), value.language) };
                let Some(this) = weak.upgrade() else { return };
                if known.as_ref() != Some(&now) {
                    known = Some(now);
                    this.refresh().await;
                }
                drop(this);
                if settings.changed().await.is_err() {
                    return;
                }
            }
        });
        this
    }

    /// 只建立对象，不启动定时的检查。outcome 为本次启动时换入备份的结果
    fn open(machine: String, paths: &Paths, settings: Arc<Store>, usage: Arc<Usage>, alerts: Arc<Alerts>, outcome: Option<restore::Outcome>) -> Arc<Self> {
        let record = files::object(&paths.data.join(RECORD)).unwrap_or_default();
        let failure = record.get("error").and_then(Value::as_str).map(|reason| Report::Failed(reason.into()));
        let report = match outcome {
            Some(restore::Outcome::Restored) => Some(Report::Restored),
            Some(restore::Outcome::Failed(reason, folder)) => Some(Report::RestoreFailed(reason, folder)),
            None => failure,
        };
        let state = BackupState { ready: false, working: false, last: record.get("last").and_then(Value::as_i64), message: None, failed: false, unreadable: false, items: vec![] };
        let parts = Parts { data: paths.data.clone(), home: paths.home.clone(), machine, settings, usage, alerts, report: Mutex::new(report), retry_after: Mutex::new(0), turn: AtomicBool::new(false) };
        let this = Arc::new(Backups { state: State::new(state), parts: Some(parts) });
        this.tell(None);
        this
    }

    pub fn demo() -> Arc<Self> {
        Arc::new(Backups { state: State::new(crate::demo::backup()), parts: None })
    }

    pub fn state(&self) -> watch::Receiver<Arc<BackupState>> {
        self.state.watch()
    }

    /// 备份文件夹；尚未选定时为 `None`
    pub fn folder(&self) -> Option<PathBuf> {
        let parts = self.parts.as_ref()?;
        let folder = parts.settings.get().app.backups.folder.trim().to_string();
        Some(files::expand(&folder, &parts.home)).filter(|path| !folder.is_empty() && path.is_absolute())
    }

    fn vault(&self) -> Reply<Vault> {
        match (&self.parts, self.folder()) {
            (Some(parts), Some(folder)) => Ok(Vault { data: parts.data.clone(), folder, machine: parts.machine.clone() }),
            _ => Err(ErrorInfo::new(ErrorCode::Disabled, t!("请先选择备份文件夹"))),
        }
    }

    fn take_turn(&self) -> Reply<Turn<'_>> {
        if self.parts.as_ref().is_some_and(|parts| parts.turn.swap(true, Ordering::AcqRel)) {
            return Err(ErrorInfo::busy());
        }
        self.state.change(|state| state.working = true);
        Ok(Turn(self, false))
    }

    /// 更新结果的说明；report 为 `None` 时只按当前语言重写
    fn tell(&self, report: Option<Report>) {
        let Some(parts) = &self.parts else { return };
        let mut current = parts.report.lock().unwrap();
        if report.is_some() {
            *current = report;
        }
        // 由后台的检查得出，不受应答手机时所用的语言影响
        let text = current.as_ref().map(|report| (crate::i18n::as_application(|| report.text()), report.failed()));
        drop(current);
        let ready = self.folder().is_some();
        self.state.change(|state| {
            state.ready = ready;
            (state.message, state.failed) = text.map_or((None, false), |(text, failed)| (Some(text), failed));
        });
    }

    /// 重新列出已有的备份
    pub async fn refresh(&self) {
        let Some(parts) = &self.parts else { return };
        let Ok(vault) = self.vault() else {
            self.state.change(|state| (state.items, state.unreadable) = (vec![], false));
            return self.tell(None);
        };
        let listed = blocking(move || vault.list().map(|items| items.into_iter().map(|item| shown(&vault, item)).collect::<Vec<_>>())).await;
        match listed.and_then(|items| items.map_err(Problem::from)) {
            Ok(items) => {
                self.state.change(|state| (state.items, state.unreadable) = (items, false));
                // 已能读取，先前的说明不再成立
                let mut report = parts.report.lock().unwrap();
                if matches!(*report, Some(Report::Unreadable(_))) {
                    *report = None;
                }
                drop(report);
                self.tell(None);
            }
            Err(Problem(reason)) => {
                self.state.change(|state| (state.items, state.unreadable) = (vec![], true));
                self.tell(Some(Report::Unreadable(reason)));
            }
        }
    }

    /// 立即备份；正在进行时为 `Busy`，尚未选定文件夹时为 `Disabled`，此外的结果见状态
    pub async fn create(&self) -> Reply<()> {
        let Some(parts) = &self.parts else {
            self.state.change(|state| state.last = Some(crate::demo::now()));
            return Ok(());
        };
        let (vault, turn) = (self.vault()?, self.take_turn()?);
        let (options, settings, usage, now) = (parts.settings.get().app.backups.clone(), parts.settings.export(), parts.usage.clone(), crate::demo::now());
        let result = blocking(move || {
            let contents = Contents { settings: options.settings, usage: options.usage, history: options.history };
            // 在扫描之外的时间进行，以免复制数据库时互相等待
            let path = tauri::async_runtime::block_on(usage.exclusive(|| vault.create(contents, &settings, now)))?;
            // 备份已经建立；旧的没有清理成功，不算作失败
            if let Err(error) = vault.prune(options.keep.max(1) as usize, &path) {
                log::warn!("清理旧备份：{error}"); // 不译
            }
            Ok(())
        });
        let failure = result.await.and_then(|result| result).err().map(|Problem(reason)| reason);
        if failure.is_none() {
            self.state.change(|state| state.last = Some(now));
        }
        let record = json!({ "last": self.state.get().last, "error": failure });
        if let Err(error) = files::replace(&parts.data.join(RECORD), format!("{record:#}\n").as_bytes()) {
            log::warn!("{RECORD}: {error}");
        }
        self.tell(Some(failure.map_or(Report::Done, Report::Failed)));
        drop(turn);
        self.refresh().await;
        Ok(())
    }

    /// 到了时间即备份一次
    async fn run_if_due(&self, now: Millis) {
        let Some(parts) = &self.parts else { return };
        let options = parts.settings.get().app.backups.clone();
        let Some(interval) = interval(options.schedule).filter(|_| options.settings || options.usage || options.history) else { return };
        // 时钟曾被调快时，上次备份的时间可能晚于现在
        if self.state.get().last.is_some_and(|last| last <= now && now - last < interval) || now < *parts.retry_after.lock().unwrap() {
            return;
        }
        let failed = |report: &Option<Report>| matches!(report, Some(Report::Failed(_)));
        let known = failed(&parts.report.lock().unwrap());
        if self.create().await.is_err() || !failed(&parts.report.lock().unwrap()) {
            return;
        }
        *parts.retry_after.lock().unwrap() = now + 3_600_000;
        if let Some(message) = self.state.get().message.clone().filter(|_| !known) {
            parts.alerts.plain("backup", crate::i18n::as_application(|| t!("自动备份失败")), message, false);
        }
    }

    /// 准备恢复：核对备份并放入 `restore-pending/`，其中的设置一并在下次启动时换入，此前不作任何更改。成功后由调用方重新启动应用
    pub async fn prepare_restore(&self, id: &str) -> Reply<()> {
        let Some(parts) = &self.parts else {
            return if self.state.get().items.iter().any(|item| item.id == id) { Ok(()) } else { Err(ErrorInfo::not_found()) };
        };
        let (vault, mut turn) = (self.vault()?, self.take_turn()?);
        let (id, present, home) = (id.to_string(), parts.settings.get(), parts.home.clone());
        let result = blocking(move || {
            // 页面给出的只用于在重新列出的备份中查找，不当作路径
            let Some(item) = vault.list()?.into_iter().find(|item| item.id == id) else { return Ok(false) };
            let contents = Contents { settings: true, usage: true, history: true };
            vault.prepare(&item, contents, &vault.data.join(restore::PENDING), |settings| adapt(settings, &present, &home))?;
            Ok(true)
        });
        match result.await.and_then(|result| result) {
            Ok(true) => {
                // 随即重新启动，其间不再接受其他操作
                turn.1 = true;
                Ok(())
            }
            Ok(false) => Err(ErrorInfo::not_found()),
            Err(Problem(reason)) => Err(ErrorInfo::new(ErrorCode::Io, t!("恢复失败：{0}", reason))),
        }
    }
}

/// 备份可能来自另一台电脑。数据文件夹在本机不存在的，改用默认位置；备份文件夹一律沿用现在的：刚从其中恢复，
/// 也不应由备份文件决定今后把数据写往何处。没有写明保留天数的同样沿用，缩短它会清除较早的明细
fn adapt(settings: &mut Value, present: &SettingsState, home: &Path) {
    let folder = settings["app"]["tools"]["claudeFolder"].as_str().unwrap_or_default().trim().to_string();
    // 网络位置只要核对就会连接，因此除非与现在的相同，不予采用
    let remote = folder.starts_with(r"\\") || folder.starts_with("//");
    let usable = || { let path = files::expand(&folder, home); path.is_absolute() && path.is_dir() };
    if !folder.is_empty() && folder != present.app.tools.claude_folder && (remote || !usable()) {
        settings["app"]["tools"]["claudeFolder"] = "".into();
    }
    if !settings["app"]["backups"].is_object() {
        settings["app"]["backups"] = json!({});
    }
    settings["app"]["backups"]["folder"] = present.app.backups.folder.clone().into();
    if settings["usage"].is_object() && settings["usage"].get("retainDays").is_none() {
        settings["usage"]["retainDays"] = present.usage.retain_days.into();
    }
    // 没有用量设置的，保留现在的
    if !settings["usage"].is_object() {
        settings["usage"] = json!(present.usage);
    }
}

fn shown(vault: &Vault, item: archive::Item) -> BackupItem {
    let machine = item.machine.as_deref().filter(|_| !vault.is_local(&item)).map(|machine| archive::machine_title(machine).to_string());
    BackupItem { id: item.id, at: item.at, size: item.size, machine }
}

fn interval(schedule: BackupSchedule) -> Option<Millis> {
    match schedule {
        BackupSchedule::Off => None,
        BackupSchedule::Hourly => Some(3_600_000),
        BackupSchedule::Daily => Some(86_400_000),
        BackupSchedule::Weekly => Some(604_800_000),
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Problem> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|error| Problem(error.to_string()))
}

#[cfg(test)]
mod tests;
