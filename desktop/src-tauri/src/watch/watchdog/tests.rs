//! 由原版 `tests/watchdog.swift` 逐条移植，断言中的说明与原版相同。末尾为桌面版另有的各项。

use super::*;
use crate::contract::Response::*;
use crate::settings::{defaults, Preset};
use std::sync::{Arc, Mutex};

const GB: u64 = 1 << 30;

fn watch(preset: Preset) -> Watch {
    let mut watch = defaults().watch;
    preset.apply(&mut watch);
    watch
}

fn key(pid: u32) -> ProcessKey {
    ProcessKey { pid, started: 1 }
}

const ROOT: ProcessKey = ProcessKey { pid: 1, started: 1 };

#[derive(Default)]
struct Life {
    gone: HashSet<u32>,
    /// 被要求结束的进程，从采样中消失后即视为已退出；其他进程暂时缺失不算退出
    present: HashSet<u32>,
    ended: HashSet<u32>,
}

/// 按脚本推进时间，向看护逻辑提供采样
struct Scene {
    life: Arc<Mutex<Life>>,
    watchdog: Watchdog,
    now: f64,
    load: Load,
    options: Watch,
    held: HashSet<ProcessKey>,
    root: ProcessKey,
    notices: Vec<Notice>,
    actions: Vec<Action>,
}

/// memory 以 GB 计
fn process(name: &str, pid: u32, memory: f64) -> Usage {
    let memory = (memory * GB as f64) as u64;
    Usage {
        key: key(pid),
        name: name.into(),
        parent: None,
        cpu: 5.0,
        activity: 0.0,
        memory,
        committed: memory,
        gpu: Some(0.0),
        is_command: true,
        orphaned: false,
        listening: false,
        paused: false,
        wrote: false,
    }
}

trait Shape: Sized {
    fn cpu(self, cpu: f64) -> Self;
    fn plain(self) -> Self;
    fn orphan(self) -> Self;
    fn paused(self, paused: bool) -> Self;
    fn listening(self) -> Self;
    fn parent(self, parent: u32) -> Self;
    fn wrote(self, wrote: bool) -> Self;
}

impl Shape for Usage {
    fn cpu(self, cpu: f64) -> Self {
        Usage { cpu, ..self }
    }
    fn plain(self) -> Self {
        Usage { is_command: false, ..self }
    }
    fn orphan(self) -> Self {
        Usage { orphaned: true, ..self }
    }
    fn paused(self, paused: bool) -> Self {
        Usage { paused, ..self }
    }
    fn listening(self) -> Self {
        Usage { listening: true, ..self }
    }
    fn parent(self, parent: u32) -> Self {
        Usage { parent: Some(parent), ..self }
    }
    fn wrote(self, wrote: bool) -> Self {
        Usage { wrote, ..self }
    }
}

impl Scene {
    fn new() -> Self {
        let life: Arc<Mutex<Life>> = Arc::default();
        let known = life.clone();
        let exists = move |key: ProcessKey| {
            let life = known.lock().unwrap();
            !life.gone.contains(&key.pid) && (life.present.contains(&key.pid) || !life.ended.contains(&key.pid))
        };
        let mut scene = Scene {
            life,
            watchdog: Watchdog::new(exists),
            now: 2_000_000.0,
            load: Load { memory: 36 * GB, available: 0, swap: 0, percent: 0, level: PressureLevel::Normal },
            options: watch(Preset::Full),
            held: HashSet::new(),
            root: ROOT,
            notices: vec![],
            actions: vec![],
        };
        scene.free(60);
        scene
    }

    /// 内存告急
    fn critical() -> Self {
        let mut scene = Self::new();
        scene.load.level = PressureLevel::Critical;
        scene
    }

    /// 内存吃紧
    fn tight() -> Self {
        let mut scene = Self::new();
        scene.load.level = PressureLevel::Warning;
        scene
    }

    /// 可用内存的百分比
    fn free(&mut self, percent: u64) -> &mut Self {
        (self.load.available, self.load.percent) = (self.load.memory / 100 * percent, 100 - percent as u32);
        self
    }

    fn run(&mut self, seconds: f64, processes: impl Fn(&Scene, f64) -> Vec<Usage>) {
        self.run_by(10.0, seconds, processes);
    }

    fn run_by(&mut self, step: f64, seconds: f64, processes: impl Fn(&Scene, f64) -> Vec<Usage>) {
        let mut elapsed = 0.0;
        while elapsed <= seconds {
            let list = processes(self, elapsed);
            self.life.lock().unwrap().present = list.iter().map(|process| process.key.pid).collect();
            let watched = Watched { root: self.root, session: "会话".into(), group: Group { processes: list, ..Group::default() } };
            let outcome = self.watchdog.evaluate(&[watched], &self.load, &self.options, Duration::from_secs_f64(self.now), &self.held);
            self.life.lock().unwrap().ended.extend(outcome.actions.iter().filter(|action| action.operation == Operation::Terminate).flat_map(|action| action.targets.iter().map(|key| key.pid)));
            self.notices.extend(outcome.notices);
            self.actions.extend(outcome.actions);
            self.now += step;
            elapsed += step;
        }
    }

    fn leaks(&self) -> usize {
        self.notices.iter().filter(|notice| matches!(notice.finding, Finding::Leak { .. })).count()
    }

    fn leftovers(&self) -> bool {
        self.notices.iter().any(|notice| matches!(notice.finding, Finding::Leftovers { .. }))
    }

    fn elsewhere(&self) -> usize {
        self.notices.iter().filter(|notice| notice.finding == Finding::Elsewhere).count()
    }

    fn spins(&self) -> usize {
        self.notices.iter().filter(|notice| matches!(notice.finding, Finding::Spinning { .. })).count()
    }

