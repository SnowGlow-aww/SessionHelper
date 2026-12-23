//! 由采样至执行的完整过程，以虚构的进程核对。时间由测试推进；真实进程见 `tests/processes.rs`。

use super::*;
use crate::settings::{defaults, usage_defaults, Preset};
use crate::sys::demo::{FakeProcess, Machine};
use crate::sys::{Control, ControlAbilities, Note, Paused, Read};
use crate::watch::pauses::saved;
use std::path::{Path, PathBuf};

const GB: u64 = 1 << 30;

fn key(pid: u32) -> ProcessKey {
    ProcessKey { pid, started: u64::from(pid) }
}

fn session(id: &str, pid: u32) -> Session {
    let mut session = crate::demo::sessions().sessions.remove(0);
    (session.id, session.tool, session.pid, session.process) = (id.into(), Tool::Claude, pid, Some(key(pid)));
    (session.name, session.raw_name) = (format!("会话 {id}"), format!("会话 {id}"));
    session
}

struct Scene {
    machine: Arc<Machine>,
    system: System,
    settings: Arc<Store>,
    folder: PathBuf,
    monitor: Arc<Monitor>,
    sampler: Sampler,
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Scene {
    /// 会话（100）中有一条命令（200），其下为 tool（201）
    fn new() -> Self {
        let machine = Machine::new();
        let system = machine.clone().system();
        let mut app = defaults();
        Preset::Full.apply(&mut app.watch);
        let settings = Arc::new(Store::memory(app, usage_defaults()));
        let folder = std::env::temp_dir().join(format!("sessions-helper-monitor-{}", uuid::Uuid::new_v4()));
        let (monitor, sampler) = Self::open(&system, &settings, &folder);
        let scene = Scene { machine, system, settings, folder, monitor, sampler };
        scene.add(100, None, "claude", 0.5);
        scene.add(200, Some(100), "bash", 0.01);
        scene.add(201, Some(200), "tool", 20.0);
        scene.scan(vec![session("a", 100)], vec![]);
        scene
    }

    fn open(system: &System, settings: &Arc<Store>, folder: &Path) -> (Arc<Monitor>, Sampler) {
        let paths = Paths { data: folder.into(), phone: PathBuf::new(), home: PathBuf::new() };
        let (monitor, _) = Monitor::open(system, settings.clone(), Alerts::start(system, settings.clone()), &paths);
        (monitor, Sampler::new(system))
    }

    /// 应用意外退出后再次启动：不经过正常的退出
    fn restart(&mut self) {
        (self.monitor, self.sampler) = Self::open(&self.system, &self.settings, &self.folder);
        self.scan(vec![session("a", 100)], vec![]);
    }

    fn scan(&self, sessions: Vec<Session>, hidden: Vec<Session>) {
        self.monitor.receive(Arc::new(Snapshot { sessions, hidden }));
    }

    fn add(&self, pid: u32, parent: Option<u32>, name: &str, memory: f64) {
        let mut process = FakeProcess::new(pid, parent, name);
        process.info.group = Some(if name == "bash" { pid } else { parent.unwrap_or(pid) } as i32);
        (process.info.memory, process.info.committed) = ((memory * GB as f64) as u64, (memory * GB as f64) as u64);
        if name == "bash" {
            process.arguments = Read::Value(vec!["bash".into(), "source /home/x/.claude/shell-snapshots/snapshot-bash-1.sh".into()]);
        }
        if name == "claude" {
            process.arguments = Read::Value(vec!["claude".into()]);
        }
        self.machine.processes.lock().unwrap().push(process);
    }

    fn change(&self, pid: u32, change: impl FnOnce(&mut FakeProcess)) {
        change(self.machine.processes.lock().unwrap().iter_mut().find(|process| process.info.key.pid == pid).unwrap());
    }

    fn set(&self, change: impl FnOnce(&mut Watch)) {
        self.settings.update(|app, _| change(&mut app.watch)).unwrap();
    }

    fn press(&self, level: PressureLevel) {
        self.machine.load.lock().unwrap().level = level;
    }

    /// 过 seconds 秒后采样一次，返回下一次的间隔
    fn step(&mut self, seconds: u64) -> Option<Duration> {
        *self.machine.uptime.lock().unwrap() += Duration::from_secs(seconds);
        self.monitor.step(&mut self.sampler)
    }

    fn state(&self) -> Arc<PerformanceState> {
        self.monitor.state.get()
    }

    fn paused(&self, pid: u32) -> bool {
        self.machine.is_paused(key(pid))
    }

    fn alive(&self, pid: u32) -> bool {
        self.machine.exists(key(pid))
    }

    fn notes(&self) -> Vec<Note> {
        std::mem::take(&mut self.machine.notes.lock().unwrap())
    }

    fn history(&self) -> Vec<(InterventionKind, String)> {
        self.state().history.iter().map(|item| (item.kind, item.reason.clone())).collect()
    }

    /// 告急满五秒，看护随即暂停 tool，等待结束
    fn until_paused(&mut self) {
        self.press(PressureLevel::Critical);
        self.step(1);
        self.step(5);
        assert!(self.paused(201) && self.alive(201), "先暂停，而不立即结束");
    }

    fn control(&self, action: ProcessAction, pid: u32) -> Reply<ControlResult> {
        self.monitor.control(action, ProcessTarget::Process { key: key(pid) })
    }

    fn list(&self) -> PathBuf {
        self.folder.join("paused.json")
    }
}

fn code(result: Reply<ControlResult>) -> ErrorCode {
    result.unwrap_err().code
}

use InterventionKind::{Pause, Resume, Terminate};

#[test]
fn paused_first_and_ended_later() {
    let mut s = Scene::new();
    s.until_paused();
    let state = s.state();
    let item = &state.paused[0];
    assert_eq!((state.paused.len(), item.process.as_str(), item.session.as_str(), item.count), (1, "tool", "会话 a", 1));
    assert_eq!(item.reason, "系统内存告急，该进程占用最多；10 秒后结束，可选择继续运行");
    assert!((item.ends_at.unwrap() - now() - 10_000).abs() < 1500);
    assert_eq!(state.history[0].title, "已暂停 tool · 会话 a");
    let notes = s.notes();
    assert!(notes.iter().any(|note| note.title == "已暂停 tool · 会话 a" && note.buttons.len() == 2), "{notes:?}");
    assert_eq!(saved(&std::fs::read(s.list()).unwrap()).0, [key(201)]);
    // 等待期间不重复处理，也不处理其他进程
    s.add(210, Some(200), "other", 9.0);
    let wait = s.step(4).unwrap();
    assert!(wait <= Duration::from_secs(6) && s.alive(201) && !s.paused(210));
    s.step(6);
    assert!(!s.alive(201) && s.alive(210) && s.alive(100) && s.alive(200), "期满仍告急，结束该进程");
    assert_eq!(s.history()[0], (Terminate, "系统内存告急，该进程占用最多".into()));
    assert!(s.state().paused.is_empty() && !s.list().exists());
}

/// 用户选择继续运行：不再干预，重新启动后仍然有效
#[test]
fn resuming_is_respected() {
    let mut s = Scene::new();
    s.until_paused();
    let id = s.state().paused[0].id.clone();
    assert_eq!(code(s.monitor.control(ProcessAction::Pause, ProcessTarget::Paused { id: id.clone() })), ErrorCode::NotFound);
    let result = s.monitor.control(ProcessAction::Resume, ProcessTarget::Paused { id: id.clone() }).unwrap();
    assert_eq!(result, ControlResult { done: 1, total: 1, message: None });
    assert!(!s.paused(201) && s.history()[0] == (Resume, "手动恢复".into()));
    assert_eq!(code(s.monitor.control(ProcessAction::Resume, ProcessTarget::Paused { id })), ErrorCode::NotFound);
    for _ in 0..200 {
        s.step(3);
    }
    assert!(s.alive(201) && !s.paused(201) && s.state().history.len() == 2);
    s.restart();
    for _ in 0..200 {
        s.step(3);
    }
    assert!(s.alive(201) && !s.paused(201), "重新启动后仍不干预");
}

/// 在通知中选择
#[test]
fn chosen_in_a_notification() {
    let mut s = Scene::new();
    s.until_paused();
    s.monitor.act(ProcessAction::Resume, &[key(201)], "会话 a", "tool");
    assert!(!s.paused(201) && s.history()[0] == (Resume, "由通知操作".into()));
    s.step(600);
    s.step(6);
    assert!(s.alive(201) && !s.paused(201));
    // 随后又选择结束
    s.monitor.act(ProcessAction::Terminate, &[key(201)], "会话 a", "tool");
    assert!(!s.alive(201));
    // 进程号已另作他用
    s.monitor.act(ProcessAction::Terminate, &[ProcessKey { pid: 100, started: 1 }], "会话 a", "tool");
    assert!(s.alive(100) && s.state().history.len() == 3);
}

/// 等待期间情况改变的，不结束，保持暂停
#[test]
fn changes_while_waiting() {
    type Change = fn(&mut Scene);
    let changes: [(&str, Change); 6] = [
        ("不再告急", |s| s.press(PressureLevel::Warning)),
        ("改为仅提醒", |s| s.set(|watch| watch.shortage = Response::Notify)),
        ("列入不干预的进程", |s| s.set(|watch| watch.protected_processes = vec!["TOO".into()])),
        ("列入不干预的会话", |s| s.set(|watch| watch.protected_sessions = vec!["会话".into()])),
        ("开始监听端口", |s| s.change(201, |process| process.listening = true)),
        ("无从得知是否监听", |s| *s.machine.knows_listening.lock().unwrap() = false),
    ];
    for (name, change) in changes {
        let mut s = Scene::new();
        s.until_paused();
        s.notes();
        change(&mut s);
        s.step(10);
        assert!(s.alive(201) && s.paused(201), "{name}");
        let notes = s.notes();
        assert!(notes.iter().any(|note| note.body.starts_with("原定的结束已取消。")), "{name}：{notes:?}");
        // 内存恢复正常一分钟后自动继续运行
        s.press(PressureLevel::Normal);
        s.step(1);
        s.step(59);
        assert!(s.paused(201));
        s.step(2);
        assert!(s.alive(201) && !s.paused(201) && s.history()[0] == (Resume, "内存已恢复正常".into()), "{name}");
    }
}

/// 判断之后才开始监听端口的，改为暂停，不预定结束
#[test]
fn listeners_found_at_the_last_moment() {
    let mut s = Scene::new();
    s.press(PressureLevel::Critical);
    s.step(1);
    // 采样沿用五秒内的查询结果
    s.change(201, |process| process.listening = true);
    s.step(5);
    s.step(5);
    assert!(s.paused(201) && s.state().paused[0].ends_at.is_none() && s.alive(201));
    s.step(300);
    assert!(s.alive(201));
}

/// 手动暂停的不由看护处理，重新启动后仍然如此
#[test]
fn manual_pauses_are_held() {
    let mut s = Scene::new();
    s.step(1);
    assert_eq!(s.control(ProcessAction::Pause, 201).unwrap().done, 1);
    assert!(s.paused(201) && s.history()[0] == (Pause, "手动操作".into()) && s.notes().is_empty(), "用户自己的操作不另通知");
    s.press(PressureLevel::Critical);
    for restarted in [false, true] {
        if restarted {
            s.restart();
            assert!(s.notes().iter().any(|note| note.body == "仍处于暂停状态。"));
        }
        for _ in 0..100 {
            s.step(3);
        }
        assert!(s.alive(201) && s.paused(201) && s.state().paused.len() == 1, "重新启动：{restarted}");
    }
}

/// 不干预名单
#[test]
fn protected_ones_only_alert() {
    for names in [(vec!["TOOL".to_string()], vec![]), (vec![], vec!["会话 a".to_string()])] {
        let mut s = Scene::new();
        s.set(|watch| (watch.protected_processes, watch.protected_sessions) = names.clone());
        s.press(PressureLevel::Critical);
        for _ in 0..100 {
            s.step(3);
        }
        assert!(s.alive(201) && !s.paused(201) && s.state().history.is_empty() && !s.notes().is_empty());
    }
}

/// 应用在等待结束时意外退出：再次启动后恢复运行，不结束
#[test]
fn interrupted_countdowns_are_cancelled() {
    let mut s = Scene::new();
    s.until_paused();
    s.press(PressureLevel::Normal);
    s.restart();
    assert!(s.alive(201) && !s.paused(201) && s.state().paused.is_empty() && !s.list().exists());
    assert_eq!(s.history()[0], (Resume, "Sessions Helper 曾经退出，等待已中断".into()));
}

#[test]
fn everything_is_resumed_on_exit() {
    let mut s = Scene::new();
    s.add(202, Some(200), "other", 1.0);
    s.step(1);
    s.control(ProcessAction::Pause, 202).unwrap();
    s.until_paused();
    s.notes();
    s.monitor.shutdown();
    assert!(!s.paused(201) && !s.paused(202) && s.alive(201) && s.alive(202));
    assert!(!s.list().exists() && s.state().paused.is_empty());
    assert!(s.history()[..2].iter().all(|item| *item == (Resume, "Sessions Helper 退出".into())));
    assert_eq!(s.notes().iter().filter(|note| note.title.starts_with("已恢复")).count(), 2);
    // 此后不再干预
    assert_eq!(s.step(100), None);
    assert_eq!(code(s.control(ProcessAction::Pause, 201)), ErrorCode::Disabled);
    s.monitor.act(ProcessAction::Pause, &[key(201)], "会话 a", "tool");
    s.monitor.shutdown();
    assert!(!s.paused(201) && s.notes().is_empty());
    // 由应用恢复的，不视为用户的选择
    s.restart();
    s.until_paused();
}

/// 只接受最近一次采样中属于命令的进程
#[test]
fn only_commands_can_be_controlled() {
    let mut s = Scene::new();
    s.add(300, Some(100), "node", 1.0);
    s.add(400, None, "firefox", 1.0);
    assert_eq!(code(s.control(ProcessAction::Terminate, 201)), ErrorCode::NotFound, "尚未采样");
    s.step(1);
    for pid in [100, 300, 400, 999] {
        assert_eq!(code(s.control(ProcessAction::Terminate, pid)), ErrorCode::NotFound, "{pid}");
    }
    let stale = ProcessTarget::Process { key: ProcessKey { pid: 201, started: 5 } };
    assert_eq!(code(s.monitor.control(ProcessAction::Terminate, stale)), ErrorCode::NotFound);
    assert!([100, 201, 300, 400].iter().all(|pid| s.alive(*pid)));
    // 其间进程已退出
    s.machine.processes.lock().unwrap().retain(|process| process.info.key.pid != 201);
    let result = s.control(ProcessAction::Pause, 201).unwrap();
    assert!((result.done, result.total) == (0, 1) && result.message.is_some() && s.state().history.is_empty() && !s.list().exists());
}

/// Windows 10：只有提醒与手动结束
#[test]
fn without_abilities() {
    let mut s = Scene::new();
    *s.machine.abilities.lock().unwrap() = ControlAbilities::default();
    s.set(|watch| (watch.cpu, watch.grace_seconds) = (Response::Pause, 0));
    s.press(PressureLevel::Critical);
    for _ in 0..100 {
        s.step(3);
    }
    assert!(s.alive(201) && !s.paused(201) && s.state().history.is_empty() && !s.notes().is_empty());
    assert_eq!(code(s.control(ProcessAction::Pause, 201)), ErrorCode::Unsupported);
    assert_eq!(s.control(ProcessAction::Terminate, 201).unwrap().done, 1);
    assert!(!s.alive(201));
}

/// 不响应退出请求的，十五秒后强制结束；其间选择继续运行的除外
#[test]
fn stubborn_processes() {
    for resumed in [false, true] {
        let mut s = Scene::new();
        s.change(201, |process| process.stubborn = true);
        s.step(1);
        assert_eq!(s.control(ProcessAction::Terminate, 201).unwrap().done, 1);
        assert!(s.alive(201));
        assert!(s.step(3).unwrap() <= Duration::from_secs(12));
        if resumed {
            s.monitor.act(ProcessAction::Resume, &[key(201)], "会话 a", "tool");
        }
        s.step(11);
        assert!(s.alive(201));
        s.step(1);
        assert_eq!(s.alive(201), resumed);
    }
}

/// 在操作系统一侧核对次序
struct Observed {
    machine: Arc<Machine>,
    list: PathBuf,
    guarded: bool,
    guards: std::sync::atomic::AtomicUsize,
    calls: Mutex<Vec<String>>,
}

impl Control for Observed {
    fn exists(&self, key: ProcessKey) -> bool {
        Control::exists(&*self.machine, key)
    }
    fn is_paused(&self, key: ProcessKey) -> bool {
        self.machine.is_paused(key)
    }
    fn pause(&self, keys: &[ProcessKey]) -> Paused {
        assert_eq!(saved(&std::fs::read(&self.list).unwrap()).0, keys, "暂停之前已写入清单");
        self.calls.lock().unwrap().push("pause".into());
        let mut paused = self.machine.pause(keys);
        paused.holders = keys.iter().map(|key| (*key, vec![ProcessKey { pid: 200, started: 200 }])).collect();
        self.machine.pause(&[ProcessKey { pid: 200, started: 200 }]);
        paused
    }
    fn resume(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        self.calls.lock().unwrap().push(format!("resume {:?}", keys.iter().map(|key| key.pid).collect::<Vec<_>>()));
        self.machine.resume(keys)
    }
    fn terminate(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        self.calls.lock().unwrap().push("terminate".into());
        self.machine.terminate(keys)
    }
    fn force_quit(&self, keys: &[ProcessKey]) {
        self.machine.force_quit(keys);
    }
    fn guard(&self, list: &Path) -> bool {
        assert_eq!(list, self.list);
        self.guards.fetch_add(1, Ordering::Relaxed);
        self.guarded
    }
    fn abilities(&self) -> ControlAbilities {
        self.machine.abilities()
    }
}

impl Scene {
    fn observed(guarded: bool) -> (Self, Arc<Observed>) {
        let mut s = Scene::new();
        let control = Arc::new(Observed { machine: s.machine.clone(), list: s.list(), guarded, guards: Default::default(), calls: Mutex::default() });
        s.system.control = control.clone();
        s.restart();
        (s, control)
    }
}

/// 一并停下的 shell 在进程恢复或结束之后才恢复
#[test]
fn shells_wait_for_their_processes() {
    let (mut s, control) = Scene::observed(true);
    s.until_paused();
    assert!(s.paused(200) && saved(&std::fs::read(s.list()).unwrap()) == (vec![key(201)], vec![key(200)]));
    s.monitor.shutdown();
    assert!(!s.paused(200) && !s.paused(201));
    assert_eq!(*control.calls.lock().unwrap(), ["pause", "resume [201]", "resume [200]"]);

    let (mut s, control) = Scene::observed(true);
    s.until_paused();
    s.step(10);
    assert!(!s.alive(201) && !s.paused(200));
    assert_eq!(*control.calls.lock().unwrap(), ["pause", "terminate", "resume [200]"]);

    // 暂停的进程自行退出
    let (mut s, control) = Scene::observed(true);
    s.until_paused();
    s.machine.processes.lock().unwrap().retain(|process| process.info.key.pid != 201);
    s.step(3);
    assert!(!s.paused(200) && s.state().paused.is_empty());
    assert_eq!(*control.calls.lock().unwrap(), ["pause", "resume [200]"]);
}

/// 没有守护时不暂停，因而也不结束
#[test]
fn unguarded_processes_are_not_paused() {
    let (mut s, control) = Scene::observed(false);
    s.press(PressureLevel::Critical);
    for _ in 0..1000 {
        s.step(3);
    }
    assert!(s.alive(201) && !s.paused(201) && control.calls.lock().unwrap().is_empty() && s.state().history.is_empty() && !s.list().exists());
    assert_eq!(code(s.control(ProcessAction::Pause, 201)), ErrorCode::Unsupported);
}

/// 刚出现征兆即建立守护，不等到须暂停时；只提醒的不建立
#[test]
fn guards_are_set_up_early() {
    let guards = |control: &Observed| control.guards.load(Ordering::Relaxed);
    let (mut s, control) = Scene::observed(true);
    s.step(1);
    assert_eq!(guards(&control), 0);
    s.press(PressureLevel::Warning);
    s.step(1);
    assert!(guards(&control) > 0 && !s.paused(201));
    let (mut s, control) = Scene::observed(true);
    s.set(|watch| Preset::Notify.apply(watch));
    s.press(PressureLevel::Critical);
    (0..20).for_each(|_| _ = s.step(3));
    assert_eq!(guards(&control), 0);
}

/// 清单写不进去时不暂停：应用意外退出后将无从恢复
#[test]
fn unwritable_lists_prevent_pausing() {
    let mut s = Scene::new();
    s.step(1);
    std::fs::remove_dir_all(&s.folder).ok();
    std::fs::write(&s.folder, "").unwrap();
    s.press(PressureLevel::Critical);
    for _ in 0..20 {
        s.step(3);
    }
    assert!(s.alive(201) && !s.paused(201));
    assert_eq!(s.control(ProcessAction::Pause, 201).unwrap().done, 0);
    std::fs::remove_file(&s.folder).unwrap();
}

/// 暂停对其无效的，不再尝试暂停
#[test]
fn slipping_processes() {
    let mut s = Scene::new();
    s.set(|watch| watch.shortage = Response::Pause);
    s.until_paused();
    s.change(201, |process| process.info.paused = false);
    s.notes();
    s.step(3);
    assert!(s.notes().iter().any(|note| note.title == "未能暂停 tool · 会话 a"));
    for _ in 0..100 {
        s.step(3);
    }
    assert!(!s.paused(201) && s.alive(201) && s.state().history.len() == 1);
}

/// 命令结束后仍占用处理器而没有写入文件的进程；会话正在执行的命令占用再高也不算
#[test]
fn spinning_processes() {
    let mut s = Scene::new();
    s.set(|watch| (watch.cpu, watch.cpu_minutes) = (Response::Pause, 1));
    let work = |s: &mut Scene, orphaned: bool, bytes: u64| {
        for _ in 0..8 {
            s.change(201, |process| {
                process.info.cpu += 10_000_000_000;
                process.info.written = process.info.written.map(|written| written + bytes);
            });
            s.change(200, |process| process.info.orphaned = orphaned);
            s.step(10);
        }
    };
    work(&mut s, false, 0);
    work(&mut s, true, 100);
    assert!(s.notes().iter().all(|note| note.title != "进程疑似空转") && s.history().is_empty());
    work(&mut s, true, 0);
    assert!(s.paused(201) && !s.paused(200) && !s.paused(100));
    assert_eq!(s.history(), [(InterventionKind::Pause, "启动该进程的命令已经结束，进程仍占用处理器而没有写入文件".to_string())]);
    assert!(s.notes().iter().any(|note| note.title == "进程疑似空转"));
}

#[test]
fn what_is_shown() {
    let mut s = Scene::new();
    s.set(|watch| Preset::Notify.apply(watch));
    (0..12).for_each(|pid| s.add(210 + pid, Some(200), "worker", 0.1));
    s.add(500, None, "codex", 1.0);
    s.add(600, None, "claude", 1.0);
    s.add(700, None, "java", 1.0);
    s.change(700, |process| process.environment = Read::Value(HashMap::from([("CLAUDE_CODE_SESSION_ID".to_string(), "gone".to_string())])));
    let codex = |id: &str| Session { tool: Tool::Codex, ..session(id, 500) };
    s.scan(vec![session("a", 100), codex("b"), codex("c")], vec![session("hidden", 600)]);
    assert_eq!(s.step(1), Some(Duration::from_millis(700)), "首次采样之后很快再采一次");
    s.step(1);
    assert!(s.state().rows.is_empty() && !s.state().measured, "性能页不可见时不更新各行");
    let sample = s.monitor.sample.get();
    let names: Vec<(&str, &str)> = sample.rows.iter().map(|row| (row.id.as_str(), row.name.as_str())).collect();
    assert_eq!(names, [("100", "会话 a"), ("500", "Codex（2 个会话）"), ("0", "已关闭的会话")], "隐藏的会话不列出；共用一个进程的合为一行");
    assert!(sample.measured && sample.rows[0].processes.len() == 15 && sample.rows[0].others == 0);

    s.monitor.set_visible(true);
    assert_eq!(s.step(1), Some(Duration::from_secs(1)));
    let state = s.state();
    let row = &state.rows[0];
    assert_eq!((state.rows.len(), row.processes.len(), row.others, row.processes[0].name.as_str()), (3, 8, 7, "tool"));
    assert_eq!(row.other_figures.memory + row.processes.iter().map(|process| process.figures.memory).sum::<u64>(), row.figures.memory);
    assert_eq!((state.measured, state.total.memory, state.pressure.text.as_str()), (true, state.rows.iter().map(|row| row.figures.memory).sum(), "内存压力 38%"));

    // 语言改变后，其中的文字随之改变
    s.control(ProcessAction::Pause, 201).unwrap();
    s.settings.update(|app, _| app.appearance.language = LanguageChoice::English).unwrap();
    s.monitor.publish(&mut s.monitor.live().core(), Part::All);
    let state = s.state();
    assert_eq!((state.rows[2].name.as_str(), state.rows[1].name.as_str(), state.pressure.text.as_str()), ("Closed sessions", "Codex (2 sessions)", "Memory pressure 38%"));
    assert_eq!((state.history[0].title.as_str(), state.paused[0].reason.as_str()), ("Paused tool · 会话 a", "Manual action"));
    s.settings.update(|app, _| app.tools.claude = false).unwrap();
    s.step(1);
    assert_eq!(s.state().rows.len(), 2, "不统计 Claude Code 时，不列出已关闭的会话");
}

#[test]
fn intervals() {
    let mut s = Scene::new();
    s.step(1);
    assert_eq!(s.step(1), Some(Duration::from_secs(10)));
    s.press(PressureLevel::Warning);
    assert_eq!(s.step(1), Some(Duration::from_secs(3)), "情况紧急时至少每 3 秒一次");
    s.press(PressureLevel::Normal);
    s.monitor.watch_remotely();
    assert_eq!(s.step(1), Some(Duration::from_secs(1)), "手机正在查看");
    assert_eq!(s.step(12), Some(Duration::from_secs(10)));
    assert!(s.monitor.step(&mut s.sampler).unwrap() <= CLOSEST, "相隔太近的不另采样");

    // 预警全部关闭、托盘也不显示占用时不采样
    s.set(|watch| (watch.leak, watch.leftover, watch.shortage, watch.cpu, watch.gpu) = (Response::Ignore, Response::Ignore, Response::Ignore, Response::Ignore, Response::Ignore));
    let before = s.monitor.live().core().samples;
    assert_eq!(s.step(1), Some(Duration::from_secs(5)));
    assert_eq!(s.monitor.live().core().samples, before);
    s.settings.update(|app, _| app.menu_bar.items.push(MenuItem::Memory)).unwrap();
    s.step(1);
    assert_eq!(s.monitor.live().core().samples, before + 1);
    s.settings.update(|app, _| app.menu_bar.items.clear()).unwrap();
    s.set(|watch| watch.session_limit_gb = 50);
    s.step(1);
    assert_eq!(s.monitor.live().core().samples, before + 2);
}

/// 会话退出后，其命令归入已关闭的会话，只提醒、不干预
#[test]
fn closed_sessions_are_left_alone() {
    let mut s = Scene::new();
    s.step(1);
    {
        let mut processes = s.machine.processes.lock().unwrap();
        processes.retain(|process| process.info.key.pid != 100);
        processes.iter_mut().filter(|process| process.info.key.pid == 200).for_each(|process| (process.info.parent, process.info.orphaned) = (None, true));
    }
    s.press(PressureLevel::Critical);
    // 会话的记录先是尚未更新，随后消失
    for index in 0..300 {
        if index == 2 {
            s.scan(vec![], vec![]);
        }
        s.step(3);
    }
    assert!(s.alive(201) && !s.paused(201) && s.state().history.is_empty());
    assert!(s.notes().iter().any(|note| note.title == "残留进程占用内存"));
}

/// 单独的线程：得到会话后开始采样，不再使用时结束
#[test]
fn the_thread_samples_by_itself() {
    let s = Scene::new();
    let paths = Paths { data: s.folder.join("thread"), phone: PathBuf::new(), home: PathBuf::new() };
    let monitor = Monitor::start(&s.system, s.settings.clone(), Alerts::start(&s.system, s.settings.clone()), &paths);
    let until = |done: &dyn Fn() -> bool| (0..500).any(|_| done() || { std::thread::sleep(Duration::from_millis(10)); *s.machine.uptime.lock().unwrap() += Duration::from_millis(10); false });
    monitor.receive(Arc::new(Snapshot { sessions: vec![session("a", 100)], hidden: vec![] }));
    assert!(until(&|| monitor.sample.get().measured));
    monitor.set_visible(true);
    assert!(until(&|| monitor.state.get().rows.len() == 1));
    s.settings.update(|app, _| app.appearance.language = LanguageChoice::English).unwrap();
    assert!(until(&|| monitor.state.get().pressure.text == "Memory pressure 38%"));
    monitor.shutdown();
    let weak = Arc::downgrade(&monitor);
    drop(monitor);
    assert!(until(&|| weak.upgrade().is_none()));
}

/// 采样出错一次，此后照常
#[test]
fn a_panic_does_not_end_the_watch() {
    let mut s = Scene::new();
    s.step(1);
    let live = s.monitor.clone();
    let _ = std::thread::spawn(move || {
        let _core = live.live().core();
        std::panic::resume_unwind(Box::new("出错"));
    })
    .join();
    s.until_paused();
    s.monitor.shutdown();
    assert!(!s.paused(201), "锁因出错而失效后，仍能恢复已暂停的进程");
}
