//! 定期采样，交由 [`super::watchdog`] 判断，发出预警并按设置干预。移植自原版 `Performance.swift` 的 `PerformanceModel`。
//!
//! 性能页可见时与平时，分别按设置的间隔采样；情况紧急时至少每 3 秒一次。预警全部关闭、托盘也不显示占用时不采样。
//!
//! 采样在单独的线程中进行，读取进程信息时不持有锁：某个进程读取受阻时，退出之前仍能恢复已暂停的进程。
//! 其后的判断、执行与用户的操作共用一把锁，因此不会在用户选择继续运行的同时又将其结束。通知一律在放开锁之后发出。

use super::attribution::{listens, Group, Root, Sampler, ENDED};
use super::control::Controller;
use super::log::{self, Log, Record};
use super::pauses::{new_id, Decision, Item, PauseList, Situation};
use super::watchdog::{Action, Cause, Notice, Operation, Watched, Watchdog};
use super::Sample;
use crate::alerts::{notes, Alerts};
use crate::context::{Reply, State};
use crate::contract::*;
use crate::demo::now;
use crate::files::Paths;
use crate::settings::{matches, Store};
use crate::sources::{tool_name, Snapshot};
use crate::sys::{Load, System};
use crate::{i18n, recorded, t};
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::sync::watch;

/// 每行列出占用最多的进程数
const SHOWN: usize = 8;
/// 手机取数后视同性能页可见的时间
const REMOTE: Duration = Duration::from_secs(12);
/// 相隔更近的两次采样得不出可靠的 CPU 占用
const CLOSEST: Duration = Duration::from_millis(200);

pub struct Monitor {
    state: State<PerformanceState>,
    sample: State<Sample>,
    /// 演示时没有
    live: Option<Live>,
}

struct Live {
    system: System,
    settings: Arc<Store>,
    alerts: Arc<Alerts>,
    controller: Controller,
    log: Log,
    wake: Sender<()>,
    visible: AtomicBool,
    /// 手机正在查看时，至此时刻（以运行时间计）之前视同性能页可见
    remote_until: Mutex<Duration>,
    /// 最近一次扫描的会话
    snapshot: Mutex<Option<Arc<Snapshot>>>,
    core: Mutex<Core>,
}

/// 须与执行一并锁住的内容
struct Core {
    watchdog: Watchdog,
    pauses: PauseList,
    /// 用户选择继续运行的进程
    spared: HashSet<ProcessKey>,
    /// 最近一次采样，与其各行（名称为中文原文，列出全部进程）
    usage: HashMap<ProcessKey, Group>,
    rows: Vec<PerformanceRow>,
    load: Load,
    samples: u32,
    /// 上次采样的时间
    sampled_at: Option<Duration>,
    /// 新的在前
    history: Vec<Record>,
    /// 各项预定结束的时刻，避免因取整而反复改变
    ends: HashMap<String, Millis>,
    /// 已停止：不再干预
    stopped: bool,
}

/// 更新状态的哪些内容
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// 只有暂停清单与干预记录
    Lists,
    /// 另有新的采样；性能页的各行只在可见时更新
    Sample,
    /// 语言改变，全部重写
    All,
}

/// 放开锁之后才发出的通知
enum Event {
    Notice(Notice),
    Intervention(Record),
    Remind(Item, String),
    Slipped(Item),
}

/// 一次干预
struct Request<'a> {
    kind: InterventionKind,
    keys: Vec<ProcessKey>,
    /// 会话名称与原因均为中文原文
    session: &'a str,
    process: &'a str,
    memory: u64,
    reason: String,
    automatic: bool,
    deadline: Option<Duration>,
    /// 据以执行的决定
    action: Option<&'a Action>,
}

impl Monitor {
    /// 读入暂停清单并恢复上次遗留的进程，再建立采样线程。首次 [`Monitor::receive`] 之前不采样
    pub fn start(system: &System, settings: Arc<Store>, alerts: Arc<Alerts>, paths: &Paths) -> Arc<Self> {
        let (this, woken) = Self::open(system, settings, alerts, paths);
        let weak = Arc::downgrade(&this);
        let sampler = Sampler::new(system);
        std::thread::Builder::new().name("performance".into()).spawn(move || run(weak, sampler, woken)).expect("无法建立采样线程"); // 不译
        // 语言改变后，其中的文字随之改变
        let (weak, mut changes) = (Arc::downgrade(&this), this.live().settings.watch());
        tauri::async_runtime::spawn(async move {
            let mut language = changes.borrow_and_update().language;
            while changes.changed().await.is_ok() {
                let next = changes.borrow_and_update().language;
                if next != language {
                    language = next;
                    let Some(this) = weak.upgrade() else { break };
                    this.publish(&mut this.live().core(), Part::All);
                }
            }
        });
        this
    }