    /// 除已要求结束的进程外，其余照常存在
    fn alive(&self, list: Vec<Usage>) -> Vec<Usage> {
        list.into_iter().filter(|process| !self.actions.iter().any(|action| action.operation == Operation::Terminate && action.targets.contains(&process.key))).collect()
    }

    /// 从未处理过的
    fn untouched(&self, list: Vec<Usage>) -> Vec<Usage> {
        list.into_iter().filter(|process| !self.actions.iter().any(|action| action.targets.contains(&process.key))).collect()
    }

    fn count(&self, operation: Operation) -> usize {
        self.actions.iter().filter(|action| action.operation == operation).count()
    }

    /// 各次处理的进程名
    fn names(&self) -> Vec<&str> {
        self.actions.iter().map(|action| action.process.as_str()).collect()
    }

    fn acted_on(&self, name: &str) -> bool {
        self.actions.iter().any(|action| action.process == name)
    }
}

fn pids(action: &Action) -> Vec<u32> {
    let mut pids: Vec<u32> = action.targets.iter().map(|key| key.pid).collect();
    pids.sort();
    pids
}

use Operation::{Pause as Stop, Terminate as End};

#[test]
fn growth() {
    let mut s = Scene::new();
    s.run(900.0, |_, t| vec![process("tool", 2, 1.0 + t / 900.0 * 2.5)]);
    assert!(s.leaks() == 1 && s.actions.is_empty(), "内存持续增长：提醒一次；内存充足时不干预");

    let mut s = Scene::new();
    s.run(1800.0, |_, t| vec![process("build", 2, if t < 120.0 { 1.0 + t / 20.0 } else { 7.0 })]);
    assert_eq!(s.leaks(), 0, "先升后平（加载数据、编译）不算泄漏");
    let mut s = Scene::new();
    s.run(1800.0, |_, t| vec![process("saw", 2, 2.0 + 2.0 * (t / 200.0).fract())]);
    assert_eq!(s.leaks(), 0, "反复涨落（垃圾回收）不算泄漏");
    let mut s = Scene::new();
    s.run(1800.0, |_, t| (0..(1.0 + t / 60.0) as u32).map(|n| process("node", 10 + n, 0.1)).collect());
    assert!(s.leaks() >= 1, "同名进程越积越多时提醒");

    let mut s = Scene::new();
    s.free(12);
    s.run(900.0, |_, t| vec![process("tool", 2, 1.0 + t / 60.0)]);
    assert!(s.count(Stop) >= 1 && s.count(End) == 0, "可用内存将在 15 分钟内用尽时暂停");
    let mut s = Scene::new();
    s.free(12);
    s.run(900.0, |_, t| vec![process("claude", 1, 1.0 + t / 60.0).plain()]);
    assert!(s.leaks() >= 1 && s.actions.is_empty(), "会话进程自身增长时只提醒，不干预");
    let mut s = Scene::new();
    s.free(12);
    s.options = watch(Preset::Notify);
    s.run(900.0, |_, t| vec![process("tool", 2, 1.0 + t / 60.0)]);
    assert!(s.leaks() >= 1 && s.actions.is_empty(), "仅提醒时不干预");
    let mut s = Scene::new();
    s.free(12);
    s.watchdog.exempt(&[key(2)]);
    s.run(900.0, |_, t| vec![process("tool", 2, 1.0 + t / 60.0)]);
    assert!(s.actions.is_empty(), "用户选择继续运行的进程不再干预");
}

#[test]
fn critical_memory() {
    let mut s = Scene::new();
    s.run(400.0, |_, t| vec![process("tool", 2, 2.0 + t / 60.0)]);
    s.load.level = PressureLevel::Critical;
    s.run(10.0, |_, t| vec![process("tool", 2, 9.0 + t / 60.0)]);
    assert!(s.actions.last().is_some_and(|action| action.operation == End && pids(action) == [2]), "系统内存告急时结束持续增长的进程");
    let mut s = Scene::critical();
    let tool = |_: &Scene, _: f64| vec![process("tool", 2, 20.0)];
    s.run_by(1.0, 0.0, tool);
    s.run_by(1.0, 3.0, tool);
    s.load.level = PressureLevel::Normal;
    s.run_by(1.0, 20.0, tool);
    assert!(s.actions.is_empty(), "告急须持续数秒才算");
    let mut s = Scene::critical();
    s.options = watch(Preset::Pause);
    s.run(600.0, |_, t| vec![process("tool", 2, 2.0 + t / 60.0)]);
    assert_eq!(s.count(End), 0, "仅暂停时任何情况下都不结束进程");
    let mut s = Scene::critical();
    s.run(1700.0, |s, t| {
        let list = (0..40).map(|n| {
            let name = format!("p{n}");
            let paused = s.actions.iter().any(|action| action.operation == Stop && action.process == name);
            process(&name, 100 + n, 5.0 + t / 100.0).paused(paused)
        });
        s.alive(list.collect())
    });
    assert_eq!(s.count(End), defaults().watch.maximum_terminations as usize, "半小时内的结束次数有上限");
    let mut s = Scene::critical();
    s.run(60.0, |_, _| vec![process("small", 2, 1.0)]);
    assert!(s.actions.is_empty(), "占用不大的进程，告急时也不结束");
}

#[test]
fn leftovers() {
    let mut s = Scene::new();
    let idle = |_: &Scene, _: f64| (0..20).map(|n| process("dotnet", 10 + n, 0.1).cpu(0.0).orphan()).collect::<Vec<_>>();
    s.run(700.0, idle);
    assert!(s.notices.iter().any(|notice| matches!(notice.finding, Finding::Leftovers { count: 20, .. })) && s.actions.is_empty(), "闲置的残留进程：提醒，内存充足时不结束");
    s.load.level = PressureLevel::Warning;
    s.run(20.0, idle);
    assert!(s.actions.first().is_some_and(|action| action.operation == End && action.targets.len() == 20), "内存吃紧时结束闲置的残留进程");
    let mut s = Scene::tight();
    s.run(900.0, |_, _| vec![process("server", 9, 3.0).cpu(4.0).orphan(), process("child", 8, 3.0).cpu(0.0)]);
    assert_eq!(s.count(End), 0, "仍在工作或未脱离会话的进程不算残留");

    let mut s = Scene::tight();
    s.run(900.0, |_, _| vec![process("node", 9, 3.0).cpu(0.0).orphan().listening()]);
    assert!(s.actions.is_empty() && s.notices.len() == 1, "正在监听端口的服务不算残留");
}

