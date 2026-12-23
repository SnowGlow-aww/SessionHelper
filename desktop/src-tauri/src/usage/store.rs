//! 用量数据的入口：打开数据库、定期扫描会话日志，以及各项操作。界面以 `UsageStatus::revision` 为依据重新取数。
//! 移植自原版 `UsageStore.swift`、`UsageBackgroundTasks.swift`、`PricingModel.swift` 与 `UsageSettingsModel`。
//!
//! 扫描、维护、导入与重建在同一条低优先级的线程中依次进行（[`Usage::on_worker`]）；查询与联网在 Tauri 的阻塞线程池中。

use super::buckets::Calendar;
use super::client::{Client, Core, Scope, SyncConfig, Synced};
use super::rates::Rates;
use super::web::{self, Fetch};
use super::{catalog, cc_switch, demo, format, model, pricing, rates};
use crate::context::{Reply, State};
use crate::contract::*;
use crate::files::Paths;
use crate::settings::Store;
use crate::sources::SessionNames;
use crate::{backup, i18n, t};
use chrono::{Local, NaiveDate};
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

/// 今日用量，供托盘使用；文字由 `format` 写成。费用为美元
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Today {
    pub cost: f64,
    pub tokens: u64,
    pub requests: u64,
    /// 没有可缓存的输入时为 None
    pub hit_rate: Option<f64>,
}

const MINUTE: Millis = 60_000;
const HOUR: Millis = 60 * MINUTE;
/// 目录载入后保留多久，各处共用
const CATALOG_AGE: Millis = HOUR;
/// 联网失败后隔多久再试；不提示，继续使用已有的汇率与价格
const RETRY: Millis = HOUR;
/// 用量页打开时每隔几秒就会扫描一次，同步设置不必每次都读取
const CATALOG_CHECK: Millis = 5 * MINUTE;
/// 不自动扫描时，汇率与价格仍按此间隔检查
const UPKEEP: Millis = 30 * MINUTE;
/// 已读取的内容在数据没有改变时可以重复使用多久；更换指标不必再次查询
const DATA_AGE: Millis = MINUTE;
const DATA_COUNT: usize = 4;

type Job = Box<dyn FnOnce(&Usage) + Send>;

pub struct Usage {
    me: Weak<Usage>,
    /// 数据库无法打开时为原因
    client: Result<Client, String>,
    settings: Arc<Store>,
    paths: Paths,
    demo: bool,
    fetch: Fetch,
    calendar: Calendar<Local>,
    clock: Box<dyn Fn() -> Millis + Send + Sync>,
    /// 逐级调整保留天数时，等到不再改动才清理
    prune_delay: Millis,
    status: State<UsageStatus>,
    catalog: State<CatalogState>,
    /// 扫描线程；演示与测试时没有，改在阻塞线程池中执行
    worker: Option<Sender<Job>>,
    /// 扫描、维护、导入、重建与备份依次进行
    turn: Arc<tokio::sync::Mutex<()>>,
    /// 目录依次载入：后来的等到先前的完成，直接取用其结果
    loading: tokio::sync::Mutex<()>,
    names: Mutex<Option<(String, SessionNames)>>,
    /// 几个线程可能同时更新状态，因此由所依据的内容到写入须一并进行，否则较早的会盖过较新的。
    /// 三者依次为：写入状态、按设置更新、由数据库或文件重新读取。只可按 reading → applying → editing → inner 的次序取得
    editing: Mutex<()>,
    applying: Mutex<()>,
    reading: Mutex<()>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    viewers: HashSet<String>,
    /// 下一次扫描、清理与检查汇率价格的时刻
    next_scan: Option<Millis>,
    next_prune: Option<Millis>,
    next_upkeep: Option<Millis>,
    maintained_on: Option<NaiveDate>,
    today: Option<Today>,
    today_on: Option<NaiveDate>,
    /// 已据以更新过状态的设置
    applied: Option<Arc<SettingsState>>,
    /// 同类操作同一时刻只进行一个
    busy: HashSet<Work>,
    next_rates: Millis,
    next_catalog: Millis,
    models: Option<(CatalogSource, Millis, Arc<Vec<catalog::Model>>)>,
    offer: Option<cc_switch::Options>,
    data: VecDeque<Kept>,
}