    /// 建立而不采样，供测试逐步推进
    fn open(system: &System, settings: Arc<Store>, alerts: Arc<Alerts>, paths: &Paths) -> (Arc<Self>, Receiver<()>) {
        let log = Log { path: paths.data.join(log::NAME) };
        let paused = paths.data.join("paused.json");
        let control = system.control.clone();
        let mut watchdog = Watchdog::new(move |key| control.exists(key));
        // 用户此前选择继续运行的进程，应用重新启动后仍不干预
        let spared: HashSet<ProcessKey> = log.recent(1000).iter().filter(|record| record.kind == InterventionKind::Resume && !record.automatic).flat_map(Record::keys).filter(|key| system.control.exists(*key)).collect();
        watchdog.exempt(&Vec::from_iter(spared.iter().copied()));
        let history = log.recent(settings.get().app.watch.log_count.max(0) as usize);
        let load = system.host.load();
        let core = Core {
            watchdog,
            pauses: PauseList::open(Some(paused.clone())),
            spared,
            usage: HashMap::new(),
            rows: vec![],
            load: load.clone(),
            samples: 0,
            sampled_at: None,
            history,
            ends: HashMap::new(),
            stopped: false,
        };
        let (wake, woken) = channel();
        let live = Live {
            controller: Controller::new(system, paused),
            system: system.clone(),
            settings,
            alerts,
            log,
            wake,
            visible: AtomicBool::new(false),
            remote_until: Mutex::new(Duration::ZERO),
            snapshot: Mutex::default(),
            core: Mutex::new(core),
        };
        let state = PerformanceState {
            revision: 0,
            measured: false,
            total: Figures { cpu: 0.0, memory: 0, gpu: None },
            cores: cores(),
            memory: load.memory,
            swap: load.swap,
            pressure: pressure(&load),
            rows: vec![],
            paused: vec![],
            history: vec![],
        };
        let sample = Sample { measured: false, load, cores: cores(), rows: vec![] };
        let this = Arc::new(Monitor { state: State::new(state), sample: State::new(sample), live: Some(live) });
        this.recover();
        (this, woken)
    }

    /// 固定内容，不采样
    pub fn demo() -> Arc<Self> {
        let state = crate::demo::performance();
        let load = Load { memory: state.memory, available: state.memory / 2, swap: state.swap, percent: state.pressure.percent, level: state.pressure.level };
        let sample = Sample { measured: state.measured, load, cores: state.cores, rows: state.rows.clone() };
        Arc::new(Monitor { state: State::new(state), sample: State::new(sample), live: None })
    }

    fn live(&self) -> &Live {
        self.live.as_ref().expect("演示时不采样") // 不译
    }

    /// 性能页的状态。暂停清单与干预记录随时更新；各行只在性能页可见时更新
    pub fn state(&self) -> watch::Receiver<Arc<PerformanceState>> {
        self.state.watch()
    }

    /// 最近一次采样，不论性能页是否可见。各行的名称为中文原文，显示时以 [`i18n::recorded`] 译出
    pub fn sample(&self) -> watch::Receiver<Arc<Sample>> {
        self.sample.watch()
    }

    /// 暂停清单与干预记录，以当前的语言写出。`state` 中的用应用的语言，手机的语言可能不同
    pub fn lists(&self) -> (Vec<PausedItem>, Vec<Intervention>) {
        match &self.live {
            Some(live) => lists(&live.core()),
            None => {
                let state = crate::demo::performance();
                (state.paused, state.history)
            }
        }
    }

    /// 每次扫描会话后调用，不阻塞
    pub fn receive(&self, snapshot: Arc<Snapshot>) {
        let Some(live) = &self.live else { return };
        let first = live.snapshot.lock().unwrap().replace(snapshot).is_none();
        if first {
            live.restart();
        }
    }