#[test]
fn limits_and_processors() {
    let mut s = Scene::new();
    s.options.total_limit_gb = 20;
    s.run(100.0, |_, _| vec![process("tool", 2, 24.0)]);
    assert!(s.notices.len() == 1 && s.actions.is_empty(), "超过会话内存上限时提醒一次");
}

/// 处理器空转：命令已经结束，没有会话在等待
#[test]
fn spinning() {
    // 每 90 秒换一批的编译进程
    let batch = |name: &str, t: f64| (0..14).map(|n| process(name, 100 + (t / 90.0) as u32 * 14 + n, 0.5).cpu(98.0).parent(2)).collect::<Vec<_>>();
    let mut s = Scene::new();
    s.run(3600.0, |_, t| [vec![process("swift-build", 2, 0.1).cpu(1.0), process("swift-frontend", 3, 1.0).cpu(1350.0).parent(2)], batch("clang", t)].concat());
    assert!(s.notices.is_empty() && s.actions.is_empty(), "会话正在执行的编译占满处理器一小时，既不提醒也不干预");
    let mut s = Scene::new();
    s.run(3600.0, |_, t| [vec![process("cargo", 2, 0.1).cpu(1.0).orphan()], batch("rustc", t)].concat());
    assert!(s.notices.is_empty(), "脱离会话的编译由短命进程组成，不算空转");
    let mut s = Scene::new();
    s.run(3600.0, |_, t| vec![process("render", 2, 1.0).cpu(1350.0).orphan().wrote(t % 200.0 == 0.0)]);
    assert!(s.notices.is_empty(), "脱离会话而不时写入文件的不算空转");
    let mut s = Scene::new();
    s.run(3600.0, |_, t| vec![process("render.sh", 2, 1.0).cpu(0.0).orphan().wrote(t % 200.0 == 0.0), process("worker", 3, 1.0).cpu(100.0).parent(2)]);
    assert!(s.notices.is_empty(), "写入文件的是同一条命令的其他进程时同样如此");
    let mut s = Scene::new();
    s.run(900.0, |_, _| vec![process("node", 2, 1.0).cpu(100.0).orphan().listening(), process("child", 3, 1.0).cpu(100.0).parent(2), process("mcp", 4, 1.0).cpu(100.0).plain().orphan()]);
    assert!(s.notices.is_empty(), "监听端口的服务及其下级、MCP 服务不算空转");
    let mut s = Scene::new();
    s.run(900.0, |_, _| vec![Usage { gpu: Some(40.0), ..process("render", 2, 1.0).cpu(100.0).orphan() }]);
    assert!(s.notices.is_empty(), "占用图形处理器的不算空转");

    let spin = |paused: bool| vec![process("python3", 2, 1.0).cpu(if paused { 0.0 } else { 99.0 }).orphan().paused(paused), process("clang", 3, 1.0).cpu(1200.0)];
    let mut s = Scene::new();
    s.run(280.0, |_, _| spin(false));
    assert!(s.notices.is_empty(), "时间不足不提醒");
    s.run(3000.0, |_, _| spin(false));
    assert!(s.spins() == 1 && s.notices.len() == 1 && s.notices[0].process.as_deref() == Some("python3") && s.actions.is_empty(), "命令结束后仍占用处理器而没有写入文件的：提醒一次；全自动时也只提醒");
    let mut s = Scene::new();
    s.options.cpu = Pause;
    s.run(900.0, |s, _| spin(s.count(Stop) > 0));
    assert!(s.spins() == 1 && s.actions.len() == 1 && s.count(Stop) == 1 && pids(&s.actions[0]) == [2], "设为暂停时只暂停空转的进程，不牵连正在编译的");
    let mut s = Scene::new();
    s.options.cpu = Terminate;
    s.run(900.0, |s, _| s.alive(spin(false)));
    assert!(s.actions.len() == 1 && s.count(End) == 1 && pids(&s.actions[0]) == [2], "设为结束时同样如此");
    let mut s = Scene::new();
    s.options.cpu = Ignore;
    s.run(900.0, |_, _| spin(false));
    assert!(s.notices.is_empty(), "设为不处理时不提醒");
    let mut s = Scene::new();
    s.watchdog.exempt(&[key(2)]);
    s.run(900.0, |_, _| spin(false));
    assert!(s.notices.is_empty(), "用户选择继续运行的不再提醒");
    let mut s = Scene::new();
    (s.options.cpu, s.root) = (Terminate, ENDED);
    s.run(900.0, |_, _| spin(false));
    assert!(s.spins() == 1 && s.actions.is_empty(), "已关闭的会话所遗留的只提醒");
    let mut s = Scene::new();
    s.run(400.0, |_, t| vec![process("python3", 2, 1.0).cpu(if t == 200.0 { 30.0 } else { 99.0 }).orphan()]);
    assert_eq!(s.spins(), 1, "偶尔一次较低不中断计时");
}

