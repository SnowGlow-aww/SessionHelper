//! 以真实进程核对系统层与看护（DESIGN.md 第 5.2 节），只操作测试自己启动的进程：
//!
//! ```sh
//! cargo test --features process-tests --test processes -- --test-threads=1
//! ```
//!
//! 此处为各系统共有的：由系统层取得进程，经归属、判断与执行，直至恢复。对应原版的 `tests/performance.swift` 与 `intervention.swift`。
//! 各系统特有的放在 linux/ 与 windows/ 中，由相应的部分实现。mac/ 只供开发时运行。
//!
//! 测试另行启动的进程都是本测试程序自己（见 [`part`]），以环境变量指定所做的事；所在的文件夹被移除后自行退出，因此测试中断后不会残留。
#![cfg(feature = "process-tests")]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

use sessions_helper::alerts::Alerts;
use sessions_helper::contract::*;
use sessions_helper::files::Paths;
use sessions_helper::settings::{defaults, usage_defaults, Preset, Store};
use sessions_helper::sources::Snapshot;
use sessions_helper::sys::demo::Machine;
use sessions_helper::sys::{Processes, System};
use sessions_helper::watch::attribution::{Group, Root, Sampler, ENDED};
use sessions_helper::watch::Monitor;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const ROLE: &str = "SESSIONS_HELPER_PART";
/// 测试所用的文件夹；不存在时各进程自行退出
const FOLDER: &str = "SESSIONS_HELPER_FOLDER";
const SOON: Duration = Duration::from_secs(8);
const MB: u64 = 1 << 20;

/// 本机真实的系统层
fn system() -> System {
    #[cfg(target_os = "linux")]
    {
        use sessions_helper::sys::linux;
        // 守护由本测试程序充当
        let guard = ["linux::as_guard", "--exact", "--ignored", "--nocapture"].map(std::ffi::OsString::from).to_vec();
        let control = linux::control::Controls::with_guard(Arc::new(linux::processes()), std::env::current_exe().unwrap(), guard);
        System { control: Arc::new(control), ..linux::system(tokio::sync::mpsc::unbounded_channel().0) }
    }
    #[cfg(windows)]
    return sessions_helper::sys::windows::system(tokio::sync::mpsc::unbounded_channel().0);
    #[cfg(target_os = "macos")]
    mac::system()
}

// ───────────── 由测试启动的进程 ─────────────

/// 以本测试程序启动一个进程。marks 为 command 的带有命令的标记与参数；bare 的只有环境变量中的标记；plain 的只有会话标识，如 MCP 服务；
/// stranger 的属于另一个已关闭的会话；inherit 的沿用上级的环境变量
fn command(marks: &str, role: &str) -> Command {
    let program = std::env::current_exe().unwrap();
    let mut command = if marks == "bare" && cfg!(target_os = "linux") {
        // Claude Code 执行的每条命令各有自己的进程会话
        let mut command = Command::new("setsid");
        command.arg(program);
        command
    } else {
        Command::new(program)
    };
    command.args(["part", "--exact", "--ignored", "--nocapture"]).env(ROLE, role).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if marks == "command" {
        // 多出的一项对测试程序没有作用
        command.arg("/home/x/.claude/shell-snapshots/snapshot-bash-1.sh");
    }
    if marks != "inherit" {
        for name in ["CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_PID"] {
            command.env_remove(name);
        }
    }
    match marks {
        "command" | "bare" => drop(command.env("CLAUDE_CODE_SESSION_ID", "s").env("CLAUDE_CODE_CHILD_SESSION", "1").env("CLAUDE_PID", std::process::id().to_string())),
        "plain" => drop(command.env("CLAUDE_CODE_SESSION_ID", "s")),
        "stranger" => drop(command.env("CLAUDE_CODE_SESSION_ID", "closed").env("CLAUDE_CODE_CHILD_SESSION", "1")),
        _ => {}
    }
    command
}

fn folder() -> PathBuf {
    std::env::var_os(FOLDER).unwrap().into()
}