    /// 面板的性能页是否可见，决定采样间隔
    pub fn set_visible(&self, visible: bool) {
        let Some(live) = &self.live else { return };
        if live.visible.swap(visible, Ordering::Relaxed) != visible {
            live.restart();
        }
    }

    /// 手机取数时调用：此后 12 秒内视同性能页可见
    pub fn watch_remotely(&self) {
        let Some(live) = &self.live else { return };
        let before = live.is_watched();
        *live.remote_until.lock().unwrap() = live.system.host.uptime() + REMOTE;
        if !before {
            live.restart();
        }
    }

    /// 用户从页面操作。只接受最近一次采样中属于命令的进程，或暂停清单中的项；其他为 `NotFound`
    pub fn control(&self, action: ProcessAction, target: ProcessTarget) -> Reply<ControlResult> {
        let Some(live) = &self.live else { return self.pretend(action, &target) };
        let kind = kind(action);
        let mut events = vec![];
        let mut core = live.core();
        if core.stopped {
            return Err(ErrorInfo::new(ErrorCode::Disabled, t!("应用正在退出")));
        }
        let request = match &target {
            ProcessTarget::Process { key } => {
                let found = core.rows.iter().find_map(|row| Some((row, row.processes.iter().find(|process| process.key == *key && process.is_command)?)));
                let (row, process) = found.ok_or_else(ErrorInfo::not_found)?;
                (vec![*key], row.name.clone(), process.name.clone(), process.figures.memory, recorded!("手动操作"))
            }
            ProcessTarget::Paused { id } => {
                let item = core.pauses.items().iter().find(|item| item.id == *id).filter(|_| action != ProcessAction::Pause).ok_or_else(ErrorInfo::not_found)?;
                let reason = if action == ProcessAction::Resume { recorded!("手动恢复") } else { recorded!("手动结束") };
                (item.keys.clone(), item.session.clone(), item.process.clone(), item.memory, reason)
            }
        };
        if action == ProcessAction::Pause && !live.controller.can_pause() {
            return Err(ErrorInfo::unsupported());
        }
        let (keys, session, process, memory, reason) = request;
        let total = keys.len() as u32;
        let done = self.perform(&mut core, &mut events, Request { kind, keys, session: &session, process: &process, memory, reason, automatic: false, deadline: None, action: None }).len() as u32;
        self.publish(&mut core, Part::Lists);
        drop(core);
        self.deliver(events);
        live.restart();
        Ok(ControlResult { done, total, message: (done < total).then(|| t!("进程已退出，或系统不允许此操作")) })
    }

    /// 演示：只在状态中标明暂停与继续
    fn pretend(&self, action: ProcessAction, target: &ProcessTarget) -> Reply<ControlResult> {
        let state = self.state.get();
        let found = match target {
            ProcessTarget::Process { key } => state.rows.iter().flat_map(|row| &row.processes).any(|process| process.key == *key && process.is_command),
            ProcessTarget::Paused { id } => state.paused.iter().any(|item| item.id == *id),
        };
        if !found {
            return Err(ErrorInfo::not_found());
        }
        self.state.change(|state| {
            for process in state.rows.iter_mut().flat_map(|row| &mut row.processes).filter(|process| matches!(target, ProcessTarget::Process { key } if process.key == *key)) {
                process.paused = action == ProcessAction::Pause;
            }
        });
        Ok(ControlResult { done: 1, total: 1, message: None })
    }

    /// 用户在通知中的选择。进程可能已不在最近一次采样中，因此以进程标识指定；会话名为中文原文
    pub fn act(&self, action: ProcessAction, keys: &[ProcessKey], session: &str, process: &str) {
        let Some(live) = &self.live else { return };
        let mut events = vec![];
        let mut core = live.core();
        if core.stopped {
            return;
        }
        self.perform(&mut core, &mut events, Request { kind: kind(action), keys: keys.to_vec(), session, process, memory: 0, reason: recorded!("由通知操作"), automatic: false, deadline: None, action: None });
        self.publish(&mut core, Part::Lists);
        drop(core);
        self.deliver(events);
        live.restart();
    }