#[test]
fn custom_settings() {
    let mut s = Scene::new();
    (s.options.leak_growth_mb, s.options.leak_growth_percent, s.options.leak_minutes, s.options.leak_only_when_tight, s.options.leak) = (200, 10, 2, false, Terminate);
    s.run(150.0, |_, t| vec![process("tool", 2, 1.0 + t / 400.0)]);
    assert!(s.leaks() == 1 && s.count(End) == 1, "自定义泄漏阈值，一经发现即结束");
    let mut s = Scene::tight();
    (s.options.leak, s.options.shortage) = (Ignore, Ignore);
    s.run(900.0, |_, t| vec![process("tool", 2, 1.0 + t / 60.0)]);
    assert!(s.notices.is_empty() && s.actions.is_empty(), "设为不处理的项目既不提醒也不干预");
    let mut s = Scene::new();
    s.free(12);
    s.options.protected_processes = vec!["TOO".into()];
    s.run(900.0, |_, t| vec![process("tool", 2, 1.0 + t / 60.0)]);
    assert!(s.leaks() >= 1 && s.actions.is_empty(), "受保护的进程只提醒");
    let mut s = Scene::new();
    s.free(12);
    s.options.protected_sessions = vec!["会".into()];
    s.run(900.0, |_, t| vec![process("tool", 2, 1.0 + t / 60.0)]);
    assert!(s.actions.is_empty(), "受保护的会话不干预");
    let mut s = Scene::new();
    (s.options.session_limit_gb, s.options.session_limit) = (6, Pause);
    s.run(120.0, |s, _| vec![process("small", 2, 2.0), process("big", 3, 5.0).paused(!s.actions.is_empty())]);
    assert!(s.notices.len() == 1 && s.names() == ["big"], "单个会话超过上限：提醒，并暂停占用最多的进程");
    let mut s = Scene::new();
    (s.options.gpu, s.options.gpu_minutes) = (Notify, 1);
    s.run(120.0, |_, _| vec![Usage { gpu: Some(97.0), ..process("render", 2, 1.0).cpu(1.0) }]);
    assert_eq!(s.notices.len(), 1, "图形处理器持续占满时提醒");
    let mut s = Scene::critical();
    s.options.maximum_terminations = 0;
    s.run(600.0, |_, _| vec![process("tool", 2, 20.0)]);
    assert!(s.actions.is_empty(), "次数上限设为零时不结束进程");
}

/// 只处理真正造成问题的进程
#[test]
fn the_real_cause() {
    let mut s = Scene::new();
    s.run(400.0, |_, t| vec![process("swift-frontend", 2, 1.0 + t / 250.0), process("hog", 3, 25.0)]);
    s.load.level = PressureLevel::Critical;
    s.run_by(1.0, 10.0, |_, t| vec![process("swift-frontend", 2, 2.6 + t / 250.0), process("hog", 3, 25.0)]);
    assert_eq!(s.actions.iter().filter(|action| action.operation == End).map(|action| action.process.as_str()).collect::<Vec<_>>(), ["hog"], "告急时先处理占去内存的，而不是恰好在增长的");
    let mut s = Scene::new();
    s.run(400.0, |_, t| vec![process("node", 2, 2.0 + t / 100.0), process("node", 3, 0.2).listening(), process("mongod", 4, 5.0).listening()]);
    s.load.level = PressureLevel::Critical;
    s.run(120.0, |s, t| {
        let mut list = vec![process("node", 3, 0.2).listening(), process("mongod", 4, 5.0).paused(s.acted_on("mongod")).listening()];
        if t < 20.0 {
            list.push(process("node", 2, 6.2));
        }
        list
    });
    assert!(s.actions.iter().find(|action| action.operation == End).map(pids) == Some(vec![2]) && s.count(End) == 1, "同名进程中只结束持续增长的一个");
    assert!(
        s.actions.iter().filter(|action| pids(action) == [4]).map(|action| action.operation).collect::<Vec<_>>() == [Stop] && !s.actions.iter().any(|action| action.targets.contains(&key(3))),
        "正在监听端口的服务至多暂停"
    );
    let mut s = Scene::critical();
    s.options.leak_only_when_tight = false;
    s.run(400.0, |s, t| vec![process("tool", 2, 1.0 + t / 250.0).paused(!s.actions.is_empty())]);
    assert!(s.count(Stop) == 1 && s.count(End) == 0, "告急而没有达到占用下限的进程时，仍按泄漏的设置处理");
}

/// 父进程等待下级完成
#[test]
fn waiting_parents() {
    let mut s = Scene::tight();
    s.run(900.0, |_, _| vec![process("python3", 2, 3.0).cpu(0.0).orphan(), process("python3", 3, 0.3).cpu(97.0).parent(2), process("python3", 4, 0.3).cpu(0.0).parent(3)]);
    assert!(!s.leftovers() && s.actions.is_empty(), "下级进程仍在工作的父进程不算残留");
    s.run(900.0, |_, _| vec![process("python3", 2, 3.0).cpu(0.0).orphan(), process("python3", 3, 0.3).cpu(0.0).parent(2)]);
    assert_eq!(s.actions.first().map(pids), Some(vec![2, 3]), "全部闲置后，连同下级进程一并结束");
    let mut s = Scene::critical();
    s.root = ENDED;
    s.run(900.0, |_, _| vec![process("java", 2, 6.0).cpu(0.0).orphan()]);
    assert!(s.actions.is_empty() && s.leftovers(), "已关闭的会话所遗留的进程只提醒");
}