struct Kept {
    query: UsageQuery,
    revision: u32,
    at: Millis,
    data: Arc<model::Data>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Work {
    Scan,
    Rebuild,
    Import,
    Rates,
    Catalog,
    /// 到期后的自动更新
    Background,
}

/// 释放时表示该操作已结束。随操作移入执行它的线程，发起者不再等待时仍然有效
struct Busy(Weak<Usage>, Work);

impl Drop for Busy {
    fn drop(&mut self) {
        if let Some(usage) = self.0.upgrade() {
            usage.inner().busy.remove(&self.1);
            usage.show_work();
        }
    }
}

/// 某一线程 panic 后仍可继续使用
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

// ───────────── 建立 ─────────────

impl Usage {
    /// 打开 `usage.db`，并建立低优先级的扫描线程（扫描、维护、导入与重建依次进行）。
    /// 恢复的数据库无法打开时换回原有的（[`crate::backup::undo_restore`]）；仍打不开时 `UsageStatus::available` 为假并附原因。
    pub fn start(paths: &Paths, settings: Arc<Store>) -> Arc<Self> {
        let file = paths.data.join("usage.db");
        let mut problem = None;
        let opened = Core::open(&file).or_else(|reason| {
            // 恢复的数据库无法打开：换回原有的再试一次
            if !backup::undo_restore(paths) {
                return Err(reason);
            }
            problem = Some(t!("恢复的备份无法使用，已换回原有数据：{0}", reason));
            Core::open(&file)
        });
        let client = opened.map(|core| Client(Arc::new(core))).map_err(|reason| t!("无法打开用量数据库：{0}", reason));
        match &client {
            Ok(_) => backup::confirm_restore(paths),
            Err(reason) => problem = Some(reason.clone()),
        }
        let (sender, jobs) = std::sync::mpsc::channel();
        let usage = Self::build(Parts { client, settings, paths: paths.clone(), demo: false, fetch: web::network(), calendar: Calendar::current(), clock: Box::new(crate::demo::now), worker: Some(sender), prune_delay: 3000 }, problem);
        usage.schedule(true);
        let this = Arc::downgrade(&usage);
        let started = std::thread::Builder::new().name("usage".into()).spawn(move || work(&this, &jobs));
        if let Err(error) = started {
            log::error!("usage: {error}");
        }
        usage
    }

    /// 演示：不打开数据库，也不联网
    pub fn demo(settings: Arc<Store>) -> Arc<Self> {
        let (calendar, now, shift) = demo::today();
        let client = Ok(Client(Arc::new(demo::Demo::new(calendar, now, shift))));
        let fetch: Fetch = Arc::new(|_| Err(String::new()));
        let usage = Self::build(Parts { client, settings, paths: Paths::demo(), demo: true, fetch, calendar, clock: Box::new(move || now), worker: None, prune_delay: 0 }, None);
        let known = crate::demo::usage_status();
        usage.edit(|status| (status.last_sync, status.last_result, status.cc_switch) = (known.last_sync, known.last_result, known.cc_switch));
        usage.edit_catalog(|state| state.count = catalog::demo().len() as u32);
        usage
    }

    fn build(parts: Parts, problem: Option<String>) -> Arc<Self> {
        let Parts { client, settings, paths, demo, fetch, calendar, clock, worker, prune_delay } = parts;
        let now = settings.get();
        let status = UsageStatus {
            revision: 1,
            available: client.is_ok(),
            first_scan: false,
            syncing: false,
            last_sync: None,
            last_result: None,
            problem,
            job: None,
            money: format::money(&now.usage),
            rate: RateStatus { fetched_at: now.usage.rate_at(), provider: now.usage.rate_provider.clone(), problem: None },
            today: vec![],
            cc_switch: cc_switch::available(&paths),
        };
        let nothing = CatalogState {
            config: CatalogConfig { source: CatalogSource::ModelsDev, auto_sync: false, include_common: true, selected: vec![], excluded: vec![] },
            last_sync: None,
            problem: None,
            loading: false,
            syncing: false,
            count: 0,
        };
        let usage = Arc::new_cyclic(|me| Usage {
            me: me.clone(),
            client,
            settings,
            paths,
            demo,
            fetch,
            calendar,
            clock,
            prune_delay,
            status: State::new(status),
            catalog: State::new(nothing),
            worker,
            turn: Arc::default(),
            loading: Default::default(),
            names: Mutex::default(),
            editing: Mutex::default(),
            applying: Mutex::default(),
            reading: Mutex::default(),
            inner: Mutex::new(Inner { applied: Some(now), ..Default::default() }),
        });
        usage.refresh_today();
        let _ = usage.reload_catalog();
        usage.follow_settings();
        usage
    }

    /// 设置改变后随之更新：手机、导入与其他页面所作的同样如此
    fn follow_settings(&self) {
        let (this, mut settings) = (self.me.clone(), self.settings.watch());
        tauri::async_runtime::spawn(async move {
            while settings.changed().await.is_ok() {
                let Some(usage) = this.upgrade() else { return };
                usage.apply_settings();
            }
        });
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    fn now(&self) -> Millis {
        (self.clock)()
    }

    fn today_date(&self) -> NaiveDate {
        self.calendar.local(self.now() / 1000).date()
    }

    fn client(&self) -> Result<&Client, String> {
        self.client.as_ref().map_err(String::clone)
    }
}

struct Parts {
    client: Result<Client, String>,
    settings: Arc<Store>,
    paths: Paths,
    demo: bool,
    fetch: Fetch,
    calendar: Calendar<Local>,
    clock: Box<dyn Fn() -> Millis + Send + Sync>,
    worker: Option<Sender<Job>>,
    prune_delay: Millis,
}

// ───────────── 状态 ─────────────

impl Usage {
    pub fn status(&self) -> watch::Receiver<Arc<UsageStatus>> {
        self.status.watch()
    }

    /// 今日用量；没有读到时为 `None`。随 `status` 的 revision 与日期改变
    pub fn today(&self) -> Option<Today> {
        self.inner().today
    }

    fn edit(&self, change: impl FnOnce(&mut UsageStatus)) {
        let _editing = lock(&self.editing);
        self.status.change(change);
    }