/// 等候至所在的文件夹被移除，至多两分钟
fn stay(mut each: impl FnMut()) {
    let (start, folder) = (Instant::now(), folder());
    while folder.exists() && start.elapsed() < Duration::from_secs(120) {
        each();
        std::thread::sleep(Duration::from_millis(100));
    }
    std::process::exit(0);
}

/// 不是测试：由测试另行启动，做 [`ROLE`] 所指定的事
#[test]
#[ignore = "由其他测试启动"]
fn part() {
    let Ok(role) = std::env::var(ROLE) else { return };
    let (role, rest) = role.split_once(' ').unwrap_or((&role, ""));
    let mut blocks: Vec<Vec<u8>> = vec![];
    let mut fill = |megabytes: usize| {
        // 内容各不相同，否则可能被压缩或合并
        let seed = blocks.len() as u64 + 1;
        let mut value = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        blocks.push((0..megabytes << 20).map(|_| { value ^= value << 13; value ^= value >> 7; value ^= value << 17; value as u8 }).collect());
    };
    match role {
        "wait" => stay(|| ()),
        "spin" => stay(|| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(900) {
                std::hint::black_box(start);
            }
        }),
        "fill" => {
            fill(rest.parse().unwrap());
            stay(|| ());
        }
        // 每秒约 40 MB，至 1 GB 为止
        "leak" => {
            let mut count = 0;
            stay(|| {
                if count < 256 {
                    fill(4);
                    count += 1;
                }
            });
        }
        "listen" => {
            let _listener = TcpListener::bind("127.0.0.1:0").unwrap();
            stay(|| ());
        }
        // 启动另一个后等候，或随即退出
        "hold" => {
            let mut child = command("inherit", rest).spawn().unwrap();
            stay(|| _ = child.try_wait());
        }
        "launch" => {
            command("inherit", rest).spawn().unwrap();
            std::thread::sleep(Duration::from_millis(700));
            std::process::exit(0);
        }
        // 充当会话：按标准输入的要求启动进程，给出其进程号
        "session" => {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                let (marks, role) = line.split_once(' ').unwrap();
                let mut child = command(marks, role).spawn().unwrap();
                println!("\npid {}", child.id());
                std::io::stdout().flush().unwrap();
                // 退出的须随即回收，否则仍占着进程号
                std::thread::spawn(move || child.wait());
            }
            std::process::exit(0);
        }
        // 充当应用：暂停一个进程后等候，直至被强制结束或要求退出
        "application" => {
            let pids: Vec<u32> = rest.split(' ').map(|pid| pid.parse().unwrap()).collect();
            let system = system();
            let (session, target) = (find(&*system.processes, pids[0]), find(&*system.processes, pids[1]));
            let monitor = watch(&system, &folder(), session, |_| ());
            assert!(within(SOON, || pause(&monitor, target)));
            println!("\npaused");
            std::io::stdout().flush().unwrap();
            let _ = std::io::stdin().read_line(&mut String::new());
            monitor.shutdown();
            std::process::exit(0);
        }
        other => panic!("{other}"),
    }
}

// ───────────── 测试所用 ─────────────

