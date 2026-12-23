//! 根据连续采样判断异常，并给出应当采取的干预。只作判断，不执行。移植自原版 `Live/Watchdog.swift`。
//!
//! 干预对象仅限会话为执行命令而启动的进程。各种异常的阈值与处理方式由设置决定（[`Watch`]），
//! 由轻到重为：提醒、降低优先级、暂停（可恢复）、结束。次数有上限；用户选择继续运行的进程不再干预。
//! 正在监听端口的服务至多暂停，除非它自身就是持续增长的进程；已关闭的会话所遗留的进程只提醒。
//!
//! 判断一律以 `committed` 为准：内存吃紧时 `memory` 会因换出而变小，不能据以判断是否仍在增长。

use super::attribution::{Group, Usage, ENDED};
use crate::contract::{PressureLevel, ProcessKey, Response, Watch};
use crate::recorded;
use crate::settings::matches;
use crate::sys::{ControlAbilities, Load};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

/// 时长以运行时间计（休眠期间不计），内存以字节计
#[derive(Clone, Debug, PartialEq)]
pub enum Finding {
    /// 持续增长：起始与当前占用、历时、按目前速度多久后用尽可用内存
    Leak { from: u64, to: u64, span: Duration, exhausted_in: Option<Duration> },
    Leftovers { count: u32, memory: u64 },
    Limit { total: u64, limit: u64 },
    SessionLimit { memory: u64, limit: u64 },
    Shortage { percent: u32, swap: u64 },
    Cpu { percent: f64, cores: u32, span: Duration },
    Gpu { percent: f64, span: Duration },
    /// 结束占用最多的进程后，内存仍然告急
    Elsewhere,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    /// 会话名称的中文原文
    pub session: Option<String>,
    pub process: Option<String>,
    /// 所属的会话进程；已关闭的会话所遗留的为 [`ENDED`]
    pub root: Option<ProcessKey>,
    pub finding: Finding,
}

impl Notice {
    fn general(finding: Finding) -> Self {
        Notice { session: None, process: None, root: None, finding }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    LowerPriority,
    Pause,
    Terminate,
}

/// 结束进程的前提。先暂停、等待片刻后再结束时，届时须仍然成立
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Condition {
    #[default]
    Always,
    Tight,
    Critical,
}

/// 据以处理的设置
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cause {
    Leak,
    Leftover,
    Shortage,
    SessionLimit,
    Cpu,
    Gpu,
}

impl Cause {
    /// 设置中对此种情形的处理方式
    pub fn response(self, options: &Watch) -> Response {
        match self {
            Cause::Leak => options.leak,
            Cause::Leftover => options.leftover,
            Cause::Shortage => options.shortage,
            Cause::SessionLimit => options.session_limit,
            Cause::Cpu => options.cpu,
            Cause::Gpu => options.gpu,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub operation: Operation,
    pub cause: Cause,
    pub root: ProcessKey,
    pub session: String,
    pub process: String,
    pub targets: Vec<ProcessKey>,
    pub memory: u64,
    /// 中文原文，以 `recorded!` 写成
    pub reason: String,
    pub condition: Condition,
    /// 正在监听端口的不结束
    pub spares_listeners: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub notices: Vec<Notice>,
    pub actions: Vec<Action>,
    /// 系统内存吃紧或会话超过上限；系统内存告急
    pub tight: bool,
    pub critical: bool,
    /// 内存状况已恢复正常一分钟以上
    pub calm: bool,
    /// 情况紧急，应缩短采样间隔
    pub urgent: bool,
}

/// 参与判断的一组。会话名称为中文原文
#[derive(Clone, Debug)]
pub struct Watched {
    /// 会话进程；已关闭的会话所遗留的为 [`ENDED`]
    pub root: ProcessKey,
    pub session: String,
    pub group: Group,
}

/// 秒
const ACTION_WINDOW: f64 = 1800.0;
/// 结束占用最多的进程后，在此时间内再次告急，说明内存主要由会话以外的程序占用
const RELIEF_WINDOW: f64 = 300.0;
const NOTICE_INTERVAL: f64 = 600.0;
/// 同名进程新增达到此数才算不断增多
const PILE: usize = 5;

/// 同一会话中的同名进程合并判断：单个进程增长与大量进程堆积都能发现
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Family {
    root: ProcessKey,
    name: String,
}

#[derive(Clone, Copy)]
struct Point {
    at: f64,
    memory: u64,
}

/// 持续成立的状况。短暂中断不算结束
#[derive(Default)]
struct Streak {
    since: Option<f64>,
    last: f64,
}

impl Streak {
    fn update(&mut self, holds: bool, now: f64) {
        if holds {
            self.since.get_or_insert(now);
            self.last = now;
        } else if self.since.is_some() && now - self.last >= 15.0 {
            self.since = None;
        }
    }

    fn lasted(&self, now: f64) -> f64 {
        self.since.map_or(-1.0, |since| now - since)
    }
}

/// 仅因占用最多而处理的进程，以及当时各进程的占用
struct Attempt {
    at: f64,
    keys: HashSet<ProcessKey>,
    memory: HashMap<ProcessKey, u64>,
}

/// 提醒的对象与种类
type Subject = (Option<ProcessKey>, Option<String>, std::mem::Discriminant<Finding>);

struct Growth {
    from: u64,
    to: u64,
    span: f64,
    exhausted_in: Option<f64>,
}

struct Suspect<'a> {
    family: Family,
    processes: Vec<&'a Usage>,
    memory: u64,
    exhausted_in: Option<f64>,
    growing: bool,
}

struct Leftover<'a> {
    family: Family,
    processes: Vec<&'a Usage>,
    memory: u64,
}

/// 占用最多的一条命令中，占去大部分内存的进程
struct Largest<'a> {
    family: Family,
    processes: Vec<&'a Usage>,
    memory: u64,
}