/// 内存主要由其他程序占用
#[test]
fn memory_used_elsewhere() {
    let mut s = Scene::critical();
    s.run(600.0, |s, _| s.untouched((0..8).map(|n| process(&format!("job{n}"), 10 + n, 4.5)).collect()));
    assert!(s.count(End) == 1 && s.elsewhere() == 1, "结束占用最多的进程后没有好转，不再继续，并提醒一次");

    let mut s = Scene::critical();
    s.run(10.0, |s, _| s.alive(vec![process("tool", 2, 24.0)]));
    s.load.level = PressureLevel::Normal;
    s.run(150.0, |_, _| vec![]);
    s.load.level = PressureLevel::Critical;
    s.run(60.0, |_, _| vec![process("tool", 3, 24.0)]);
    assert_eq!(s.actions.iter().map(|action| action.targets[0].pid).collect::<Vec<_>>(), [2, 3], "结束后又启动的同一命令再次占满内存时，照常处理");
    let mut s = Scene::critical();
    s.run(200.0, |s, _| if s.actions.is_empty() { vec![process("a", 2, 8.0), process("b", 3, 7.0)] } else { vec![process("b", 3, 7.0)] });
    assert!(s.elsewhere() > 0 && s.actions.len() == 1, "一直告急时不继续结束没有增长的进程");
    s.load.level = PressureLevel::Warning;
    s.run(1200.0, |_, _| vec![process("b", 3, 7.0)]);
    s.load.level = PressureLevel::Critical;
    s.run(60.0, |_, _| vec![process("b", 3, 7.0), process("c", 4, 25.0)]);
    assert!(s.actions.len() == 2 && s.actions[1].process == "c", "此后新出现的大进程仍会处理");
    let mut s = Scene::critical();
    s.run(120.0, |s, _| s.alive(vec![process("mongod", 2, 6.0).listening(), process("job", 3, 5.5)]));
    assert!(s.actions.first().is_some_and(|action| action.process == "job" && action.operation == End), "先结束能够结束的，而不是先暂停监听端口的服务");
}

/// 是否真在增长
#[test]
fn who_is_growing() {
    let mut s = Scene::tight();
    s.watchdog.exempt(&[key(2)]);
    s.run(600.0, |_, t| vec![process("python3", 2, 2.0 + t / 100.0), process("python3", 3, 1.8)]);
    s.load.level = PressureLevel::Critical;
    s.run(60.0, |_, t| vec![process("python3", 2, 8.0 + t / 100.0), process("python3", 3, 1.8)]);
    assert!(s.leaks() >= 1 && s.actions.is_empty(), "增长的是用户选择继续运行的进程时，不牵连同名的其他进程");
    let mut s = Scene::tight();
    s.run(600.0, |_, t| {
        let mut list = vec![process("node", 2, 1.0 + t / 100.0).plain()];
        if t > 100.0 {
            list.push(process("node", 3, 1.5));
        }
        list
    });
    assert!(s.leaks() >= 1 && s.actions.is_empty(), "增长的是 MCP 服务时，不牵连同名的命令");
    let mut s = Scene::new();
    s.run(400.0, |_, t| (0..3).filter(|n| f64::from(*n) * 90.0 <= t).map(|n| process("node", 10 + n, 1.8).listening()).collect());
    s.load.level = PressureLevel::Critical;
    s.run(60.0, |_, _| (0..3).map(|n| process("node", 10 + n, 1.8).listening()).collect());
    assert_eq!(s.count(End), 0, "先后启动、各自平稳的服务不算增长，不会结束");
    let mut s = Scene::tight();
    s.run(600.0, |_, t| (0..8).map(|n| process("worker", 10 + n, 0.5 + t / 1500.0)).collect());
    assert!(s.count(Stop) >= 1 && s.actions[0].targets.len() >= 6, "多个同名进程各自少量增长、合计较多时一并处理");
    let mut s = Scene::tight();
    s.run(900.0, |_, t| (0..(1.0 + t / 30.0) as u32).map(|n| process("jest", 10 + n, 0.2)).collect());
    assert!(s.count(Stop) >= 1 && s.actions[0].reason.contains("不断增多"), "同名进程越积越多时，内存吃紧即暂停新增的");
}

/// 手动暂停、无法暂停，以及由短命子进程完成工作的脚本
#[test]
fn special_cases() {
    let mut s = Scene::critical();
    s.held = HashSet::from([key(2)]);
    s.run(120.0, |_, _| vec![process("parked", 2, 8.0).paused(true)]);
    assert!(s.actions.is_empty(), "用户手动暂停的进程不作处理");
    let mut s = Scene::new();
    s.free(12);
    s.watchdog.cannot_pause(&[key(2)]);
    s.run(900.0, |_, t| vec![process("tool", 2, 1.0 + t / 60.0)]);
    assert!(s.actions.is_empty(), "暂停无效的进程不再反复暂停");
    s.load.level = PressureLevel::Critical;
    s.run(20.0, |_, t| vec![process("tool", 2, 16.0 + t / 60.0)]);
    assert_eq!(s.count(End), 1, "暂停无效的进程，告急时仍可结束");
    let mut s = Scene::tight();
    s.run(900.0, |_, _| vec![Usage { activity: 9.0, ..process("build.sh", 2, 3.0).cpu(0.0).orphan() }]);
    assert!(s.actions.is_empty(), "由短命子进程完成工作的脚本不算闲置");
}