    /// 恢复全部由本应用暂停的进程并停止采样，返回后才可退出
    pub fn shutdown(&self) {
        let Some(live) = &self.live else { return };
        let mut core = live.core();
        if core.stopped {
            return;
        }
        // 退出后无人再处理暂停的进程，因此先全部恢复
        let mut events = vec![];
        for item in core.pauses.items().to_vec() {
            self.perform(&mut core, &mut events, Request { reason: recorded!("Sessions Helper 退出"), ..Request::about(&item, InterventionKind::Resume) });
        }
        core.stopped = true;
        self.publish(&mut core, Part::Lists);
        drop(core);
        self.deliver(events);
        live.restart();
    }

    /// 上次运行时遗留的
    fn recover(&self) {
        let live = self.live();
        let mut events = vec![];
        let mut core = live.core();
        let decisions = core.pauses.recover(now(), |key| live.system.control.is_paused(key));
        for decision in decisions {
            self.carry_out(&mut core, &mut events, decision, true);
        }
        if !core.pauses.items().is_empty() && !live.controller.can_pause() {
            ::log::warn!("仍有进程处于暂停状态，而守护没有建立"); // 不译
        }
        self.publish(&mut core, Part::Lists);
        drop(core);
        self.deliver(events);
    }

    /// 采样一次，返回到下一次的间隔；已停止时为 `None`
    fn step(&self, sampler: &mut Sampler) -> Option<Duration> {
        let live = self.live();
        let settings = live.settings.get();
        let (options, watched) = (&settings.app.watch, live.is_watched());
        let snapshot = live.snapshot.lock().unwrap().clone();
        let (leaving, has_pauses, sampled_at) = {
            let core = live.core();
            if core.stopped {
                return None;
            }
            // 在锁中进行：用户同时选择继续运行的，不会随即被强制结束
            (live.controller.finish(&core.spared), !core.pauses.items().is_empty(), core.sampled_at)
        };
        let soonest = |interval: Duration| leaving.map_or(interval, |leaving| interval.min(leaving)).max(CLOSEST);
        let watching = [options.leak, options.leftover, options.shortage, options.cpu, options.gpu].iter().any(|response| *response != Response::Ignore) || options.total_limit_gb > 0 || options.session_limit_gb > 0;
        let needed = watched || watching || has_pauses || settings.app.menu_bar.items.iter().any(|item| matches!(item, MenuItem::Cpu | MenuItem::Memory | MenuItem::Gpu));
        let Some(snapshot) = snapshot.filter(|_| needed) else { return Some(soonest(Duration::from_secs(5))) };
        if let Some(rest) = sampled_at.and_then(|at| CLOSEST.checked_sub(live.system.host.uptime().saturating_sub(at))).filter(|rest| !rest.is_zero()) {
            return Some(rest);
        }

        // 隐藏的会话：其进程归各自的会话，但不提醒、不干预
        let root = |session: &Session| Some(Root { key: session.process?, session: session.id.clone(), has_commands: session.tool == Tool::Claude });
        let roots: Vec<Root> = snapshot.sessions.iter().chain(&snapshot.hidden).filter_map(root).collect();
        let mut usage = sampler.sample(&roots);
        let load = live.system.host.load();

        let mut names: Vec<(ProcessKey, &str)> = vec![];
        for session in &snapshot.sessions {
            if let Some(key) = session.process.filter(|key| !names.iter().any(|(known, _)| known == key)) {
                names.push((key, &session.raw_name));
            }
        }
        let ended = recorded!("已关闭的会话");
        if settings.app.tools.claude {
            names.push((ENDED, &ended));
        }
        usage.retain(|root, _| names.iter().any(|(known, _)| known == root));
        let groups: Vec<Watched> = names.iter().filter_map(|(root, name)| Some(Watched { root: *root, session: name.to_string(), group: usage.get(root)?.clone() })).collect();

        let mut events = vec![];
        let mut core = live.core();
        if core.stopped {
            return None;
        }
        // 以开机后的运行时间计时：休眠期间不计入，否则唤醒后会把进程误判为长期闲置
        let uptime = live.system.host.uptime();
        let held = core.pauses.held();
        core.watchdog.abilities = live.system.control.abilities();
        let outcome = core.watchdog.evaluate(&groups, &load, cores(), options, uptime, &held);
        core.samples = core.samples.saturating_add(1);
        core.sampled_at = Some(uptime);
        (core.usage, core.load) = (usage, load);
        core.rows = rows(&snapshot, &core.usage, &ended);
        events.extend(outcome.notices.into_iter().map(Event::Notice));
        for action in &outcome.actions {
            self.carry_out_action(&mut core, &mut events, action, uptime);
        }
        let decisions = {
            let Core { pauses, usage, spared, .. } = &mut *core;
            let control = &live.system.control;
            let situation = Situation { tight: outcome.tight, critical: outcome.critical, calm: outcome.calm };
            pauses.step(uptime, situation, now(), |key| control.is_paused(key), |key| control.exists(key), |item| self.may_terminate(item, usage, spared))
        };
        for decision in decisions {
            self.carry_out(&mut core, &mut events, decision, false);
        }
        self.publish(&mut core, Part::Sample);

        let seconds = if watched { options.open_sample_seconds } else if outcome.urgent { options.sample_seconds.min(3) } else { options.sample_seconds };
        let mut interval = if core.samples == 1 { Duration::from_millis(700) } else { Duration::from_secs(seconds.max(1) as u64) };
        if let Some(remaining) = core.pauses.remaining(uptime) {
            interval = interval.min(remaining);
        }
        drop(core);
        self.deliver(events);
        // 建立守护须启动另一个进程，内存告急之后再做就迟了，因此一有征兆即先行建立
        if outcome.urgent && [options.leak, options.shortage, options.session_limit].iter().any(|response| matches!(response, Response::Pause | Response::Terminate)) {
            live.controller.can_pause();
        }
        Some(soonest(interval))
    }