    fn edit_catalog(&self, change: impl FnOnce(&mut CatalogState)) {
        let _editing = lock(&self.editing);
        self.catalog.change(change);
    }

    /// 数据或价格已改变
    fn bump(&self) {
        self.refresh_today();
        self.edit(|status| status.revision = status.revision.wrapping_add(1));
    }

    /// 重新读取今日的合计，并写成面板标题旁的文字。会阻塞
    fn refresh_today(&self) {
        let _reading = lock(&self.reading);
        let day = self.today_date();
        let (start, end) = model::resolve(&UsageRange::Today, self.now(), &self.calendar);
        let summary = self.client().and_then(|client| client.summary(Scope { start, end, app: None })).ok();
        let today = summary.map(|item| {
            let cacheable = item.total_input_tokens + item.total_cache_creation_tokens + item.total_cache_read_tokens;
            let hit_rate = (cacheable > 0).then(|| item.total_cache_read_tokens as f64 / cacheable as f64);
            Today { cost: item.total_cost, tokens: item.real_total_tokens, requests: item.total_requests, hit_rate }
        });
        {
            let mut inner = self.inner();
            (inner.today, inner.today_on) = (today, Some(day));
        }
        self.write_today();
    }

    fn write_today(&self) {
        // 应答手机时也可能执行到此处，状态中的文字仍用应用的语言
        i18n::as_application(|| self.edit(|status| {
            let (today, settings) = (self.today(), self.settings.get());
            let money = format::money(&settings.usage);
            let write = |item: &TodayItem| today.map(|today| match item {
                TodayItem::Cost => format::full(today.cost, 2, &money),
                TodayItem::Tokens => format::tokens(today.tokens) + " Tokens",
                TodayItem::Requests => t!("{0} 次请求", format::integer(today.requests)),
                TodayItem::HitRate => t!("缓存命中 {0}", format::rate(today.hit_rate.unwrap_or(0.0))),
            });
            status.today = settings.usage.today_items.iter().filter_map(write).collect();
        }));
    }

    /// 设置与上次所见不同时，更新币种、汇率、今日用量的文字与扫描的时间
    fn apply_settings(&self) {
        let _applying = lock(&self.applying);
        let next = self.settings.get();
        let Some(old) = self.inner().applied.replace(next.clone()).filter(|old| !Arc::ptr_eq(old, &next)) else { return };
        let (a, b) = (&old.usage, &next.usage);
        let money = format::money(b);
        self.edit(|status| {
            // 金额与文字都写在用量的内容里，因此须重新取数
            if status.money != money || old.language != next.language {
                status.revision = status.revision.wrapping_add(1);
            }
            status.money = money;
            (status.rate.fetched_at, status.rate.provider) = (b.rate_at(), b.rate_provider.clone());
            if a.rate_source != b.rate_source || a.currency != b.currency || b.rate_fetched_at > a.rate_fetched_at {
                status.rate.problem = None;
            }
        });
        self.write_today();
        if self.demo {
            return;
        }
        if (a.auto_sync, a.refresh_interval, a.background_minutes) != (b.auto_sync, b.refresh_interval, b.background_minutes) {
            self.schedule(false);
        }
        if b.retain_days < a.retain_days {
            self.inner().next_prune = Some(self.now() + self.prune_delay);
            self.wake();
        }
        if (a.rate_source != b.rate_source || a.currency != b.currency) && rates::is_due(b, self.now()) {
            if let Some(this) = self.me.upgrade() {
                tauri::async_runtime::spawn(async move { this.refresh_rates().await });
            }
        }
    }

    /// 开始一项操作；同类的正在进行时为 None
    fn begin(&self, work: Work) -> Option<Busy> {
        let begun = self.inner().busy.insert(work);
        begun.then(|| {
            self.show_work();
            Busy(self.me.clone(), work)
        })
    }

    /// 把正在进行的操作写入状态
    fn show_work(&self) {
        self.edit(|status| {
            let busy = &self.inner().busy;
            let job = [(Work::Rebuild, UsageJob::Rebuild), (Work::Import, UsageJob::Import), (Work::Rates, UsageJob::Rates)].into_iter().find(|(work, _)| busy.contains(work));
            status.job = job.map(|(_, job)| job);
            status.syncing = busy.contains(&Work::Scan);
            status.first_scan &= status.syncing;
        });
        self.edit_catalog(|state| state.syncing = self.inner().busy.contains(&Work::Catalog));
    }

    /// 用量页是否可见（每个窗口各计一次），决定扫描间隔
    pub fn set_viewer(&self, window: &str, visible: bool) {
        let (before, after) = {
            let viewers = &mut self.inner().viewers;
            let before = !viewers.is_empty();
            if visible { viewers.insert(window.into()) } else { viewers.remove(window) };
            (before, !viewers.is_empty())
        };
        if before != after {
            // 刚扫描过的，打开时不再立即扫描
            let interval = Millis::from(self.settings.get().usage.refresh_interval) * 1000;
            self.schedule(after && self.status.get().last_sync.is_none_or(|at| self.now() - at > interval));
        }
        self.look_for_cc_switch();
    }