pub struct Watchdog {
    /// 进程是否仍然存在。会话记录可能暂时缺失，不能以某次采样中没有出现为准
    exists: Box<dyn Fn(ProcessKey) -> bool + Send>,
    /// 本机能够执行的操作；不能执行的不作决定
    pub abilities: ControlAbilities,
    recent: HashMap<Subject, f64>,
    history: HashMap<Family, Vec<Point>>,
    traces: HashMap<ProcessKey, Vec<Point>>,
    announced_leaks: HashMap<Family, u64>,
    announced_leftovers: HashSet<Family>,
    last_active: HashMap<ProcessKey, f64>,
    exempt: HashSet<ProcessKey>,
    lowered: HashSet<ProcessKey>,
    /// 已要求结束、尚未退出的进程，不重复处理
    terminated: HashSet<ProcessKey>,
    last_heavy: Option<f64>,
    pauses: Vec<f64>,
    terminations: Vec<f64>,
    over_limit_since: Option<f64>,
    announced_limit: bool,
    pressure_since: Option<f64>,
    critical_since: Option<f64>,
    calm_since: Option<f64>,
    announced_shortage: bool,
    attempt: Option<Attempt>,
    announced_elsewhere: bool,
    /// 最近一次要求结束的时间，以及被要求结束的进程全部退出的时间
    last_termination: Option<f64>,
    last_exit: Option<f64>,
    /// 暂停对其无效的进程
    unpausable: HashSet<ProcessKey>,
    busy: Streak,
    announced_cpu: bool,
    graphics: Streak,
    announced_graphics: bool,
    over_session: HashMap<ProcessKey, f64>,
    announced_sessions: HashSet<ProcessKey>,
    last_session_action: HashMap<ProcessKey, f64>,
}

impl Watchdog {
    pub fn new(exists: impl Fn(ProcessKey) -> bool + Send + 'static) -> Self {
        Watchdog {
            exists: Box::new(exists),
            abilities: ControlAbilities { pause: true, intervene: true, graceful: true },
            recent: HashMap::new(),
            history: HashMap::new(),
            traces: HashMap::new(),
            announced_leaks: HashMap::new(),
            announced_leftovers: HashSet::new(),
            last_active: HashMap::new(),
            exempt: HashSet::new(),
            lowered: HashSet::new(),
            terminated: HashSet::new(),
            last_heavy: None,
            pauses: vec![],
            terminations: vec![],
            over_limit_since: None,
            announced_limit: false,
            pressure_since: None,
            critical_since: None,
            calm_since: None,
            announced_shortage: false,
            attempt: None,
            announced_elsewhere: false,
            last_termination: None,
            last_exit: None,
            unpausable: HashSet::new(),
            busy: Streak::default(),
            announced_cpu: false,
            graphics: Streak::default(),
            announced_graphics: false,
            over_session: HashMap::new(),
            announced_sessions: HashSet::new(),
            last_session_action: HashMap::new(),
        }
    }

    /// 用户选择让该进程继续运行，此后不再干预
    pub fn exempt(&mut self, keys: &[ProcessKey]) {
        self.exempt.extend(keys);
        self.release(keys);
    }

    /// 原定结束的进程没有结束，此后可再次处理
    pub fn release(&mut self, keys: &[ProcessKey]) {
        self.terminated.retain(|key| !keys.contains(key));
        if self.attempt.as_ref().is_some_and(|attempt| keys.iter().any(|key| attempt.keys.contains(key))) {
            self.attempt = None;
        }
    }

    /// 用户已要求结束的进程，不再处理
    pub fn ending(&mut self, keys: &[ProcessKey]) {
        self.terminated.extend(keys);
    }

    /// 暂停后随即又运行起来的进程，不再尝试暂停；需要时仍可结束
    pub fn cannot_pause(&mut self, keys: &[ProcessKey]) {
        self.unpausable.extend(keys);
    }