    /// 等待期满时核对：其间用户可能已更改设置或选择继续运行，会话可能已降至上限以下，服务也可能刚开始监听端口
    fn may_terminate(&self, item: &Item, usage: &HashMap<ProcessKey, Group>, spared: &HashSet<ProcessKey>) -> bool {
        let live = self.live();
        let settings = live.settings.get();
        let options = &settings.app.watch;
        let Some(cause) = item.cause.filter(|cause| cause.response(options) == Response::Terminate) else { return false };
        if cause == Cause::SessionLimit {
            let memory = item.root.and_then(|root| usage.get(&root)).map_or(0, |group| group.committed);
            if options.session_limit_gb <= 0 || memory <= (options.session_limit_gb as u64) << 30 {
                return false;
            }
        }
        // 此刻已不再认定为命令的（例如其中又打开了会话）同样不结束
        let demoted = usage.values().flat_map(|group| &group.processes).any(|process| !process.is_command && item.keys.contains(&process.key));
        if demoted || !live.system.control.abilities().intervene || is_protected(options, &item.process, &item.session) || item.keys.iter().any(|key| spared.contains(key)) {
            return false;
        }
        !item.spares_listeners || !listens(&live.system.processes, &item.keys)
    }

    /// 执行看护逻辑的决定。结束之前先暂停，等待片刻，其间用户可以选择继续运行
    fn carry_out_action(&self, core: &mut Core, events: &mut Vec<Event>, action: &Action, uptime: Duration) {
        let live = self.live();
        let options = &live.settings.get().app.watch;
        let held = core.pauses.held();
        let targets: Vec<ProcessKey> = action.targets.iter().filter(|key| !core.spared.contains(key) && !held.contains(key)).copied().collect();
        if is_protected(options, &action.process, &action.session) || targets.is_empty() {
            return core.watchdog.release(&action.targets);
        }
        let grace = u64::try_from(options.grace_seconds).unwrap_or(0);
        let (kind, reason, deadline) = match action.operation {
            Operation::LowerPriority => (InterventionKind::LowerPriority, action.reason.clone(), None),
            Operation::Pause => (InterventionKind::Pause, action.reason.clone(), None),
            // 判断之后才开始监听端口，改为暂停
            Operation::Terminate if action.spares_listeners && listens(&live.system.processes, &targets) => {
                core.watchdog.release(&targets);
                (InterventionKind::Pause, action.reason.clone(), None)
            }
            Operation::Terminate if grace > 0 => (InterventionKind::Pause, action.reason.clone() + "；" + &recorded!("{0} 秒后结束，可选择继续运行", grace), Some(uptime + Duration::from_secs(grace))), // 不译
            Operation::Terminate => (InterventionKind::Terminate, action.reason.clone(), None),
        };
        let request = Request { kind, keys: targets.clone(), session: &action.session, process: &action.process, memory: action.memory, reason, automatic: true, deadline, action: Some(action) };
        let done = self.perform(core, events, request);
        // 没有执行的，此后可再次处理
        let left: Vec<ProcessKey> = action.targets.iter().filter(|key| !done.contains(key)).copied().collect();
        core.watchdog.release(&left);
    }