    fn look_for_cc_switch(&self) {
        if !self.demo {
            let found = cc_switch::available(&self.paths);
            self.edit(|status| status.cc_switch = found);
        }
    }
}

// ───────────── 定时 ─────────────

/// 扫描线程：等到下一件事的时刻，或有操作交来
fn work(this: &Weak<Usage>, jobs: &Receiver<Job>) {
    lower_priority();
    loop {
        let wait = match this.upgrade() {
            Some(usage) => usage.until_next(),
            None => return,
        };
        let job = match jobs.recv_timeout(wait) {
            Ok(job) => Some(job),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let Some(usage) = this.upgrade() else { return };
        // 一次失败不致此后都不再扫描
        let done = catch_unwind(AssertUnwindSafe(|| {
            if let Some(job) = job {
                job(&usage);
            }
            usage.tick();
        }));
        if done.is_err() {
            log::error!("usage: panic");
            usage.schedule(false);
        }
    }
}

/// 两次扫描相隔多久：有窗口显示用量时较密
fn interval(inner: &Inner, usage: &UsageSettings) -> Millis {
    if inner.viewers.is_empty() { Millis::from(usage.background_minutes) * MINUTE } else { Millis::from(usage.refresh_interval) * 1000 }
}

/// 扫描可能持续数分钟，不与前台争用。核心库的各线程沿用此优先级
fn lower_priority() {
    #[cfg(windows)]
    // SAFETY: 伪句柄始终有效，只影响当前线程。
    if let Err(error) = unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL)
    } {
        log::warn!("usage: {error}");
    }
    // Linux 的 nice 值属于线程，新线程沿用；不带编号即当前线程
    #[cfg(target_os = "linux")]
    if let Err(error) = rustix::process::setpriority_process(None, 10) {
        log::warn!("usage: {error}");
    }
}

impl Usage {
    /// 按设置重新安排扫描
    fn schedule(&self, immediately: bool) {
        if self.demo || self.client.is_err() {
            return;
        }
        let (now, usage) = (self.now(), self.settings.get().usage.clone());
        {
            let mut inner = self.inner();
            inner.next_scan = usage.auto_sync.then_some(if immediately { now } else { now + interval(&inner, &usage) });
            // 不扫描日志时，汇率与价格仍按各自的间隔更新
            inner.next_upkeep = (!usage.auto_sync).then_some(now);
        }
        self.wake();
    }

    fn wake(&self) {
        if let Some(worker) = &self.worker {
            let _ = worker.send(Box::new(|_| ()));
        }
    }

    /// 至多等一分钟：其间日期可能改变，电脑也可能休眠过
    fn until_next(&self) -> Duration {
        let next = {
            let inner = self.inner();
            [inner.next_scan, inner.next_prune, inner.next_upkeep].into_iter().flatten().min()
        };
        let wait = next.map_or(MINUTE, |next| next - self.now()).clamp(0, MINUTE);
        Duration::from_millis(wait as u64)
    }

    /// 完成已到时间的各项
    fn tick(&self) {
        self.look_for_cc_switch();
        // 系统时间被拨回时，原定的时刻可能远在以后
        let usage = self.settings.get().usage.clone();
        let stale = { let inner = self.inner(); inner.next_scan.is_some_and(|at| at - self.now() > interval(&inner, &usage)) };
        if stale {
            self.schedule(false);
        }
        let is_due = |at: Option<Millis>| at.is_some_and(|at| at <= self.now());
        if is_due(self.inner().next_prune) {
            self.prune();
        }
        if is_due(self.inner().next_scan) {
            // 失败的原因已写入状态
            let _ = self.scan();
            self.schedule(false);
        }
        if is_due(self.inner().next_upkeep) {
            self.inner().next_upkeep = Some(self.now() + UPKEEP);
            self.update_later();
        }
        let new_day = self.inner().today_on != Some(self.today_date());
        if new_day && self.client.is_ok() {
            self.refresh_today();
        }
    }

    /// 扫描会话日志。只在扫描线程中调用（测试除外）
    fn scan(&self) -> Reply<Synced> {
        let _turn = self.turn.blocking_lock();
        let _busy = self.begin(Work::Scan).ok_or_else(ErrorInfo::busy)?;
        let attempt = || {
            let client = self.client()?;
            self.maintain()?;
            let first = client.first_date()?.is_none();
            if first {
                self.edit(|status| status.first_scan = true);
                // 首次扫描前先取得模型价格：之后补算的费用不含一小时缓存写入的加价，会略微偏低
                self.update_due();
            }
            let result = client.sync()?;
            // 首次扫描会读入大量旧明细，随即汇总
            if first && result.imported > 0 {
                client.maintain(self.settings.get().usage.retain_days)?;
            }
            let (now, report) = (self.now(), report(&result));
            let new = self.status.get().last_sync.is_none();
            self.edit(|status| (status.last_sync, status.last_result, status.problem) = (Some(now), Some(report), None));
            // 扫描期间缩短了保留天数的，在此清理
            if self.maintain()? || result.imported > 0 || new {
                self.bump();
            }
            // 联网更新汇率与价格可能较慢，不应使“立即同步”一直处于进行中
            self.update_later();
            Ok::<_, String>(result)
        };
        attempt().map_err(|reason| {
            let message = t!("同步失败：{0}", reason);
            if self.client.is_ok() {
                self.edit(|status| status.problem = Some(message.clone()));
            }
            ErrorInfo::new(ErrorCode::Internal, message)
        })
    }