    /// options 为各项阈值与处理方式。干预程度的取舍都体现在其中，此处不作额外假定。
    /// uptime 为开机后的运行时间；held 为用户手动暂停的进程，不作处理。
    pub fn evaluate(&mut self, groups: &[Watched], load: &Load, cores: u32, options: &Watch, uptime: Duration, held: &HashSet<ProcessKey>) -> Outcome {
        let now = uptime.as_secs_f64();
        let mut families: BTreeMap<Family, Vec<&Usage>> = BTreeMap::new();
        for group in groups {
            for process in &group.group.processes {
                families.entry(Family { root: group.root, name: process.name.clone() }).or_default().push(process);
            }
        }
        let spans = [1.0, 2.0, 4.0, 6.0].map(|factor| f64::from(options.leak_minutes) * 60.0 * factor);
        let trees: Vec<Tree> = groups.iter().map(|group| Tree::new(&group.group.processes)).collect();
        self.track_activity(&trees, now);
        record(&mut self.history, families.iter().map(|(family, processes)| (family.clone(), sum(processes))), spans[3] + 60.0, now);
        record(&mut self.traces, everyone(groups).map(|process| (process.key, process.committed)), spans[3] + 60.0, now);
        self.pauses.retain(|at| now - at <= ACTION_WINDOW);
        self.terminations.retain(|at| now - at <= ACTION_WINDOW);

        // 系统内存状况：持续 5 秒才算，避免瞬时波动
        let hold = |holds: bool, since: Option<f64>| holds.then(|| since.unwrap_or(now));
        let lasted = |since: Option<f64>, seconds: f64| since.is_some_and(|since| now - since >= seconds);
        self.pressure_since = hold(load.level != PressureLevel::Normal, self.pressure_since);
        self.critical_since = hold(load.level == PressureLevel::Critical, self.critical_since);
        let (short, critical) = (lasted(self.pressure_since, 5.0), lasted(self.critical_since, 5.0));
        let total: u64 = everyone(groups).map(|process| process.committed).sum();
        let limit = gigabytes(options.total_limit_gb);
        let over_limit = limit > 0 && total > limit;
        self.over_limit_since = hold(over_limit, self.over_limit_since);
        let above_limit = lasted(self.over_limit_since, 30.0);
        let tight = short || above_limit;
        self.calm_since = hold(load.level == PressureLevel::Normal && !over_limit, self.calm_since);
        let calm = self.calm_since.map_or(0.0, |since| now - since);

        let mut round = Round {
            names: groups.iter().map(|group| (group.root, group.session.as_str())).collect(),
            outcome: Outcome { tight, critical, calm: calm >= 60.0, ..Outcome::default() },
            dog: self,
            groups,
            trees,
            options,
            held,
            now,
        };

        if options.shortage != Response::Ignore {
            if short && !round.dog.announced_shortage {
                round.dog.announced_shortage = true;
                round.outcome.notices.push(Notice::general(Finding::Shortage { percent: load.percent, swap: load.swap }));
            }
            // 恢复正常持续五分钟后，再次吃紧才重新提醒
            if calm > 300.0 {
                (round.dog.announced_shortage, round.dog.announced_elsewhere) = (false, false);
            }
        }
        if above_limit && !round.dog.announced_limit {
            round.dog.announced_limit = true;
            round.outcome.notices.push(Notice::general(Finding::Limit { total, limit }));
        } else if !over_limit && total < limit / 10 * 9 {
            round.dog.announced_limit = false;
        }

        let suspects = if options.leak == Response::Ignore { vec![] } else { round.suspects(&families, &spans, load.available) };
        round.dog.announced_leaks.retain(|family, _| families.contains_key(family));
        let leftovers = if options.leftover == Response::Ignore { vec![] } else { round.leftovers() };
        round.dog.announced_leftovers.retain(|family| leftovers.iter().any(|item| item.family == *family));

        // 要求结束的进程全部退出后，再留出时间让系统回收内存；始终不退出的不无限等待
        let dog = &mut *round.dog;
        dog.terminated.retain(|key| (dog.exists)(*key));
        if dog.terminated.is_empty() {
            if let Some(last) = dog.last_termination.take() {
                dog.last_exit = Some(last.max(now));
            }
        }
        let since = |time: Option<f64>| time.map_or(f64::INFINITY, |time| now - time);
        let settling = since(dog.last_termination) < f64::from(options.grace_seconds) + 60.0 || since(dog.last_exit) < 10.0 || since(dog.pauses.last().copied()) < 15.0;

        // 系统内存告急时每次只处理一组；没有可处理的，仍按各项设置处理
        let handled = critical && options.shortage.intervenes() && round.relieve(&suspects, &leftovers, settling);
        if !handled {
            round.follow_settings(&suspects, &leftovers, short, tight);
        }
        round.limit_sessions();
        if options.cpu != Response::Ignore {
            round.watch_cpu(&families, cores);
        }
        if options.gpu != Response::Ignore {
            round.watch_gpu(&families);
        }

        let suspicious = !suspects.is_empty();
        let mut outcome = round.outcome;
        self.lowered.retain(|key| (self.exists)(*key));
        self.exempt.retain(|key| (self.exists)(*key));
        self.unpausable.retain(|key| (self.exists)(*key));
        // 反复涨落或反复启动的进程会多次符合条件，同一情况十分钟内只提醒一次
        self.recent.retain(|_, at| now - *at < NOTICE_INTERVAL);
        outcome.notices.retain(|notice| {
            let key = (notice.root, notice.process.clone(), std::mem::discriminant(&notice.finding));
            let fresh = !self.recent.contains_key(&key);
            if fresh {
                self.recent.insert(key, now);
            }
            fresh
        });
        outcome.urgent = self.pressure_since.is_some() || suspicious;
        outcome
    }

    /// 下级进程仍在工作的，自身也算在工作：等待下级完成时本就不占用处理器
    fn track_activity(&mut self, trees: &[Tree], now: f64) {
        let mut next: HashMap<ProcessKey, f64> = HashMap::new();
        for tree in trees {
            for process in tree.processes {
                next.entry(process.key).or_insert_with(|| self.last_active.get(&process.key).copied().unwrap_or(now));
            }
            for process in tree.processes.iter().filter(|process| process.cpu.max(process.activity) >= 1.0 || graphics(process) >= 1.0) {
                let (mut current, mut steps) = (Some(process), 0);
                while let Some(active) = current.filter(|_| steps < 64) {
                    next.insert(active.key, now);
                    (current, steps) = (tree.parent(active), steps + 1);
                }
            }
        }
        self.last_active = next;
    }
}

/// 一次判断。各项决定依次作出，后面的须看到前面的结果
struct Round<'a> {
    dog: &'a mut Watchdog,
    groups: &'a [Watched],
    trees: Vec<Tree<'a>>,
    names: HashMap<ProcessKey, &'a str>,
    options: &'a Watch,
    held: &'a HashSet<ProcessKey>,
    now: f64,
    outcome: Outcome,
}

/// 一次处理的缘由
struct Why {
    cause: Cause,
    response: Response,
    reason: String,
    condition: Condition,
    /// 该进程自身在持续增长
    growing: bool,
    /// 计入结束的次数
    counts: bool,
}

impl Why {
    fn new(cause: Cause, response: Response, reason: String) -> Self {
        Why { cause, response, reason, condition: Condition::Always, growing: false, counts: true }
    }
}