    fn carry_out(&self, core: &mut Core, events: &mut Vec<Event>, decision: Decision, recovered: bool) {
        let say = |text: fn() -> String| i18n::with(self.live().settings.get().language, text);
        match decision {
            Decision::Terminate(item) => {
                let reason = item.reason.split('；').next().unwrap_or_default().to_string(); // 不译
                self.perform(core, events, Request { reason, ..Request::about(&item, InterventionKind::Terminate) });
            }
            Decision::Resume(item) => {
                let reason = if recovered { recorded!("Sessions Helper 曾经退出，等待已中断") } else { recorded!("内存已恢复正常") };
                self.perform(core, events, Request { reason, ..Request::about(&item, InterventionKind::Resume) });
            }
            Decision::Keep(item) => {
                core.watchdog.release(&item.keys);
                let text = if item.resumes_when_calm { say(|| t!("原定的结束已取消。内存恢复正常后自动继续运行。")) } else { say(|| t!("原定的结束已取消。")) };
                events.push(Event::Remind(item, text));
            }
            Decision::Remind(item) => events.push(Event::Remind(item, say(|| t!("仍处于暂停状态。")))),
            Decision::Release(shells) => {
                self.live().controller.perform(InterventionKind::Resume, &shells);
            }
            Decision::Slipped(item) => {
                core.watchdog.cannot_pause(&item.keys);
                events.push(Event::Slipped(item));
            }
        }
    }

    /// 执行一次干预并记录，返回实际生效的进程。用户手动恢复的进程，此后不再自动干预
    fn perform(&self, core: &mut Core, events: &mut Vec<Event>, request: Request) -> Vec<ProcessKey> {
        let live = self.live();
        let Request { kind, keys, session, process, memory, reason, automatic, deadline, action } = request;
        // 先记下用户的选择：其间到期的结束与强制结束都以此为准
        match kind {
            InterventionKind::Resume if !automatic => core.spared.extend(&keys),
            InterventionKind::Terminate if !automatic => core.spared.retain(|key| !keys.contains(key)),
            _ => {}
        }
        let done;
        if kind == InterventionKind::Pause {
            let at = now();
            let mut item = Item {
                id: new_id(),
                at,
                keys: keys.clone(),
                holders: vec![],
                root: action.map(|action| action.root),
                cause: action.map(|action| action.cause),
                session: session.into(),
                process: process.into(),
                memory,
                reason: reason.clone(),
                automatic,
                deadline,
                condition: action.map(|action| action.condition).unwrap_or_default(),
                spares_listeners: action.is_none_or(|action| action.spares_listeners),
                resumes_when_calm: false,
                was_paused: false,
                reminded_at: at,
            };
            if let Err(error) = core.pauses.announce(&item) {
                ::log::warn!("paused.json: {error}");
                return vec![];
            }
            let result = live.controller.perform(kind, &keys);
            if result.keys.is_empty() {
                core.pauses.save();
                return vec![];
            }
            (item.keys, item.holders) = (result.keys.clone(), result.holders.into_iter().collect());
            done = result.keys;
            core.pauses.add(item);
        } else {
            done = live.controller.perform(kind, &keys).keys;
            if kind != InterventionKind::LowerPriority {
                // 没有生效而仍然停着的，留在清单中。进程恢复或结束之后，才恢复等待它的 shell
                let settled: Vec<ProcessKey> = keys.iter().filter(|key| done.contains(key) || !live.system.control.is_paused(**key)).copied().collect();
                let shells = core.pauses.remove(&settled);
                live.controller.perform(InterventionKind::Resume, &shells);
            }
        }
        if done.is_empty() {
            return done;
        }
        match kind {
            InterventionKind::Resume if !automatic => core.watchdog.exempt(&done),
            InterventionKind::Terminate => core.watchdog.ending(&done),
            _ => {}
        }
        let record = Record {
            id: new_id().to_uppercase(),
            at: now(),
            kind,
            session: session.into(),
            process: process.into(),
            pids: done.iter().map(|key| key.pid).collect(),
            starts: done.iter().map(|key| key.started).collect(),
            memory,
            reason,
            automatic,
        };
        if let Err(error) = live.log.append(&record) {
            ::log::warn!("{}: {error}", log::NAME);
        }
        core.history.insert(0, record.clone());
        core.history.truncate(live.settings.get().app.watch.log_count.max(0) as usize);
        if automatic && kind != InterventionKind::LowerPriority {
            events.push(Event::Intervention(record));
        }
        done
    }