/// 结束之后
#[test]
fn after_ending() {
    let mut s = Scene::critical();
    s.run(1500.0, |s, t| {
        let mut list = vec![process("old", 2, 24.0), process("steady", 3, 12.0)];
        if t >= 60.0 {
            list.push(process("new", 4, ((t - 60.0) / 2.0).min(11.5)));
        }
        s.alive(list)
    });
    assert_eq!(s.names(), ["old", "new"], "已有更大而平稳的进程时，之后新出现的大进程照样处理");
    let mut s = Scene::critical();
    s.options.leak_minutes = 1;
    s.run(3600.0, |s, t| if t == 100.0 { vec![] } else { s.alive(vec![process("a", 2, 8.0), process("b", 3, 7.0), process("c", 4, 6.0)]) });
    assert_eq!(s.count(End), 1, "长时间告急或采样暂时缺失后，平稳的进程仍不会逐个结束");
    let mut s = Scene::critical();
    s.run(300.0, |s, _| s.alive(vec![process("hog", 2, 10.0), process("node", 3, 3.2).listening(), process("node", 4, 1.2)]));
    assert_eq!(s.names(), ["hog"], "同名的服务与普通进程分开计算，不凑成下限");
    let mut s = Scene::critical();
    s.run(120.0, |s, _| s.alive(vec![process("server", 2, 30.0).paused(s.count(Stop) > 0).listening(), process("job", 3, 5.0)]));
    assert!(s.names() == ["server"] && s.actions[0].operation == Stop, "监听端口的服务占用多得多时使其停住，不牵连其他平稳的进程");
    let mut s = Scene::critical();
    s.run(20.0, |_, _| vec![process("one", 2, 12.0), process("two", 3, 10.0)]);
    s.watchdog.exempt(&[key(2)]);
    s.run(60.0, |s, _| {
        let mut list = s.alive(vec![process("two", 3, 10.0)]);
        list.push(process("one", 2, 12.0));
        list
    });
    assert!(s.names() == ["one", "two"] && s.elsewhere() == 0, "用户选择继续运行后，按没有结束过处理");

    let idle = || (0..5).map(|n| process(&format!("idle{n}"), 10 + n, 1.1).cpu(0.0).orphan()).collect::<Vec<_>>();
    let mut s = Scene::new();
    s.run(700.0, |_, _| idle());
    s.load.level = PressureLevel::Critical;
    s.run(60.0, |s, _| {
        let mut list = idle();
        list.push(process("hog", 2, 25.0));
        s.alive(list)
    });
    assert!(s.actions.iter().rfind(|action| action.operation == End).is_some_and(|action| action.process == "hog") && s.count(End) == 6, "残留进程全部结束后，随即处理占去内存的");
    let mut s = Scene::new();
    s.run(700.0, |_, _| idle());
    s.load.level = PressureLevel::Critical;
    s.run(30.0, |s, _| s.alive(idle()));
    assert_eq!(s.count(End), 5, "残留进程一次全部结束");
    let mut s = Scene::new();
    s.run(400.0, |_, t| vec![process("stuck", 2, 2.0 + t / 20.0), process("job", 3, 5.0)]);
    s.load.level = PressureLevel::Critical;
    s.run_by(5.0, 50.0, |_, _| vec![process("stuck", 2, 22.0), process("job", 3, 5.0)]);
    assert!(s.count(End) == 1 && s.actions.iter().all(|action| action.process == "stuck"), "被要求结束的进程尚未退出时，不处理下一个");
    let mut s = Scene::critical();
    s.options.maximum_terminations = 1;
    s.run(200.0, |s, t| s.alive(vec![process("x", 2, 6.0 + t / 50.0), process("y", 3, if t > 100.0 { 14.0 } else { 1.0 }).paused(s.count(Stop) > 0)]));
    assert!(s.count(End) == 1 && s.actions.iter().any(|action| action.operation == Stop && action.process == "y"), "结束的次数用尽后改为暂停");
}

#[test]
fn commands_are_whole() {
    let mut s = Scene::critical();
    s.run(300.0, |s, _| s.alive((0..5).map(|n| process("python3", 10 + n, 1.3)).collect()));
    assert!(s.actions.is_empty(), "不同命令中的同名进程互不相关，不合并计算");
    let mut s = Scene::critical();
    s.run(20.0, |s, _| s.alive(vec![process("cargo", 2, 0.2), process("rustc", 3, 3.0).parent(2), process("ld", 4, 3.0).parent(2)]));
    assert!(s.actions.len() == 1 && pids(&s.actions[0]) == [3, 4], "同一条命令的各级进程合并计算");
    let mut s = Scene::critical();
    s.run_by(3.0, 200.0, |s, t| s.alive(vec![process("first", 2, 12.0), process("second", 3, 9.0 + t * 4.0 / 60.0)]));
    assert_eq!(s.names(), ["first", "second"], "结束后又增长数 GB 的进程随即处理，不必等到翻倍");
    let mut s = Scene::new();
    s.run(1700.0, |_, t| if t % 340.0 < 330.0 { vec![process("job", 100 + (t / 340.0) as u32, 0.5 + t % 340.0 / 60.0)] } else { vec![] });
    assert!((1..=3).contains(&s.leaks()), "反复启动的同类任务，十分钟内只提醒一次：{}", s.leaks());
}

#[test]
fn choices_of_the_user() {
    // 单个会话的上限只处理有意义的
    let mut s = Scene::new();
    (s.options.session_limit_gb, s.options.session_limit) = (6, Pause);
    s.run(300.0, |_, _| vec![process("claude", 1, 3.5).plain(), process("node", 5, 3.0).plain(), process("git", 2, 0.05)]);
    assert!(s.actions.is_empty() && s.notices.len() == 1, "超出上限的不是命令时，不去处理占用很小的命令");

    let train = |_: &Scene, _: f64| vec![process("train", 2, 8.0)];
    let mut s = Scene::critical();
    s.watchdog.exempt(&[key(2)]);
    s.run(30.0, train);
    s.run(10.0, |_, _| vec![]);
    s.run(60.0, train);
    assert!(s.actions.is_empty(), "会话记录暂时缺失后，用户选择继续运行的进程仍不干预");
    s.life.lock().unwrap().gone = HashSet::from([2]);
    s.run(0.0, |_, _| vec![]);
    s.life.lock().unwrap().gone.clear();
    s.run(30.0, train);
    assert_eq!(s.actions.len(), 1, "进程退出后不再保留该选择");

    // 单个会话的上限
    let mut s = Scene::new();
    (s.options.session_limit_gb, s.options.session_limit) = (10, Pause);
    s.run(600.0, |s, _| vec![process("a", 2, 11.0).paused(!s.actions.is_empty()), process("b", 3, 1.0)]);
    assert_eq!(s.names(), ["a"], "暂停后其余进程未超过上限，不再处理");
    s.run(600.0, |s, t| vec![process("a", 2, 11.0).paused(true), process("b", 3, (1.0 + t / 20.0).min(30.0)).paused(s.actions.len() > 1)]);
    assert_eq!(s.names(), ["a", "b"], "其余进程又超过上限时继续处理");
}