impl<'a> Round<'a> {
    fn name(&self, root: ProcessKey) -> &'a str {
        self.names.get(&root).copied().unwrap_or_default()
    }

    fn allowed(&self, root: ProcessKey, process: &Usage) -> bool {
        self.dog.abilities.intervene
            && root != ENDED
            && process.is_command
            && !self.dog.exempt.contains(&process.key)
            && !self.dog.terminated.contains(&process.key)
            && !self.held.contains(&process.key)
            && !matches(&process.name, &self.options.protected_processes)
            && !matches(self.name(root), &self.options.protected_sessions)
    }

    /// 对该进程实际采取的操作；无需操作时为 `None`。growing 表示该进程自身在持续增长
    fn operation(&self, response: Response, root: ProcessKey, process: &Usage, growing: bool) -> Option<Operation> {
        if !self.allowed(root, process) {
            return None;
        }
        let pause = (self.dog.abilities.pause && !process.paused && !self.dog.unpausable.contains(&process.key)).then_some(Operation::Pause);
        match response {
            Response::Ignore | Response::Notify => None,
            Response::LowerPriority => (!process.lowered && !self.dog.lowered.contains(&process.key) && !process.listening).then_some(Operation::LowerPriority),
            Response::Pause => pause,
            Response::Terminate if process.listening && !growing => pause,
            // 设有等待时间而本机不能暂停的，用户来不及选择继续运行，因此不结束
            Response::Terminate => (self.dog.abilities.pause || self.options.grace_seconds <= 0).then_some(Operation::Terminate),
        }
    }

    /// 返回是否作出了决定
    fn act(&mut self, why: Why, family: &Family, processes: &[&Usage]) -> bool {
        let planned: Vec<(Option<Operation>, &Usage)> = processes.iter().map(|process| (self.operation(why.response, family.root, process, why.growing), *process)).collect();
        let mut acted = false;
        for kind in [Operation::Terminate, Operation::Pause, Operation::LowerPriority] {
            let targets: Vec<&Usage> = planned.iter().filter(|(planned, _)| *planned == Some(kind)).map(|(_, process)| *process).collect();
            if targets.is_empty() {
                continue;
            }
            let keys: Vec<ProcessKey> = targets.iter().map(|process| process.key).collect();
            match kind {
                Operation::Pause => {
                    if self.dog.pauses.len() as i64 >= i64::from(self.options.maximum_pauses) {
                        continue;
                    }
                    self.dog.pauses.push(self.now);
                }
                Operation::Terminate => {
                    if why.counts && self.dog.terminations.len() as i64 >= i64::from(self.options.maximum_terminations) {
                        continue;
                    }
                    if why.counts {
                        self.dog.terminations.push(self.now);
                    }
                    self.dog.last_termination = Some(self.now);
                    self.dog.terminated.extend(&keys);
                }
                Operation::LowerPriority => self.dog.lowered.extend(&keys),
            }
            acted = true;
            self.outcome.actions.push(Action {
                operation: kind,
                cause: why.cause,
                root: family.root,
                session: self.name(family.root).into(),
                process: family.name.clone(),
                targets: keys,
                memory: sum(&targets),
                reason: why.reason.clone(),
                condition: why.condition,
                spares_listeners: !why.growing,
            });
        }
        acted
    }

    /// 占用最多的一条命令中，占去大部分内存的进程。以命令的整棵进程树为单位：不同命令中的同名进程互不相关，不合并计算。
    /// kind 限定实际采取的操作，eligible 进一步限定进程，root 限定会话。
    fn largest(&self, response: Response, minimum: u64, root: Option<ProcessKey>, kind: Operation, eligible: impl Fn(&Usage) -> bool) -> Option<Largest<'a>> {
        let mut best: Option<Largest> = None;
        for (group, tree) in self.groups.iter().zip(&self.trees).filter(|(group, _)| root.is_none_or(|root| group.root == root)) {
            let mut commands: BTreeMap<u32, Vec<&Usage>> = BTreeMap::new();
            for process in &group.group.processes {
                if process.is_command && eligible(process) && self.operation(response, group.root, process, false) == Some(kind) {
                    commands.entry(tree.command(process).key.pid).or_default().push(process);
                }
            }
            for processes in commands.values() {
                let chosen = major(processes, |process| process.committed as f64);
                let memory = sum(&chosen);
                if memory >= minimum.max(1) && memory > best.as_ref().map_or(0, |best| best.memory) {
                    best = Some(Largest { family: Family { root: group.root, name: chosen[0].name.clone() }, processes: chosen, memory });
                }
            }
        }
        best
    }

    /// 一次只作一种操作：监听端口的服务与其他进程分开计算，各自须达到下限
    fn largest_of_any(&self, response: Response, minimum: u64, root: Option<ProcessKey>) -> Option<Largest<'a>> {
        let ending = self.largest(response, minimum, root, Operation::Terminate, |_| true);
        let pausing = self.largest(response, minimum, root, Operation::Pause, |_| true);
        match (ending, pausing) {
            (Some(ending), Some(pausing)) => Some(if pausing.memory > ending.memory { pausing } else { ending }),
            (ending, pausing) => ending.or(pausing),
        }
    }

    /// 持续增长。提醒以同名进程的合计为准；干预只针对自身确在增长的进程，或大量新增的同名进程
    fn suspects(&mut self, families: &BTreeMap<Family, Vec<&'a Usage>>, spans: &[f64], available: u64) -> Vec<Suspect<'a>> {
        let (options, now) = (self.options, self.now);
        let threshold = f64::from(options.leak_growth_mb);
        let mut suspects = vec![];
        for (family, processes) in families {
            let able: Vec<&Usage> = processes.iter().copied().filter(|process| self.allowed(family.root, process)).collect();
            let whole = self.dog.history.get(family).and_then(|points| leak(points, spans, threshold, options, available));
            let each: Vec<(&Usage, Growth)> =
                able.iter().filter_map(|process| Some((*process, leak(self.dog.traces.get(&process.key)?, spans, 64.0, options, available)?))).collect();
            let growth: f64 = each.iter().map(|(process, leak)| process.committed as f64 - leak.from as f64).sum();
            let grows = growth >= threshold * 1_048_576.0;
            let has_whole = whole.is_some();
            let from: HashMap<ProcessKey, f64> = each.iter().map(|(process, leak)| (process.key, leak.from as f64)).collect();
            let growers: Vec<&Usage> = each.iter().map(|(process, _)| *process).collect();
            let largest = || first_max(each.into_iter(), |(process, _)| process.committed as f64).map(|(_, leak)| leak);
            let Some(shown) = whole.or_else(|| if grows { largest() } else { None }) else { continue };

            if grows {
                let growing = major(&growers, |process| process.committed as f64 - from.get(&process.key).copied().unwrap_or(0.0));
                suspects.push(Suspect { family: family.clone(), memory: sum(&growing), processes: growing, exhausted_in: shown.exhausted_in, growing: true });
            } else if has_whole {
                let young = |process: &Usage| self.dog.traces.get(&process.key).and_then(|points| points.first()).is_some_and(|first| now - first.at < shown.span * 0.9);
                let new: Vec<&Usage> = able.into_iter().filter(|process| !process.listening && young(process)).collect();
                let memory = sum(&new);
                if new.len() >= PILE && memory >= megabytes(options.leak_growth_mb) {
                    suspects.push(Suspect { family: family.clone(), processes: new, memory, exhausted_in: shown.exhausted_in, growing: false });
                }
            }
            let memory = sum(processes);
            // 已提醒过的，占用再翻一倍才重新提醒
            if self.dog.announced_leaks.get(family).is_none_or(|before| memory >= before.saturating_mul(2)) {
                self.dog.announced_leaks.insert(family.clone(), memory);
                self.outcome.notices.push(Notice {
                    session: self.names.get(&family.root).map(|name| name.to_string()),
                    process: Some(family.name.clone()),
                    root: Some(family.root),
                    finding: Finding::Leak { from: shown.from, to: if has_whole { memory } else { shown.to }, span: seconds(shown.span), exhausted_in: shown.exhausted_in.map(seconds) },
                });
            }
        }
        suspects.sort_by_key(|item| std::cmp::Reverse(item.memory));
        suspects
    }

    /// 残留进程：父进程已退出，且连同全部下级进程长期没有占用处理器
    fn leftovers(&mut self) -> Vec<Leftover<'a>> {
        let mut found: BTreeMap<Family, Vec<&Usage>> = BTreeMap::new();
        for (group, tree) in self.groups.iter().zip(&self.trees) {
            for process in group.group.processes.iter().filter(|process| process.orphaned && process.is_command) {
                let whole = tree.descendants(process);
                let idle = whole.iter().all(|process| process.is_command && !process.listening && !process.paused && !self.dog.exempt.contains(&process.key));
                let since = self.dog.last_active.get(&process.key).copied().unwrap_or(self.now);
                if idle && self.now - since >= f64::from(self.options.leftover_minutes) * 60.0 {
                    found.entry(Family { root: group.root, name: process.name.clone() }).or_default().extend(whole);
                }
            }
        }
        let mut leftovers = vec![];
        for (family, processes) in found {
            let memory = sum(&processes);
            if memory < megabytes(self.options.leftover_mb) {
                continue;
            }
            if self.dog.announced_leftovers.insert(family.clone()) {
                self.outcome.notices.push(Notice {
                    session: self.names.get(&family.root).map(|name| name.to_string()),
                    process: Some(family.name.clone()),
                    root: Some(family.root),
                    finding: Finding::Leftovers { count: processes.len() as u32, memory },
                });
            }
            leftovers.push(Leftover { family, processes, memory });
        }
        leftovers.sort_by_key(|item| std::cmp::Reverse(item.memory));
        leftovers
    }

    /// 系统内存告急。返回本轮是否已有处理，或须等待先前的处理生效
    fn relieve(&mut self, suspects: &[Suspect<'a>], leftovers: &[Leftover<'a>], settling: bool) -> bool {
        let options = self.options;
        let minimum = megabytes(options.critical_minimum_mb);
        // 结束的次数用尽后改为暂停，至少使其不再增长
        let spent = options.shortage == Response::Terminate && options.maximum_terminations > 0 && self.dog.terminations.len() as i64 >= i64::from(options.maximum_terminations);
        let response = if spent { Response::Pause } else { options.shortage };
        let ends = response == Response::Terminate;

        // 刚结束过占用最多的进程而仍然告急，说明内存主要由会话以外的程序占用，不再结束其他只是较大的进程；其后才启动或增长起来的除外
        let since_critical = self.dog.critical_since.unwrap_or(self.now);
        let useless = self.dog.attempt.as_ref().filter(|attempt| since_critical <= attempt.at || self.now - attempt.at < RELIEF_WINDOW);
        let fresh = |process: &Usage| {
            let Some(attempt) = useless else { return true };
            let memory = process.committed as f64;
            memory - attempt.memory.get(&process.key).copied().unwrap_or(0) as f64 >= (memory / 2.0).min(minimum as f64)
        };
        // 同名进程增多而各自没有增长的，可能分属互不相关的命令，不据此结束；同一条命令的由占用最多一项处理
        let suspect = suspects.iter().find(|item| {
            item.growing && item.memory >= minimum && item.processes.iter().any(|process| self.operation(response, item.family.root, process, item.growing).is_some())
        });
        let ending = if ends { self.largest(response, minimum, None, Operation::Terminate, fresh) } else { None };
        // 暂停不会释放内存，因此先考虑能够结束的，除非监听端口的服务占用多得多
        let pausing = self.largest(response, minimum, None, Operation::Pause, |_| true);
        let (end, pause) = (ending.as_ref().map_or(0, |item| item.memory), pausing.as_ref().map_or(0, |item| item.memory));
        let idle: Vec<&Leftover> = leftovers.iter().filter(|item| ends && item.processes.iter().any(|process| self.allowed(item.family.root, process))).collect();
        let hopeless = useless.is_some() && !self.dog.announced_elsewhere && self.largest_of_any(response, minimum, None).is_some();
        let why = |reason: String, growing: bool, counts: bool| Why { condition: Condition::Critical, growing, counts, ..Why::new(Cause::Shortage, response, reason) };

        if settling {
            return true;
        }
        if !idle.is_empty() {
            // 闲置的残留进程一次全部结束，计为一次
            let mut handled = false;
            for item in idle {
                handled = self.act(why(recorded!("系统内存告急，结束长期闲置的残留进程"), false, !handled), &item.family, &item.processes) || handled;
            }
            return handled;
        }
        if let Some(suspect) = suspect.filter(|item| item.memory >= end.max(pause) / 2) {
            // 占用相差悬殊时，先处理真正占去内存的，而不是恰好在增长的
            return self.act(why(recorded!("系统内存告急，且该进程的内存持续增长"), true, true), &suspect.family, &suspect.processes);
        }
        if let Some(ending) = ending.filter(|item| item.memory >= pause / 2) {
            let handled = self.act(why(recorded!("系统内存告急，该进程占用最多"), false, true), &ending.family, &ending.processes);
            if handled {
                self.remember(&ending.processes);
            }
            return handled;
        }
        if let Some(pausing) = pausing {
            let handled = self.act(why(recorded!("系统内存告急，该进程占用最多"), false, true), &pausing.family, &pausing.processes);
            // 内存主要由它占用，此后同样不再结束其他只是较大的进程
            if handled && ends {
                self.remember(&pausing.processes);
            }
            return handled;
        }
        if hopeless {
            self.dog.announced_elsewhere = true;
            self.outcome.notices.push(Notice::general(Finding::Elsewhere));
        }
        false
    }

    fn remember(&mut self, processes: &[&Usage]) {
        self.dog.attempt = Some(Attempt { at: self.now, keys: processes.iter().map(|process| process.key).collect(), memory: everyone(self.groups).map(|process| (process.key, process.committed)).collect() });
    }

    /// 按各项设置处理残留与增长的进程
    fn follow_settings(&mut self, suspects: &[Suspect<'a>], leftovers: &[Leftover<'a>], short: bool, tight: bool) {
        let options = self.options;
        let condition = |only_when_tight: bool| if only_when_tight { Condition::Tight } else { Condition::Always };
        let mut counted = false;
        for item in leftovers.iter().filter(|_| tight || !options.leftover_only_when_tight) {
            let reason = if short {
                recorded!("系统内存吃紧，进程已长期闲置")
            } else if tight {
                recorded!("会话内存超过上限，进程已长期闲置")
            } else {
                recorded!("进程已长期闲置")
            };
            let why = Why { condition: condition(options.leftover_only_when_tight), counts: !counted, ..Why::new(Cause::Leftover, options.leftover, reason) };
            counted = self.act(why, &item.family, &item.processes) || counted;
        }
        for item in suspects {
            let soon = item.exhausted_in.is_some_and(|time| time <= f64::from(options.leak_exhaust_minutes) * 60.0);
            if !(tight || soon || !options.leak_only_when_tight) {
                continue;
            }
            let reason = match (short, tight, soon, item.growing) {
                (true, _, _, true) => recorded!("系统内存吃紧，且该进程的内存持续增长"),
                (true, _, _, false) => recorded!("系统内存吃紧，且同名进程不断增多"),
                (_, true, _, true) => recorded!("会话内存超过上限，且该进程的内存持续增长"),
                (_, true, _, false) => recorded!("会话内存超过上限，且同名进程不断增多"),
                (_, _, true, _) => recorded!("按目前的增长速度，可用内存将在 {0} 分钟内用尽", options.leak_exhaust_minutes),
                (_, _, _, true) => recorded!("该进程的内存持续增长"),
                _ => recorded!("同名进程不断增多"),
            };
            let why = Why { condition: condition(options.leak_only_when_tight && !soon), growing: item.growing, ..Why::new(Cause::Leak, options.leak, reason) };
            self.act(why, &item.family, &item.processes);
        }
    }

    /// 单个会话的上限。已暂停的进程不会再增长，不计入；其余的仍超过上限时继续处理
    fn limit_sessions(&mut self) {
        let (options, now, groups) = (self.options, self.now, self.groups);
        let limit = gigabytes(options.session_limit_gb);
        if limit > 0 && options.session_limit != Response::Ignore {
            for group in groups.iter().filter(|group| group.root != ENDED) {
                let memory: u64 = group.group.processes.iter().map(|process| process.committed).sum();
                if memory <= limit {
                    self.dog.over_session.remove(&group.root);
                    if memory < limit / 10 * 9 {
                        self.dog.announced_sessions.remove(&group.root);
                    }
                    continue;
                }
                let since = *self.dog.over_session.entry(group.root).or_insert(now);
                if now - since < 30.0 {
                    continue;
                }
                if self.dog.announced_sessions.insert(group.root) {
                    self.outcome.notices.push(Notice { session: Some(group.session.clone()), process: None, root: Some(group.root), finding: Finding::SessionLimit { memory, limit } });
                }
                // 正在结束的同样不计；本轮已有处理的，待其生效后再看。占用很小的命令，处理了也无济于事
                let running: u64 = group.group.processes.iter().filter(|process| !process.paused && !self.dog.terminated.contains(&process.key)).map(|process| process.committed).sum();
                let rested = self.dog.last_session_action.get(&group.root).is_none_or(|at| now - at >= f64::from(30 + options.grace_seconds));
                if !self.outcome.actions.is_empty() || running <= limit || !rested {
                    continue;
                }
                let Some(item) = self.largest_of_any(options.session_limit, limit / 10, Some(group.root)) else { continue };
                if self.act(Why::new(Cause::SessionLimit, options.session_limit, recorded!("会话内存超过上限，该进程占用最多")), &item.family, &item.processes) {
                    self.dog.last_session_action.insert(group.root, now);
                }
            }
        }
        let names = &self.names;
        self.dog.over_session.retain(|root, _| names.contains_key(root));
        self.dog.last_session_action.retain(|root, _| names.contains_key(root));
        self.dog.announced_sessions.retain(|root| names.contains_key(root));
    }

    fn watch_cpu(&mut self, families: &BTreeMap<Family, Vec<&'a Usage>>, cores: u32) {
        let (options, now) = (self.options, self.now);
        // 整组的占用含两次采样之间已结束的进程
        let percent = total(self.groups.iter().map(|group| group.group.cpu.max(total(group.group.processes.iter().map(|process| process.cpu)))));
        self.dog.busy.update(percent >= f64::from(cores) * f64::from(options.cpu_percent), now);
        let lasted = self.dog.busy.lasted(now);
        if lasted < f64::from(options.cpu_minutes) * 60.0 {
            if self.dog.busy.since.is_none() {
                self.dog.announced_cpu = false;
            }
            return;
        }
        if !self.dog.announced_cpu {
            self.dog.announced_cpu = true;
            self.outcome.notices.push(Notice::general(Finding::Cpu { percent, cores, span: seconds(lasted) }));
        }
        if options.cpu == Response::LowerPriority {
            // 从命令的最上层起降低，此后新启动的下级进程随之继承，不必逐个处理
            let mut heavy: Vec<(Family, Vec<&Usage>)> = vec![];
            for (group, tree) in self.groups.iter().zip(&self.trees) {
                let mut commands: BTreeMap<u32, (&Usage, Vec<&Usage>)> = BTreeMap::new();
                for process in group.group.processes.iter().filter(|process| process.is_command && process.cpu >= 50.0) {
                    let top = tree.command(process);
                    commands.entry(top.key.pid).or_insert_with(|| (top, vec![])).1.push(process);
                }
                for (top, processes) in commands.into_values().filter(|(top, _)| !top.lowered && !self.dog.lowered.contains(&top.key)) {
                    let Some(name) = first_max(processes.into_iter(), |process| process.cpu).map(|process| process.name.clone()) else { continue };
                    heavy.push((Family { root: group.root, name }, tree.descendants(top)));
                }
            }
            for (family, processes) in heavy {
                self.act(Why::new(Cause::Cpu, Response::LowerPriority, recorded!("会话持续占满处理器")), &family, &processes);
            }
        } else if options.cpu.intervenes() && self.dog.last_heavy.is_none_or(|at| now - at >= 60.0) {
            // 暂停或结束时每分钟只处理占用最多的一组
            let busy = families.iter().map(|(family, processes)| (family, processes.iter().copied().filter(|process| process.cpu >= 50.0 && !process.paused).collect::<Vec<_>>()));
            let busy = busy.filter(|(family, processes)| processes.iter().any(|process| self.operation(options.cpu, family.root, process, false).is_some()));
            let Some((family, processes)) = first_max(busy, |(_, processes)| total(processes.iter().map(|process| process.cpu))) else { return };
            self.dog.last_heavy = Some(now);
            self.act(Why::new(Cause::Cpu, options.cpu, recorded!("会话持续占满处理器，该进程占用最多")), family, &processes);
        }
    }

    fn watch_gpu(&mut self, families: &BTreeMap<Family, Vec<&'a Usage>>) {
        let (options, now) = (self.options, self.now);
        let percent = total(everyone(self.groups).map(graphics));
        self.dog.graphics.update(percent >= f64::from(options.gpu_percent), now);
        let lasted = self.dog.graphics.lasted(now);
        if lasted < f64::from(options.gpu_minutes) * 60.0 {
            if self.dog.graphics.since.is_none() {
                self.dog.announced_graphics = false;
            }
            return;
        }
        if self.dog.announced_graphics {
            return;
        }
        self.dog.announced_graphics = true;
        self.outcome.notices.push(Notice::general(Finding::Gpu { percent, span: seconds(lasted) }));
        let load = families.iter().map(|(family, processes)| (family, processes, total(processes.iter().map(|process| graphics(process)))));
        if let Some((family, processes, _)) = first_max(load.filter(|(_, _, percent)| *percent > 0.0), |(_, _, percent)| *percent) {
            let heavy: Vec<&Usage> = processes.iter().copied().filter(|process| graphics(process) >= 10.0).collect();
            self.act(Why::new(Cause::Gpu, options.gpu, recorded!("会话持续占满图形处理器，该进程占用最多")), family, &heavy);
        }
    }
}