    fn deliver(&self, events: Vec<Event>) {
        let alerts = &self.live().alerts;
        for event in events {
            match event {
                Event::Notice(notice) => alerts.notice(&notice),
                Event::Intervention(record) => alerts.intervention(&record),
                Event::Remind(item, text) => alerts.remind(&item, &text),
                Event::Slipped(item) => alerts.slipped(&item),
            }
        }
    }

    /// 更新两份状态
    fn publish(&self, core: &mut Core, part: Part) {
        let live = self.live();
        let language = live.settings.get().language;
        let (uptime, now) = (live.system.host.uptime(), now());
        let mut ends = HashMap::new();
        for item in core.pauses.items() {
            if let Some(deadline) = item.deadline {
                let at = now + deadline.saturating_sub(uptime).as_millis() as Millis;
                // 休眠使预定的时刻推后；相差无几的沿用原来的
                ends.insert(item.id.clone(), core.ends.get(&item.id).copied().filter(|known| (known - at).abs() < 2000).unwrap_or(at));
            }
        }
        core.ends = ends;
        let measured = core.samples > 1;
        if part != Part::Lists {
            self.sample.set(Sample { measured, load: core.load.clone(), cores: cores(), rows: core.rows.clone() });
        }
        i18n::with(language, || {
            let (paused, history) = lists(core);
            self.state.change(|state| {
                (state.paused, state.history) = (paused, history);
                state.pressure.text = pressure_text(&state.pressure);
                if part == Part::All || part == Part::Sample && live.visible.load(Ordering::Relaxed) {
                    (state.measured, state.memory, state.swap, state.pressure) = (measured, core.load.memory, core.load.swap, pressure(&core.load));
                    state.total = total(core.rows.iter().map(|row| &row.figures));
                    state.rows = core.rows.iter().map(shorten).collect();
                }
            });
        });
    }
}

impl Live {
    /// 采样线程曾在持有锁时出错的，内容仍然可用；不能因此无法恢复已暂停的进程
    fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn is_watched(&self) -> bool {
        self.visible.load(Ordering::Relaxed) || *self.remote_until.lock().unwrap() > self.system.host.uptime()
    }

    /// 不等到下一次，随即采样
    fn restart(&self) {
        let _ = self.wake.send(());
    }
}

impl<'a> Request<'a> {
    fn about(item: &'a Item, kind: InterventionKind) -> Self {
        Request { kind, keys: item.keys.clone(), session: &item.session, process: &item.process, memory: item.memory, reason: String::new(), automatic: true, deadline: None, action: None }
    }
}

/// 以当前的语言写出
fn lists(core: &Core) -> (Vec<PausedItem>, Vec<Intervention>) {
    let paused = core.pauses.items().iter().map(|item| PausedItem {
        id: item.id.clone(),
        process: item.process.clone(),
        count: item.keys.len() as u32,
        session: i18n::recorded(&item.session),
        memory: item.memory,
        at: item.at,
        reason: i18n::recorded(&item.reason),
        ends_at: core.ends.get(&item.id).copied(),
    });
    let history = core.history.iter().map(|record| Intervention {
        id: record.id.clone(),
        at: record.at,
        kind: record.kind,
        title: notes::title(record),
        session: i18n::recorded(&record.session),
        memory: record.memory,
        reason: i18n::recorded(&record.reason),
        automatic: record.automatic,
    });
    (paused.collect(), history.collect())
}