// ───────────── 桌面版另有的 ─────────────

/// 本机不能做到的，不作决定；提醒照常
#[test]
fn abilities_limit_the_decisions() {
    let growing = |s: &Scene, t: f64| s.alive(vec![process("tool", 2, 6.0 + t / 60.0), process("server", 3, 12.0).listening(), process("idle", 4, 2.0).cpu(0.0).orphan()]);
    // Windows 10：不能识别命令，也不能暂停
    let mut s = Scene::critical();
    s.watchdog.abilities = ControlAbilities { pause: false, intervene: false, graceful: false };
    (s.options.session_limit_gb, s.options.session_limit, s.options.cpu) = (6, Terminate, Pause);
    s.run(1200.0, |s, t| [growing(s, t), vec![process("stuck", 5, 0.1).cpu(100.0).orphan()]].concat());
    assert!(s.actions.is_empty() && s.leaks() >= 1 && s.leftovers() && s.spins() == 1 && s.notices.len() >= 5, "不提供干预时只提醒：{:?}", s.notices);
    // 能够识别而不能暂停：设有等待时间的不结束，因为用户来不及选择
    let mut s = Scene::critical();
    s.watchdog.abilities = ControlAbilities { pause: false, intervene: true, graceful: false };
    s.run(1200.0, growing);
    assert!(s.actions.is_empty(), "不能暂停时，不能先停住再等待的一律不结束");
    s.options.grace_seconds = 0;
    s.run(1200.0, growing);
    assert!(s.count(Stop) == 0 && s.count(End) >= 1 && !s.acted_on("server"), "不等待的照设置结束，服务既不结束也不暂停");
    let mut s = Scene::critical();
    s.run(1200.0, growing);
    assert!(s.count(End) >= 1, "能够做到时照常处理");
}

/// 内存吃紧时，占用会因换出而变小，不能据以判断
#[test]
fn judged_by_committed_memory() {
    let swapped = |name: &str, committed: f64| Usage { memory: GB / 8, ..process(name, 2, committed) };
    let mut s = Scene::critical();
    s.run(400.0, |s, t| s.alive(vec![swapped("tool", 6.0 + t / 60.0)]));
    assert!(s.count(End) == 1 && s.actions[0].memory >= 6 * GB, "占用已换出的，仍按提交量判断");
    let mut s = Scene::tight();
    s.run(900.0, |_, t| vec![Usage { memory: (t * 5e6) as u64, ..process("cache", 2, 3.0) }]);
    assert!(s.leaks() == 0 && s.actions.is_empty(), "只是换入而提交量不变的，不算增长");
}

/// 已由用户要求结束的，不再处理
#[test]
fn ending_processes_are_left_alone() {
    let mut s = Scene::critical();
    s.run(0.0, |_, _| vec![process("tool", 2, 20.0)]);
    s.watchdog.ending(&[key(2)]);
    s.run(120.0, |_, _| vec![process("tool", 2, 20.0)]);
    assert!(s.actions.is_empty());
    s.watchdog.exempt(&[key(2)]);
    s.run(120.0, |_, _| vec![process("tool", 2, 20.0)]);
    assert!(s.actions.is_empty());
}

/// 休眠期间运行时间不前进：唤醒后不会把进程误判为长期闲置，也不会缩短等待
#[test]
fn sleep_does_not_count() {
    let mut s = Scene::tight();
    let idle = |_: &Scene, _: f64| vec![process("tool", 2, 3.0).cpu(0.0).orphan()];
    s.run(500.0, idle);
    // 以墙上时间计已过去八小时，而运行时间没有改变
    s.run(50.0, idle);
    assert!(!s.leftovers() && s.actions.is_empty());
    s.run(100.0, idle);
    assert!(s.leftovers(), "运行时间满十分钟才算");
}

/// 休眠唤醒、长时间没有采样之后，压力须重新持续数秒
#[test]
fn pressure_must_last() {
    let mut s = Scene::new();
    s.run(100.0, |_, _| vec![process("tool", 2, 20.0)]);
    s.load.level = PressureLevel::Critical;
    let outcome = |s: &mut Scene| {
        let watched = Watched { root: ROOT, session: "会话".into(), group: Group { processes: vec![process("tool", 2, 20.0)], ..Group::default() } };
        let outcome = s.watchdog.evaluate(&[watched], &s.load, &s.options, Duration::from_secs_f64(s.now), &s.held);
        s.now += 3.0;
        outcome
    };
    let first = outcome(&mut s);
    assert!(first.urgent && !first.critical && !first.tight && first.actions.is_empty(), "紧急时缩短间隔，但不立即处理");
    assert!(!outcome(&mut s).critical);
    let third = outcome(&mut s);
    assert!(third.critical && third.tight && third.actions.len() == 1);
}

/// 一次之中对不同进程的操作不同
#[test]
fn mixed_operations() {
    let mut s = Scene::critical();
    let list = || vec![process("node", 2, 6.0), process("node", 3, 5.0).listening()];
    (s.options.gpu, s.options.gpu_minutes, s.options.shortage) = (Terminate, 1, Notify);
    s.run(100.0, |s, _| s.alive(list().into_iter().map(|process| Usage { gpu: Some(50.0), ..process }).collect()));
    assert!(s.actions.iter().any(|action| action.operation == End && pids(action) == [2]) && s.actions.iter().any(|action| action.operation == Stop && pids(action) == [3]), "{:?}", s.actions);
}