    /// 把超过保留天数的明细汇总为每日合计，每天一次。返回是否已执行
    fn maintain(&self) -> Result<bool, String> {
        let today = self.today_date();
        if self.inner().maintained_on.replace(today) == Some(today) {
            return Ok(false);
        }
        self.inner().next_prune = None;
        let result = self.client()?.maintain(self.settings.get().usage.retain_days);
        if result.is_err() {
            self.inner().maintained_on = None;
        }
        result.map(|()| true)
    }

    /// 缩短保留天数后随即清理，不论是否自动扫描
    fn prune(&self) {
        let _turn = self.turn.blocking_lock();
        {
            let mut inner = self.inner();
            (inner.next_prune, inner.maintained_on) = (None, None);
        }
        let Some(_busy) = self.begin(Work::Scan) else { return };
        match self.maintain() {
            Ok(true) => self.bump(),
            Ok(false) => {}
            Err(reason) => self.edit(|status| status.problem = Some(t!("同步失败：{0}", reason))),
        }
    }

    /// 在另一线程更新已到期的汇率与价格
    fn update_later(&self) {
        let Some(this) = self.me.upgrade().filter(|usage| usage.is_update_due()) else { return };
        tauri::async_runtime::spawn_blocking(move || this.update_due());
    }

    fn is_update_due(&self) -> bool {
        let (now, usage) = (self.now(), self.settings.get().usage.clone());
        let inner = self.inner();
        !self.demo && self.client.is_ok() && (now >= inner.next_catalog || now >= inner.next_rates && rates::is_due(&usage, now))
    }

    /// 更新已到期的汇率与价格，两者都只在用户开启自动更新时联网。会阻塞
    fn update_due(&self) {
        let Some(_busy) = self.begin(Work::Background) else { return };
        let now = self.now();
        if rates::is_due(&self.settings.get().usage, now) && now >= self.inner().next_rates {
            self.inner().next_rates = now + RETRY;
            if let Ok(found) = rates::fetch(&self.fetch, || self.now()) {
                let _ = self.save_rates(&found);
            }
        }
        let Ok(client) = self.client() else { return };
        if self.now() < self.inner().next_catalog {
            return;
        }
        self.inner().next_catalog = self.now() + CATALOG_CHECK;
        match catalog::sync(client, &self.fetch, || self.now(), false) {
            Ok(outcome) if outcome.skipped => {}
            Ok(_) => {
                let _ = self.reload_catalog();
                self.bump();
            }
            Err(_) => {
                let _ = self.reload_catalog();
                self.inner().next_catalog = self.now() + RETRY;
            }
        }
    }

    /// 写入最新的设置：等待期间用户可能已改动其他项目
    fn save_rates(&self, found: &Rates) -> Reply<()> {
        let result = self.settings.update(|_, usage| found.apply(usage));
        self.apply_settings();
        result
    }
}

fn report(result: &Synced) -> SyncReport {
    SyncReport {
        imported: result.imported,
        skipped: result.skipped,
        files: result.files_scanned,
        duplicates: result.suspected_duplicates,
        deferred: result.deferred_files,
        errors: result.errors.clone(),
    }
}

// ───────────── 查询 ─────────────

impl Usage {
    /// 在阻塞线程池中执行，所写的文字仍为调用者的语言
    async fn blocking<T: Send + 'static>(&self, work: impl FnOnce(&Usage) -> Reply<T> + Send + 'static) -> Reply<T> {
        let (Some(this), language) = (self.me.upgrade(), i18n::current()) else { return Err(ErrorInfo::busy()) };
        let task = tauri::async_runtime::spawn_blocking(move || i18n::with(language, || work(&this)));
        task.await.map_err(|error| ErrorInfo::new(ErrorCode::Internal, error.to_string()))?
    }