fn within(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done() {
            return true;
        }
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn find(processes: &dyn Processes, pid: u32) -> ProcessKey {
    let mut found = None;
    assert!(within(SOON, || { found = processes.list().into_iter().find(|info| info.key.pid == pid); found.is_some() }), "没有找到进程 {pid}");
    found.unwrap().key
}

/// 一个充当会话的进程，与其启动的各进程
struct Stage {
    system: System,
    folder: PathBuf,
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    session: ProcessKey,
    started: Vec<ProcessKey>,
}

impl Stage {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("sessions-helper-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // 本测试程序自己不在进程的列表之中，因此另以一个进程充当会话；其余各进程沿用此处给出的文件夹
        let mut child = command("none", "session").env(FOLDER, &folder).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (input, output) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let system = system();
        let session = find(&*system.processes, child.id());
        Stage { system, folder, child, input, output, session, started: vec![] }
    }

    fn start(&mut self, marks: &str, role: &str) -> ProcessKey {
        writeln!(self.input, "{marks} {role}").unwrap();
        let mut line = String::new();
        while !line.starts_with("pid ") {
            line.clear();
            assert!(self.output.read_line(&mut line).unwrap() > 0, "会话已退出");
        }
        let key = find(&*self.system.processes, line.trim()[4..].parse().unwrap());
        self.started.push(key);
        key
    }

    /// 某进程启动的一个
    fn below(&mut self, parent: ProcessKey) -> ProcessKey {
        let mut found = None;
        assert!(within(SOON, || { found = self.system.processes.list().into_iter().find(|info| info.parent == Some(parent.pid)); found.is_some() }), "没有下级");
        self.started.push(found.as_ref().unwrap().key);
        found.unwrap().key
    }

    fn root(&self) -> Root {
        Root { key: self.session, session: "s".into(), has_commands: true }
    }

    fn exists(&self, key: ProcessKey) -> bool {
        self.system.control.exists(key)
    }

    fn is_paused(&self, key: ProcessKey) -> bool {
        self.system.control.is_paused(key)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
        self.system.control.resume(&self.started);
        self.system.control.terminate(&self.started);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 其中的进程及是否为命令
fn members(groups: &HashMap<ProcessKey, Group>, root: ProcessKey) -> HashMap<ProcessKey, bool> {
    groups.get(&root).map(|group| group.processes.iter().map(|process| (process.key, process.is_command)).collect()).unwrap_or_default()
}

/// 建立看护并告知其会话。change 更改设置
fn watch(system: &System, folder: &Path, session: ProcessKey, change: impl FnOnce(&mut Watch)) -> Arc<Monitor> {
    let mut app = defaults();
    Preset::Full.apply(&mut app.watch);
    change(&mut app.watch);
    let settings = Arc::new(Store::memory(app, usage_defaults()));
    let paths = Paths { data: folder.join("data"), phone: PathBuf::new(), home: PathBuf::new() };
    let monitor = Monitor::start(system, settings.clone(), Alerts::start(system, settings), &paths);
    let mut one = sessions_helper::demo::sessions().sessions.remove(0);
    (one.id, one.tool, one.pid, one.process, one.name, one.raw_name) = ("s".into(), Tool::Claude, session.pid, Some(session), "会话".into(), "会话".into());
    monitor.receive(Arc::new(Snapshot { sessions: vec![one], hidden: vec![] }));
    monitor.set_visible(true);
    monitor
}

fn pause(monitor: &Monitor, target: ProcessKey) -> bool {
    monitor.control(ProcessAction::Pause, ProcessTarget::Process { key: target }).is_ok_and(|result| result.done == 1)
}

// ───────────── 归属与占用 ─────────────

#[test]
fn processes_belong_to_their_session() {
    let mut s = Stage::new("belong");
    let (shell, server) = (s.start("command", "hold wait"), s.start("plain", "hold wait"));
    let (inner, helper) = (s.below(shell), s.below(server));
    // 脱离命令的后台任务：上级随即退出
    let launcher = s.start("command", "launch wait");
    let detached = s.below(launcher);
    let foreign = { let launcher = s.start("stranger", "launch wait"); s.below(launcher) };
    let bare = s.start("bare", "wait");

    let mut sampler = Sampler::new(&s.system);
    let found = members(&sampler.sample(&[s.root()]), s.session);
    assert_eq!((found[&s.session], found[&shell], found[&inner], found[&server], found[&helper]), (false, true, true, false, false), "命令及其下级，与 MCP 服务及其下级");
    assert!(within(SOON, || !s.exists(launcher)));
    let groups = sampler.sample(&[s.root()]);
    let orphan = groups[&s.session].processes.iter().find(|process| process.key == detached).expect("脱离命令的后台任务仍属于会话");
    assert!(orphan.orphaned && orphan.is_command);

    // 首次采样时已经脱离的，凭环境变量；只有标记的须已运行片刻
    std::thread::sleep(Duration::from_secs(4));
    let groups = Sampler::new(&s.system).sample(&[s.root()]);
    let found = members(&groups, s.session);
    assert!(found[&detached] && !found.contains_key(&foreign));
    // macOS 上没有 setsid 命令，因此不核对
    assert!(cfg!(target_os = "macos") || found[&bare], "以 exec 换成其他程序的命令");
    assert_eq!(members(&groups, ENDED).get(&foreign), Some(&true), "已关闭的会话所遗留的另归一组");

    // 命令中又启动了一个会话
    let nested = Root { key: inner, session: "inner".into(), has_commands: true };
    let groups = sampler.sample(&[s.root(), nested]);
    assert!(members(&groups, s.session)[&shell] && members(&groups, inner) == HashMap::from([(inner, false)]));
}

#[test]
fn usage_is_measured() {
    let mut s = Stage::new("usage");
    let (busy, large, server) = (s.start("command", "spin"), s.start("command", "fill 200"), s.start("command", "listen"));
    let mut sampler = Sampler::new(&s.system);
    assert!(within(SOON, || s.system.processes.list().iter().any(|info| info.key == large && info.committed.min(info.memory) > 190 * MB)));
    let first = &sampler.sample(&[s.root()])[&s.session];
    assert!(first.cpu == 0.0 && first.memory > 190 * MB, "首次采样只有内存");
    // 演示的 host 不走时，因此只在真实的系统上核对 CPU
    if cfg!(not(target_os = "macos")) {
        std::thread::sleep(Duration::from_secs(2));
        let second = &sampler.sample(&[s.root()])[&s.session];
        let spin = second.processes.iter().find(|process| process.key == busy).unwrap();
        // 机器繁忙时分不到一整个核心，因此只要求量级正确
        assert!(spin.cpu > 15.0 && spin.cpu < 130.0 && second.cpu >= spin.cpu, "{}", spin.cpu);
    }
    let listening = |sampler: &mut Sampler| sampler.sample(&[s.root()])[&s.session].processes.iter().filter(|process| process.listening).map(|process| process.key).collect::<Vec<_>>();
    assert!(within(SOON, || listening(&mut Sampler::new(&s.system)) == [server]), "识别正在监听端口的进程");
}

// ───────────── 完整的过程 ─────────────

/// 以真实进程走完整条路径：增长、提醒、暂停、恢复、告急、结束。系统内存状况由测试给出，时间按 20 倍推进
#[test]
fn leaks_are_stopped() {
    let mut s = Stage::new("leak");
    let machine = Machine::new();
    let system = System { host: machine.clone(), notifications: machine.clone(), tray: machine.clone(), ..s.system.clone() };
    let clock = machine.clone();
    let ticking = Arc::new(());
    let alive = Arc::downgrade(&ticking);
    std::thread::spawn(move || while alive.upgrade().is_some() {
        std::thread::sleep(Duration::from_millis(20));
        *clock.uptime.lock().unwrap() += Duration::from_millis(400);
    });
    // 占用更多而没有命令标记的，始终不受影响
    let (tool, server) = (s.start("command", "leak"), s.start("plain", "fill 700"));
    let monitor = watch(&system, &s.folder, s.session, |watch| {
        (watch.leak_minutes, watch.leak_growth_mb, watch.leak_growth_percent, watch.critical_minimum_mb) = (1, 100, 10, 128);
    });
    let state = || monitor.state().borrow().clone();
    let memory = |key: ProcessKey| s.system.processes.list().iter().find(|info| info.key == key).map_or(0, |info| info.committed);
    let noted = |title: &str| machine.notes.lock().unwrap().iter().any(|note| note.title.starts_with(title));

    assert!(within(Duration::from_secs(40), || noted("疑似内存泄漏")), "真实的泄漏进程：先提醒");
    assert!(!s.is_paused(tool) && state().history.is_empty(), "内存充足时不干预");
    machine.load.lock().unwrap().level = PressureLevel::Warning;
    assert!(within(Duration::from_secs(20), || s.is_paused(tool)), "内存吃紧时暂停");
    assert!(within(SOON, || state().paused.len() == 1 && noted("已暂停")));
    std::thread::sleep(Duration::from_millis(200));
    let before = memory(tool);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(memory(tool), before, "暂停后内存不再增长");

    let id = state().paused[0].id.clone();
    assert_eq!(monitor.control(ProcessAction::Resume, ProcessTarget::Paused { id }).unwrap().done, 1);
    assert!(within(SOON, || !s.is_paused(tool)), "恢复后继续运行");
    machine.load.lock().unwrap().level = PressureLevel::Critical;
    std::thread::sleep(Duration::from_secs(5));
    assert!(s.exists(tool) && !s.is_paused(tool), "用户选择继续运行的，告急时也不处理");

    writeln!(s.input, "command fill 400").unwrap();
    assert!(within(Duration::from_secs(20), || state().history.iter().any(|item| item.kind == InterventionKind::Terminate)), "告急时结束占用最多的：{:?}", state().history);
    let state = state();
    let kinds: Vec<InterventionKind> = state.history.iter().map(|item| item.kind).collect();
    assert_eq!(kinds, [InterventionKind::Terminate, InterventionKind::Pause, InterventionKind::Resume, InterventionKind::Pause], "先暂停，等待之后再结束");
    // 只看由本测试启动的：机器上另有占用较多的程序
    let large = || s.system.processes.list().into_iter().filter(|info| info.parent == Some(s.session.pid) && info.committed > 350 * MB && ![tool, server].contains(&info.key)).collect::<Vec<_>>();
    assert!(within(SOON, || large().is_empty()), "该进程已退出：{:?}", large());
    assert!(s.exists(tool) && s.exists(server) && s.exists(s.session) && !s.is_paused(server));
    monitor.shutdown();
}

#[test]
fn everything_resumes_on_exit() {
    let mut s = Stage::new("exit");
    let (one, two, server) = (s.start("command", "hold wait"), s.start("command", "wait"), s.start("plain", "wait"));
    let inner = s.below(one);
    let monitor = watch(&s.system, &s.folder, s.session, |_| ());
    assert!(within(SOON, || pause(&monitor, inner)) && pause(&monitor, two));
    assert!(within(SOON, || s.is_paused(inner) && s.is_paused(two)) && s.folder.join("data/paused.json").exists());
    // 不是命令的不可操作；启动时间不符的同样
    assert!(!pause(&monitor, server) && !pause(&monitor, s.session) && !pause(&monitor, ProcessKey { started: one.started + 1, ..one }));
    assert!(s.system.control.terminate(&[ProcessKey { started: two.started + 1, ..two }]).is_empty() && s.exists(two));
    monitor.shutdown();
    assert!(within(SOON, || !s.is_paused(inner) && !s.is_paused(two)) && !s.folder.join("data/paused.json").exists());
    assert!([one, two, inner, server, s.session].iter().all(|key| s.exists(*key) && !s.is_paused(*key)));
}

/// 应用被强制结束后，已暂停的进程随即恢复；再次启动时没有遗留
#[test]
#[cfg_attr(target_os = "macos", ignore = "开发所用的系统层没有守护")]
fn everything_resumes_after_a_crash() {
    let mut s = Stage::new("crash");
    let target = s.start("command", "wait");
    let mut application = command("none", &format!("application {} {}", s.session.pid, target.pid)).env(FOLDER, &s.folder).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(application.stdout.take().unwrap()).lines().map_while(Result::ok);
    assert!(lines.any(|line| line == "paused"), "应用没有暂停进程");
    assert!(s.is_paused(target));
    application.kill().unwrap();
    application.wait().unwrap();
    assert!(within(SOON, || !s.is_paused(target)) && s.exists(target), "应用意外退出后没有恢复");
    let monitor = watch(&s.system, &s.folder, s.session, |_| ());
    assert!(within(SOON, || monitor.sample().borrow().measured));
    assert!(monitor.state().borrow().paused.is_empty() && !s.is_paused(target) && !s.folder.join("data/paused.json").exists());
    monitor.shutdown();
}