/// 与原版逐步比较：由 `scripts/compare-watchdog.swift` 以原版的源码写出随机情形及其结果，再以本实现重做一遍。用法见该文件
#[test]
#[ignore = "须先由原版写出"]
fn same_as_the_original() {
    use serde_json::Value;
    use std::io::{BufRead, BufReader};
    let file = std::env::var("WATCHDOG_CASES").expect("WATCHDOG_CASES 为原版写出的文件");
    let (mut steps, mut decisions) = (0, 0);
    for line in BufReader::new(std::fs::File::open(file).unwrap()).lines() {
        let scene: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let options: Watch = serde_json::from_value(scene["options"].clone()).unwrap();
        let world: Arc<Mutex<HashSet<u32>>> = Arc::default();
        let known = world.clone();
        let mut dog = Watchdog::new(move |key| known.lock().unwrap().contains(&key.pid));
        for (index, step) in scene["steps"].as_array().unwrap().iter().enumerate() {
            let list = |value: &Value| value.as_array().unwrap().iter().map(|pid| pid.as_u64().unwrap() as u32).collect::<HashSet<u32>>();
            *world.lock().unwrap() = list(&step["world"]);
            let tell = |dog: &mut Watchdog, name: &str| {
                for item in step[name].as_array().into_iter().flatten() {
                    let keys = [key(item[1].as_u64().unwrap() as u32)];
                    match item[0].as_str().unwrap() {
                        "exempt" => dog.exempt(&keys),
                        "release" => dog.release(&keys),
                        _ => dog.cannot_pause(&keys),
                    }
                }
            };
            tell(&mut dog, "pre");
            let groups: Vec<Watched> = step["groups"].as_array().unwrap().iter().map(|group| {
                let root = group["root"].as_u64().unwrap() as u32;
                let processes = group["processes"].as_array().unwrap().iter().map(|p| Usage {
                    key: key(p[0].as_u64().unwrap() as u32),
                    name: p[1].as_str().unwrap().into(),
                    parent: Some(p[2].as_u64().unwrap() as u32).filter(|parent| *parent > 0),
                    cpu: p[3].as_f64().unwrap(),
                    activity: p[6].as_f64().unwrap(),
                    memory: 1,
                    committed: p[4].as_u64().unwrap(),
                    gpu: Some(p[5].as_f64().unwrap()),
                    is_command: p[7].as_bool().unwrap(),
                    orphaned: p[8].as_bool().unwrap(),
                    listening: p[9].as_bool().unwrap(),
                    paused: p[10].as_bool().unwrap(),
                    wrote: p[11].as_bool().unwrap(),
                });
                Watched { root: if root == 0 { ENDED } else { key(root) }, session: format!("会话{root}"), group: Group { processes: processes.collect(), ..Group::default() } }
            }).collect();
            let free = step["free"].as_u64().unwrap();
            let level = match step["pressure"].as_u64().unwrap() { 1 => PressureLevel::Normal, 2 => PressureLevel::Warning, _ => PressureLevel::Critical };
            let load = Load { memory: 36 << 30, available: (36 << 30) / 100 * free, swap: 1 << 30, percent: 100 - free as u32, level };
            let held = list(&step["held"]).into_iter().map(key).collect();
            let out = dog.evaluate(&groups, &load, &options, Duration::from_secs_f64(step["now"].as_f64().unwrap()), &held);
            tell(&mut dog, "post");

            let mut notices: Vec<String> = out.notices.iter().map(|notice| {
                let time = |span: &Duration| format!("{:.3}", span.as_secs_f64());
                let (kind, detail) = match &notice.finding {
                    Finding::Leak { from, to, span, exhausted_in } => ("leak", format!("{from} {to} {} {}", time(span), exhausted_in.map_or("-".into(), |time| format!("{:.2}", time.as_secs_f64())))),
                    Finding::Leftovers { count, memory } => ("leftovers", format!("{count} {memory}")),
                    Finding::Limit { total, limit } => ("limit", format!("{total} {limit}")),
                    Finding::SessionLimit { memory, limit } => ("sessionLimit", format!("{memory} {limit}")),
                    Finding::Shortage { percent, swap } => ("shortage", format!("{percent} {swap}")),
                    Finding::Spinning { percent, span } => ("spinning", format!("{percent:.4} {}", time(span))),
                    Finding::Gpu { percent, span } => ("gpu", format!("{percent:.4} {}", time(span))),
                    Finding::Elsewhere => ("elsewhere", String::new()),
                };
                let root = notice.root.map_or("-1".into(), |root| root.pid.to_string());
                format!("{kind}|{root}|{}|{}|{detail}", notice.process.as_deref().unwrap_or_default(), notice.session.as_deref().unwrap_or_default())
            }).collect();
            let camel = |value: String| value[..1].to_lowercase() + &value[1..];
            let mut actions: Vec<String> = out.actions.iter().map(|action| {
                let (operation, cause, condition) = (camel(format!("{:?}", action.operation)), camel(format!("{:?}", action.cause)), camel(format!("{:?}", action.condition)));
                format!("{operation}|{cause}|{}|{}|{}|{:?}|{}|{}|{condition}|{}", action.root.pid, action.session, action.process, pids(action), action.memory, action.reason, action.spares_listeners)
            }).collect();
            notices.sort();
            actions.sort();
            let texts = |name: &str| step[name].as_array().unwrap().iter().map(|text| text.as_str().unwrap().to_string()).collect::<Vec<_>>();
            let at = format!("情形 {}，第 {index} 步", scene["seed"]);
            assert_eq!(actions, texts("actions"), "{at}");
            assert_eq!(notices, texts("notices"), "{at}");
            assert_eq!(serde_json::json!([out.tight, out.critical, out.calm, out.urgent]), step["flags"], "{at}");
            (steps, decisions) = (steps + 1, decisions + actions.len());
        }
    }
    println!("共 {steps} 步、{decisions} 次干预，全部相同");
}