/// 一组进程的上下级关系
struct Tree<'a> {
    processes: &'a [Usage],
    by_pid: HashMap<u32, &'a Usage>,
    children: HashMap<u32, Vec<&'a Usage>>,
}

impl<'a> Tree<'a> {
    fn new(processes: &'a [Usage]) -> Self {
        let mut children: HashMap<u32, Vec<&Usage>> = HashMap::new();
        for process in processes {
            if let Some(parent) = process.parent {
                children.entry(parent).or_default().push(process);
            }
        }
        Tree { processes, by_pid: processes.iter().map(|process| (process.key.pid, process)).collect(), children }
    }

    /// 自身与全部下级
    fn descendants(&self, process: &'a Usage) -> Vec<&'a Usage> {
        let (mut result, mut index, mut seen) = (vec![process], 0, HashSet::from([process.key.pid]));
        while index < result.len() {
            for child in self.children.get(&result[index].key.pid).into_iter().flatten() {
                if seen.insert(child.key.pid) {
                    result.push(child);
                }
            }
            index += 1;
        }
        result
    }

    fn parent(&self, process: &Usage) -> Option<&'a Usage> {
        process.parent.filter(|parent| *parent != process.key.pid).and_then(|parent| self.by_pid.get(&parent).copied())
    }

    /// 该进程所在命令的最上层进程
    fn command(&self, process: &'a Usage) -> &'a Usage {
        let mut top = process;
        for _ in 0..64 {
            match self.parent(top) {
                Some(next) if next.is_command => top = next,
                _ => break,
            }
        }
        top
    }
}

fn everyone(groups: &[Watched]) -> impl Iterator<Item = &Usage> {
    groups.iter().flat_map(|group| &group.group.processes)
}

fn graphics(process: &Usage) -> f64 {
    process.gpu.unwrap_or(0.0)
}

/// 标准库对空的一组给出 -0.0
fn total(values: impl Iterator<Item = f64>) -> f64 {
    values.fold(0.0, |sum, value| sum + value)
}

fn sum(processes: &[&Usage]) -> u64 {
    processes.iter().map(|process| process.committed).sum()
}

fn seconds(value: f64) -> Duration {
    Duration::try_from_secs_f64(value.max(0.0)).unwrap_or(Duration::MAX)
}

fn gigabytes(value: i32) -> u64 {
    u64::try_from(value).unwrap_or(0) << 30
}

fn megabytes(value: i32) -> u64 {
    u64::try_from(value).unwrap_or(0) << 20
}

/// 最大的一项；相同时取先出现的
fn first_max<T>(items: impl Iterator<Item = T>, value: impl Fn(&T) -> f64) -> Option<T> {
    items.map(|item| (value(&item), item)).reduce(|best, next| if next.0 > best.0 { next } else { best }).map(|(_, item)| item)
}

/// 按数值从大到小，取合计达到八成的最少几项
fn major<'a>(processes: &[&'a Usage], value: impl Fn(&Usage) -> f64) -> Vec<&'a Usage> {
    let mut ranked: Vec<(&Usage, f64)> = processes.iter().map(|process| (*process, value(process))).filter(|(_, value)| *value > 0.0).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let goal = ranked.iter().map(|(_, value)| value).sum::<f64>() * 0.8;
    let (mut reached, mut result) = (0.0, vec![]);
    for (process, value) in ranked {
        if reached >= goal {
            break;
        }
        result.push(process);
        reached += value;
    }
    result
}