    pub async fn report(&self, query: UsageQuery) -> Reply<UsageReport> {
        self.blocking(move |usage| {
            let (revision, money) = { let status = usage.status.get(); (status.revision, status.money.clone()) };
            let data = usage.data(&query, revision).map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("读取用量失败：{0}", reason)))?;
            Ok(model::report(&data, &query, &money, revision, &usage.calendar))
        }).await
    }

    fn data(&self, query: &UsageQuery, revision: u32) -> Result<Arc<model::Data>, String> {
        let client = self.client()?;
        // 与指标无关，因此不同的指标共用
        let (key, now) = (UsageQuery { metric: UsageMetric::Tokens, ..query.clone() }, self.now());
        if let Some(kept) = self.inner().data.iter().find(|kept| kept.query == key && kept.revision == revision && (0..DATA_AGE).contains(&(now - kept.at))) {
            return Ok(kept.data.clone());
        }
        let data = Arc::new(model::load(client, query, now, &self.calendar, |sessions| self.session_names(sessions))?);
        let mut inner = self.inner();
        inner.data.retain(|kept| kept.query != key);
        inner.data.push_front(Kept { query: key, revision, at: now, data: data.clone() });
        inner.data.truncate(DATA_COUNT);
        Ok(data)
    }

    fn session_names(&self, sessions: &[(String, String)]) -> HashMap<String, crate::sources::NameEntry> {
        if self.demo {
            return demo::names();
        }
        let folder = self.settings.get().app.tools.claude_folder.clone();
        let mut names = lock(&self.names);
        if names.as_ref().is_none_or(|(known, _)| *known != folder) {
            *names = Some((folder.clone(), SessionNames::new(&self.paths, &folder)));
        }
        names.as_mut().map(|(_, names)| names.names(sessions)).unwrap_or_default()
    }

    /// 会话在对应应用中的链接。用量中列出的会话多半已经关闭，因此由名称表查出，不看此刻打开的
    pub async fn session_link(&self, id: String) -> Option<String> {
        let found = self.blocking(move |usage| Ok(usage.session_names(&["claude", "codex"].map(|app| (app.into(), id.clone()))).remove(&id))).await;
        found.ok().flatten()?.link
    }

    pub async fn requests(&self, query: UsageQuery, page: u32, page_size: u32) -> Reply<RequestPage> {
        self.blocking(move |usage| {
            let (start, end) = model::resolve(&query.range, usage.now(), &usage.calendar);
            let logs = usage.client().and_then(|client| client.logs(Scope { start, end, app: query.app.as_deref() }, query.session.as_deref(), page, page_size));
            let logs = logs.map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("读取请求明细失败：{0}", reason)))?;
            Ok(RequestPage { rows: logs.data.into_iter().map(model::request).collect(), total: logs.total, page, page_size })
        }).await
    }
}

// ───────────── 操作：同类操作正在进行时为 `Busy` ─────────────

impl Usage {
    /// 在扫描线程中执行，排在正在进行的之后
    async fn on_worker<T: Send + 'static>(&self, work: impl FnOnce(&Usage) -> Reply<T> + Send + 'static) -> Reply<T> {
        let Some(worker) = &self.worker else { return self.blocking(work).await };
        let (reply, answer) = oneshot::channel();
        let language = i18n::current();
        let job: Job = Box::new(move |usage| {
            let _ = reply.send(i18n::with(language, || work(usage)));
        });
        worker.send(job).map_err(|_| ErrorInfo::busy())?;
        answer.await.map_err(|error| ErrorInfo::new(ErrorCode::Internal, error.to_string()))?
    }

    /// 立即扫描
    pub async fn sync(&self) -> Reply<SyncReport> {
        if self.demo {
            self.edit(|status| status.last_sync = Some(crate::demo::now()));
            return Ok(self.status.get().last_result.clone().unwrap_or(report(&Synced::default())));
        }
        if self.inner().busy.contains(&Work::Scan) {
            return Err(ErrorInfo::busy());
        }
        self.on_worker(|usage| {
            let result = usage.scan();
            usage.schedule(false);
            result.map(|result| report(&result))
        }).await
    }

    /// 备份数据库后重建 Codex 用量
    pub async fn rebuild_codex(&self) -> Reply<SyncReport> {
        self.exclusively(Work::Rebuild, |usage| {
            let result = usage.client().and_then(Client::rebuild_codex);
            // 重建失败时原有记录可能已经清除，同样需要重新取数
            usage.bump();
            result.map(|result| report(&result)).map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("Codex 用量重建失败：{0}", reason)))
        }).await
    }

    /// 从 `~/.cc-switch/cc-switch.db` 导入
    pub async fn import_cc_switch(&self) -> Reply<CcSwitchResult> {
        self.exclusively(Work::Import, |usage| {
            usage.inner().offer = None;
            let result = usage.client().and_then(|client| client.import_cc_switch(&cc_switch::database(&usage.paths)));
            let result = result.map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("导入失败：{0}", reason)))?;
            // 尚未设置过价格目录的，一并沿用了 CC Switch 的设置
            let _ = usage.reload_catalog();
            usage.bump();
            let found = if usage.demo { None } else { cc_switch::Options::read(&usage.paths) };
            let offer = found.as_ref().map(|found| found.changes(&usage.settings.get().usage)).unwrap_or_default();
            usage.inner().offer = found.filter(|_| !offer.is_empty());
            Ok(CcSwitchResult { requests: result.requests, days: result.daily_rollups, pricing: result.pricing, files: result.synced_files, offer })
        }).await
    }

    /// 重建与导入：自提出时起即视为正在进行，待正在进行的扫描结束后执行
    async fn exclusively<T: Send + 'static>(&self, kind: Work, work: impl FnOnce(&Usage) -> Reply<T> + Send + 'static) -> Reply<T> {
        if [Work::Rebuild, Work::Import].iter().any(|kind| self.inner().busy.contains(kind)) {
            return Err(ErrorInfo::busy());
        }
        let busy = self.begin(kind).ok_or_else(ErrorInfo::busy)?;
        self.on_worker(move |usage| {
            let _busy = busy;
            let _turn = usage.turn.blocking_lock();
            work(usage)
        }).await
    }

    /// 沿用上一次导入时所列的显示设置
    pub async fn adopt_cc_switch(&self) -> Reply<()> {
        let Some(offer) = self.inner().offer.take() else { return if self.demo { Ok(()) } else { Err(ErrorInfo::not_found()) } };
        self.blocking(move |usage| {
            let result = usage.settings.update(|_, current| *current = offer.merged(current));
            usage.apply_settings();
            result
        }).await
    }

    /// 立即更新汇率
    pub async fn refresh_rates(&self) -> Reply<()> {
        if self.demo {
            return Ok(());
        }
        let busy = self.begin(Work::Rates).ok_or_else(ErrorInfo::busy)?;
        self.edit(|status| status.rate.problem = None);
        self.blocking(move |usage| {
            let _busy = busy;
            let found = rates::fetch(&usage.fetch, || usage.now()).map_err(|reason| {
                let current = usage.settings.get();
                let known = current.usage.auto_exchange_rates.contains_key(current.usage.currency.code());
                let shown = if known { t!("自动获取失败，暂用上次的汇率。") } else { t!("自动获取失败，暂用手动填写的汇率或预设汇率。") };
                usage.edit(|status| status.rate.problem = Some(shown));
                ErrorInfo::new(ErrorCode::Network, reason)
            })?;
            usage.save_rates(&found)
        }).await
    }

    /// 在扫描、维护与导入之外的时间执行，供备份使用
    pub async fn exclusive<T: Send>(&self, work: impl FnOnce() -> T + Send) -> T {
        let _turn = self.turn.lock().await;
        // work 会阻塞，尽可能不占用同一线程上的其他任务
        match tokio::runtime::Handle::try_current().map(|runtime| runtime.runtime_flavor()) {
            Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(work),
            _ => work(),
        }
    }
}