/// 采样线程。应用不再持有 [`Monitor`] 时结束
fn run(monitor: Weak<Monitor>, mut sampler: Sampler, woken: Receiver<()>) {
    loop {
        let Some(this) = monitor.upgrade() else { return };
        let interval = catch_unwind(AssertUnwindSafe(|| this.step(&mut sampler))).unwrap_or_else(|_| {
            // 一次出错不使看护从此停止
            ::log::error!("采样出错，稍后重新开始"); // 不译
            sampler.reset();
            Some(Duration::from_secs(10))
        });
        drop(this);
        let Some(interval) = interval else { return };
        match woken.recv_timeout(interval) {
            Ok(()) => while woken.try_recv().is_ok() {},
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn kind(action: ProcessAction) -> InterventionKind {
    match action {
        ProcessAction::Pause => InterventionKind::Pause,
        ProcessAction::Resume => InterventionKind::Resume,
        ProcessAction::Terminate => InterventionKind::Terminate,
    }
}

fn is_protected(options: &Watch, process: &str, session: &str) -> bool {
    matches(process, &options.protected_processes) || matches(session, &options.protected_sessions)
}

fn cores() -> u32 {
    std::thread::available_parallelism().map_or(1, |count| count.get() as u32)
}

/// 各会话一行；多个会话共用一个进程时无法拆分，合为一行
fn rows(snapshot: &Snapshot, usage: &HashMap<ProcessKey, Group>, ended: &str) -> Vec<PerformanceRow> {
    let mut rows: Vec<PerformanceRow> = vec![];
    let mut seen = HashSet::new();
    for session in &snapshot.sessions {
        let Some(key) = session.process.filter(|key| seen.insert(*key)) else { continue };
        let Some(group) = usage.get(&key) else { continue };
        let count = snapshot.sessions.iter().filter(|other| other.process == Some(key)).count();
        let name = if count == 1 { session.raw_name.clone() } else { recorded!("{0}（{1} 个会话）", tool_name(session.tool), count) };
        rows.push(row(key.pid, name, session.tool, group));
    }
    if let Some(group) = usage.get(&ENDED) {
        rows.push(row(ENDED.pid, ended.into(), Tool::Claude, group));
    }
    rows
}

fn row(pid: u32, name: String, tool: Tool, group: &Group) -> PerformanceRow {
    let processes = group.processes.iter().map(|process| Process {
        key: process.key,
        name: process.name.clone(),
        figures: Figures { cpu: process.cpu, memory: process.memory, gpu: process.gpu },
        is_command: process.is_command,
        paused: process.paused,
    });
    PerformanceRow {
        id: pid.to_string(),
        name,
        tool,
        figures: Figures { cpu: group.cpu, memory: group.memory, gpu: group.gpu },
        processes: processes.collect(),
        others: 0,
        other_figures: Figures { cpu: 0.0, memory: 0, gpu: None },
    }
}

/// 只列出占用最多的，其余合计；名称译为当前语言
fn shorten(row: &PerformanceRow) -> PerformanceRow {
    let (shown, rest) = row.processes.split_at(row.processes.len().min(SHOWN));
    PerformanceRow { name: i18n::recorded(&row.name), processes: shown.to_vec(), others: rest.len() as u32, other_figures: total(rest.iter().map(|process| &process.figures)), ..row.clone() }
}

fn total<'a>(figures: impl Iterator<Item = &'a Figures>) -> Figures {
    figures.fold(Figures { cpu: 0.0, memory: 0, gpu: None }, |sum, item| Figures {
        cpu: sum.cpu + item.cpu,
        memory: sum.memory + item.memory,
        gpu: item.gpu.map_or(sum.gpu, |gpu| Some(sum.gpu.unwrap_or(0.0) + gpu)),
    })
}

fn pressure(load: &Load) -> Pressure {
    let mut pressure = Pressure { level: load.level, percent: load.percent.min(100), text: String::new() };
    pressure.text = pressure_text(&pressure);
    pressure
}

/// 例如“内存压力 18%”；偏高或告急时一并注明
fn pressure_text(pressure: &Pressure) -> String {
    match pressure.level {
        PressureLevel::Normal => t!("内存压力 {0}%", pressure.percent),
        PressureLevel::Warning => t!("内存压力 {0}%，{1}", pressure.percent, t!("偏高")),
        PressureLevel::Critical => t!("内存压力 {0}%，{1}", pressure.percent, t!("告急")),
    }
}

#[cfg(test)]
mod tests;