/// 记录各项的变化。间隔不足 5 秒的只留最新一次，采样再密也不会过多
fn record<Key: std::hash::Hash + Eq>(points: &mut HashMap<Key, Vec<Point>>, values: impl Iterator<Item = (Key, u64)>, keep: f64, now: f64) {
    let mut earlier = std::mem::take(points);
    for (key, memory) in values {
        if points.contains_key(&key) {
            continue;
        }
        let mut list = earlier.remove(&key).unwrap_or_default();
        if list.len() >= 2 && now - list[list.len() - 2].at < 5.0 {
            list.pop();
        }
        list.push(Point { at: now, memory });
        let old = list.iter().position(|point| now - point.at <= keep).unwrap_or(0);
        list.drain(..old);
        points.insert(key, list);
    }
}

/// 持续增长：增幅达到设定值，全程几乎没有回落，后段没有放缓。加载数据、编译等先升后平的情形不符合。minimum 以 MB 计
fn leak(points: &[Point], spans: &[f64], minimum: f64, options: &Watch, available: u64) -> Option<Growth> {
    let last = points.last()?;
    for span in spans {
        let window = &points[points.iter().position(|point| last.at - point.at <= *span)?..];
        let (first, length) = (window[0], last.at - window[0].at);
        if window.len() < 8 || length < span * 0.9 {
            continue;
        }
        let (from, to) = (first.memory as f64, last.memory as f64);
        let growth = to - from;
        if growth < minimum * 1_048_576.0 || growth < from * f64::from(options.leak_growth_percent) / 100.0 {
            continue;
        }
        let (mut peak, mut fall) = (0f64, 0f64);
        for point in window {
            peak = peak.max(point.memory as f64);
            fall = fall.max(peak - point.memory as f64);
        }
        if fall > growth * 0.1 {
            continue;
        }
        // 三等分，每段都应有可观的增长
        let third = length / 3.0;
        let level = |part: f64| window.iter().rev().find(|point| point.at - first.at <= third * part + 0.001).unwrap_or(&first).memory as f64;
        let steps = [level(1.0) - from, level(2.0) - level(1.0), to - level(2.0)];
        if steps.iter().any(|step| *step < growth * 0.15) {
            continue;
        }
        let rate = steps[2] / third;
        return Some(Growth { from: first.memory, to: last.memory, span: length, exhausted_in: (rate > 0.0).then(|| available as f64 / rate) });
    }
    None
}

#[cfg(test)]
mod tests;