// ───────────── 定价 ─────────────

impl Usage {
    pub async fn pricing(&self) -> Reply<PricingTable> {
        self.blocking(|usage| {
            let prices = usage.client().and_then(Client::pricing).map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("加载定价数据失败：{0}", reason)))?;
            // 价格文件可能在应用之外修改过，其中的同步设置随之更新
            let _ = usage.reload_catalog();
            let models = usage.client().and_then(|client| client.models(0, usage.now() / 1000)).unwrap_or_default();
            let mut unpriced = pricing::unpriced(models, &prices);
            if usage.demo {
                unpriced = crate::demo::pricing().unpriced;
            }
            Ok(PricingTable { rows: prices.into_iter().map(PricingRow::from).collect(), unpriced, file: usage.shown_file() })
        }).await
    }

    /// 家目录写作 ~
    fn shown_file(&self) -> String {
        if self.demo {
            return crate::demo::pricing().file;
        }
        let file = self.pricing_file();
        match file.strip_prefix(&self.paths.home) {
            Ok(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
            Err(_) => file.display().to_string(),
        }
    }

    /// 新增或覆盖一行。单价须为普通的非负小数，否则为 `Invalid`
    pub async fn save_pricing(&self, row: PricingRow) -> Reply<()> {
        let price = pricing::checked(row)?;
        self.blocking(move |usage| {
            usage.client().and_then(|client| client.save_price(&price)).map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("保存失败：{0}", reason)))?;
            usage.bump();
            Ok(())
        }).await
    }

    pub async fn delete_pricing(&self, id: &str) -> Reply<()> {
        let id = id.to_string();
        self.blocking(move |usage| {
            usage.client().and_then(|client| client.delete_price(&id)).map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("删除失败：{0}", reason)))?;
            usage.bump();
            Ok(())
        }).await
    }

    /// 重新读入 `model-pricing.json`
    pub async fn reload_pricing(&self) -> Reply<()> {
        self.blocking(|usage| {
            let result = usage.client().and_then(Client::pricing).and_then(|_| usage.reload_catalog());
            result.map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("重新加载本地定价文件失败：{0}", reason)))?;
            usage.bump();
            Ok(())
        }).await
    }

    /// `model-pricing.json` 的位置，在数据库旁边
    pub fn pricing_file(&self) -> PathBuf {
        self.paths.data.join("model-pricing.json")
    }
}

// ───────────── 价格目录 ─────────────

impl Usage {
    pub fn catalog(&self) -> watch::Receiver<Arc<CatalogState>> {
        self.catalog.watch()
    }

    /// 由 `model-pricing.json` 重新读取设置与上次同步的结果
    fn reload_catalog(&self) -> Result<(), String> {
        let _reading = lock(&self.reading);
        let config = self.client()?.sync_state()?.config;
        self.show_catalog(&config);
        Ok(())
    }

    fn show_catalog(&self, config: &SyncConfig) {
        let count = self.models(config.source).map_or(0, |models| models.len() as u32);
        self.edit_catalog(|state| {
            state.config = config.into();
            (state.last_sync, state.problem) = (config.last_sync_at, config.last_sync_error.clone());
            state.count = count;
        });
    }

    /// 已载入、且未过期的目录
    fn models(&self, source: CatalogSource) -> Option<Arc<Vec<catalog::Model>>> {
        if self.demo {
            return Some(Arc::new(catalog::demo()));
        }
        let (inner, now) = (self.inner(), self.now());
        inner.models.as_ref().filter(|(known, at, _)| *known == source && now - at < CATALOG_AGE).map(|(_, _, models)| models.clone())
    }

    /// 查询与勾选用已载入的，即使稍旧
    fn loaded(&self, source: CatalogSource) -> Arc<Vec<catalog::Model>> {
        let kept = self.inner().models.as_ref().filter(|(known, ..)| *known == source).map(|(_, _, models)| models.clone());
        kept.or_else(|| self.models(source)).unwrap_or_default()
    }

    /// 联网载入目录；force 为假时一小时内不重复
    pub async fn load_catalog(&self, force: bool) -> Reply<()> {
        let _loading = self.loading.lock().await;
        let source = self.catalog.get().config.source;
        if self.demo || !force && self.models(source).is_some() {
            return Ok(());
        }
        self.edit_catalog(|state| state.loading = true);
        let result = self.blocking(move |usage| {
            // 失败时再试一次
            let models = catalog::fetch(source, &usage.fetch).or_else(|_| {
                std::thread::sleep(Duration::from_millis(if cfg!(test) { 1 } else { 1000 }));
                catalog::fetch(source, &usage.fetch)
            });
            let models = models.map_err(|reason| ErrorInfo::new(ErrorCode::Network, reason))?;
            usage.inner().models = Some((source, usage.now(), Arc::new(models)));
            Ok(())
        }).await;
        let count = self.models(self.catalog.get().config.source).map_or(0, |models| models.len() as u32);
        self.edit_catalog(|state| (state.loading, state.count) = (false, count));
        result
    }

    /// 没有条件时列 50 条（选择时 80），有条件时至多 200 条（选择时 300）
    pub async fn search_catalog(&self, query: CatalogQuery) -> Reply<CatalogPage> {
        self.blocking(move |usage| {
            let saved = usage.catalog.get().config.clone();
            let source = query.draft.as_ref().unwrap_or(&saved).source;
            Ok(catalog::page(&usage.loaded(source), &query, &saved))
        }).await
    }

    /// 在选择对话框中勾选，返回新的勾选；不保存
    pub async fn pick_catalog(&self, draft: CatalogConfig, pick: CatalogPick) -> Reply<CatalogConfig> {
        self.blocking(move |usage| Ok(catalog::pick(&usage.loaded(draft.source), draft, &pick))).await
    }

    /// 写入所选模型的价格，返回条数
    pub async fn import_catalog(&self, keys: Vec<String>) -> Reply<u32> {
        self.blocking(move |usage| {
            let models = usage.loaded(usage.catalog.get().config.source);
            let chosen: Vec<&catalog::Model> = models.iter().filter(|model| keys.contains(&model.key)).collect();
            if chosen.is_empty() {
                return Err(ErrorInfo::not_found());
            }
            let save = || {
                let client = usage.client()?;
                let prices = catalog::resolve(client, &chosen)?;
                prices.iter().try_for_each(|price| client.save_price(price))?;
                Ok::<_, String>(prices.len() as u32)
            };
            let count = save().map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("保存失败：{0}", reason)))?;
            usage.bump();
            Ok(count)
        }).await
    }

    /// 保存来源、自动同步与所选的模型。更换来源或开启自动同步后，随即在后台同步一次，其进度与结果见状态
    pub async fn configure_catalog(&self, config: CatalogConfig) -> Reply<CatalogState> {
        let starts = self.blocking(move |usage| {
            let save = || {
                let (client, _reading) = (usage.client()?, lock(&usage.reading));
                // 读取最新设置后只改动需要改动的部分，不覆盖后台同步刚写入的时间与错误信息
                let old = client.sync_state()?.config;
                let moved = old.source != config.source;
                let next = SyncConfig {
                    source: config.source,
                    auto_sync_enabled: config.auto_sync,
                    include_common_models: config.include_common,
                    selected_model_keys: config.selected,
                    excluded_common_model_keys: config.excluded,
                    // 更换目录后，上次同步的时间与错误信息不再适用
                    last_sync_at: old.last_sync_at.filter(|_| !moved),
                    last_sync_error: old.last_sync_error.filter(|_| !moved),
                };
                client.save_sync_config(&next)?;
                usage.show_catalog(&next);
                Ok::<_, String>(config.auto_sync && (moved || !old.auto_sync_enabled))
            };
            save().map_err(|reason| ErrorInfo::new(ErrorCode::Internal, t!("保存失败：{0}", reason)))
        }).await?;
        if starts && !self.demo {
            if let Some(this) = self.me.upgrade() {
                tauri::async_runtime::spawn(async move { this.sync_catalog().await });
            }
        }
        Ok((*self.catalog.get()).clone())
    }

    /// 按所选范围立即同步，不论是否开启了自动同步
    pub async fn sync_catalog(&self) -> Reply<CatalogSyncResult> {
        if self.demo {
            return Ok(CatalogSyncResult { checked: 42, changed: 3 });
        }
        let busy = self.begin(Work::Catalog).ok_or_else(ErrorInfo::busy)?;
        self.blocking(move |usage| {
            let _busy = busy;
            let result = usage.client().and_then(|client| catalog::sync(client, &usage.fetch, || usage.now(), true));
            let _ = usage.reload_catalog();
            let outcome = result.map_err(|reason| ErrorInfo::new(ErrorCode::Network, t!("定价同步失败：{0}", reason)))?;
            if !outcome.skipped {
                usage.bump();
            }
            Ok(CatalogSyncResult { checked: outcome.imported, changed: outcome.changed })
        }).await
    }
}

#[cfg(test)]
mod tests;
