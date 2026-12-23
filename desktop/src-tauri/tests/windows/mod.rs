//! Windows 特有的各项：以真实进程核对 `sys/windows/`。
//!
//! 测试另行启动的进程就是本测试程序自己（见 [`helper`]），由环境变量指定所做的事；标准输入断开时即退出，因此测试中断后不会残留。

use sessions_helper::contract::{Permission, PressureLevel, ProcessKey};
use sessions_helper::sys::windows::{self, holders};
use sessions_helper::sys::{Firewall, Note, ProcessInfo, Read, System};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read as _, Write};
use std::net::TcpListener;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use ::windows::Win32::Foundation::{FILETIME, HANDLE};
use ::windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use ::windows::Win32::System::Threading::{GetCurrentProcess, GetPriorityClass, GetProcessTimes, BELOW_NORMAL_PRIORITY_CLASS, IDLE_PRIORITY_CLASS};

const ROLE: &str = "SESSIONS_HELPER_ROLE";
const SECOND: Duration = Duration::from_secs(1);

/// 由测试另行启动，不是测试
#[test]
#[ignore = "由其他测试启动"]
fn helper() {
    let Ok(role) = std::env::var(ROLE) else { return };
    let (role, argument) = role.split_once(' ').unwrap_or((&role, ""));
    let say = |text: &str| {
        println!("\nready {text}");
        std::io::stdout().flush().unwrap();
    };
    // 各项须保持到退出为止
    let (_listener, _file, _system);
    match role {
        "wait" => say(""),
        // 不等待标准输入：正在进行同步读写的线程要到读写结束才会停住，影响核对
        "spin" => {
            say("");
            let (from, mut value) = (Instant::now(), 0u64);
            while from.elapsed() < 90 * SECOND {
                value = std::hint::black_box(value.wrapping_add(1));
            }
        }
        "linger" => {
            say("");
            std::thread::sleep(30 * SECOND);
        }
        "listen" => {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            say(&listener.local_addr().unwrap().port().to_string());
            _listener = listener;
        }
        // 可见的窗口，或只供终端内部使用的一种
        "window" => {
            use ::windows::core::w;
            use ::windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, SetWindowPos, SWP_NOACTIVATE, SWP_SHOWWINDOW, WINDOW_EX_STYLE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW};
            // SAFETY: STATIC 为系统自带的窗口类，文字为静态的；窗口随本进程退出而关闭
            unsafe {
                let style = if argument == "tool" { WS_EX_TOOLWINDOW } else { WINDOW_EX_STYLE(0) };
                let window = CreateWindowExW(style, w!("STATIC"), w!("Sessions Helper"), WS_OVERLAPPEDWINDOW, 0, 0, 200, 120, None, None, None, None).unwrap();
                SetWindowPos(window, None, 0, 0, 200, 120, SWP_NOACTIVATE | SWP_SHOWWINDOW).unwrap();
            }
            say("");
        }
        "hold" => {
            _file = std::fs::File::open(argument).unwrap();
            say("");
        }
        // 建立一个下级后自己退出
        "leave" => {
            let child = start("linger", |_| {});
            say(&child.process.id().to_string());
            std::mem::forget(child);
            std::process::exit(0);
        }
        // 暂停指定的进程，随后等待被强制结束
        "pause" => {
            let (pid, started) = argument.split_once(' ').unwrap();
            let system = system();
            let key = ProcessKey { pid: pid.parse().unwrap(), started: started.parse().unwrap() };
            say(&system.control.pause(&[key]).keys.len().to_string());
            _system = system;
        }
        _ => panic!("{role}"),
    }
    let _ = std::io::stdin().read_to_end(&mut vec![]);
}

fn system() -> System {
    windows::system(tokio::sync::mpsc::unbounded_channel().0)
}

struct Fake {
    process: Child,
    /// 就绪时所说的话
    said: String,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn start(role: &str, edit: impl FnOnce(&mut Command)) -> Fake {
    start_from(&std::env::current_exe().unwrap(), role, edit)
}

fn start_from(program: &Path, role: &str, edit: impl FnOnce(&mut Command)) -> Fake {
    let mut command = Command::new(program);
    command.args(["windows::helper", "--exact", "--ignored", "--nocapture"]).env(ROLE, role).stdin(Stdio::piped()).stdout(Stdio::piped());
    edit(&mut command);
    let mut process = command.spawn().unwrap();
    let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
    let said = lines.find_map(|line| Some(line.unwrap().strip_prefix("ready ")?.to_string())).expect("没有就绪");
    Fake { process, said }
}

fn number(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

fn find(system: &System, pid: u32) -> Option<ProcessInfo> {
    system.processes.list().into_iter().find(|info| info.key.pid == pid)
}

fn info(system: &System, fake: &Fake) -> ProcessInfo {
    find(system, fake.process.id()).expect("没有列出")
}

fn eventually(what: &str, mut test: impl FnMut() -> bool) {
    let from = Instant::now();
    while !test() {
        assert!(from.elapsed() < 10 * SECOND, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 一段时间内所用的 CPU（毫秒）
fn work(system: &System, pid: u32, span: Duration) -> u64 {
    let from = find(system, pid).unwrap().cpu;
    std::thread::sleep(span);
    (find(system, pid).unwrap().cpu - from) / 1_000_000
}

/// 暂停不会打断线程已在进行的系统调用，因此稍候再看
fn is_still(system: &System, pid: u32) -> bool {
    std::thread::sleep(SECOND / 5);
    work(system, pid, SECOND) == 0
}

#[test]
fn listed_figures_match_the_public_interfaces() {
    let (system, fake) = (system(), start("spin", |_| {}));
    std::thread::sleep(SECOND);
    let shown = info(&system, &fake);
    let handle = HANDLE(fake.process.as_raw_handle());
    let (mut created, mut ended, mut kernel, mut user) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    // SAFETY: 句柄由 Child 持有；各结构都可写，大小如实给出
    unsafe {
        GetProcessTimes(handle, &mut created, &mut ended, &mut kernel, &mut user).unwrap();
        GetProcessMemoryInfo(handle, (&raw mut memory).cast(), size_of_val(&memory) as u32).unwrap();
    }
    assert_eq!(shown.key.started, number(created));
    let cpu = (number(kernel) + number(user)) * 100;
    assert!(shown.cpu > 200_000_000 && cpu.abs_diff(shown.cpu) < 1_000_000_000, "{} {cpu}", shown.cpu);
    assert_eq!(shown.cpu, shown.cpu_total);
    assert!(shown.committed.abs_diff(memory.PrivateUsage as u64) < 8 << 20, "{} {}", shown.committed, memory.PrivateUsage);
    assert!(shown.memory > 100 << 10 && shown.memory <= memory.WorkingSetSize as u64 + (4 << 20), "{} {}", shown.memory, memory.WorkingSetSize);
    let now = chrono::Utc::now().timestamp_millis();
    assert!((0..60_000).contains(&(now - shown.started_at)), "{} {now}", shown.started_at);
    assert_eq!(shown.name, std::env::current_exe().unwrap().file_stem().unwrap().to_string_lossy());
    // 下级沿用本进程的优先级，而工作流的机器原本就以较低的优先级运行测试
    // SAFETY: 本进程的伪句柄总是有效
    let lowered = [BELOW_NORMAL_PRIORITY_CLASS.0, IDLE_PRIORITY_CLASS.0].contains(&unsafe { GetPriorityClass(GetCurrentProcess()) });
    assert_eq!((shown.parent, shown.orphaned, shown.paused, shown.lowered, shown.group), (Some(std::process::id()), false, false, lowered, None));
    assert!(find(&system, std::process::id()).is_none(), "不列出自己");
}

#[test]
fn listing_is_quick_and_only_mine() {
    let system = system();
    let first = system.processes.list();
    let from = Instant::now();
    for _ in 0..10 {
        system.processes.list();
    }
    let each = from.elapsed() / 10;
    println!("{} 个进程，每次 {each:?}", first.len());
    assert!(each < Duration::from_millis(100), "{each:?}");
    // 系统的进程不属于本用户
    for name in ["System", "Registry", "csrss", "smss", "wininit", "services", "lsass"] {
        assert!(!first.iter().any(|info| info.name.eq_ignore_ascii_case(name)), "{name}");
    }
}

#[test]
fn details_of_a_process() {
    let (system, folder) = (system(), Temporary::new());
    let extra = ["a b", "引号\"内", r"C:\目录\", "", r#"\\"x"#];
    let fake = start("wait", |command| {
        command.args(extra).current_dir(&folder.0).env("CLAUDE_CODE_SESSION_ID", "会话-1").env("CLAUDE_CODE_CHILD_SESSION", "1").env("ANTHROPIC_API_KEY", "secret");
    });
    let (key, processes) = (info(&system, &fake).key, &system.processes);
    let Read::Value(arguments) = processes.arguments(key) else { panic!() };
    assert_eq!(arguments[1..5], ["windows::helper", "--exact", "--ignored", "--nocapture"]);
    assert_eq!(arguments[5..], extra);
    let names = ["CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_CHILD_SESSION", "CODEX_HOME"];
    let expected = HashMap::from([("CLAUDE_CODE_SESSION_ID".to_string(), "会话-1".to_string()), ("CLAUDE_CODE_CHILD_SESSION".to_string(), "1".to_string())]);
    assert_eq!(processes.environment(key, &names), Read::Value(expected), "只给出列明的");
    let Read::Value(found) = processes.folder(key) else { panic!() };
    assert_eq!(found.canonicalize().unwrap(), folder.0.canonicalize().unwrap());
    let Read::Value(found) = processes.executable(key) else { panic!() };
    assert_eq!(found.canonicalize().unwrap(), std::env::current_exe().unwrap().canonicalize().unwrap());
    assert_eq!((processes.application(key), processes.writable(key)), (Read::Missing, Read::Missing));
}

#[test]
fn folders_follow_the_process() {
    let (system, root) = (system(), std::env::var("SystemRoot").unwrap());
    // 后者为 32 位的程序，位置另在一处
    for program in [r"System32\cmd.exe", r"SysWOW64\cmd.exe"] {
        let program = Path::new(&root).join(program);
        if !program.exists() {
            continue;
        }
        let mut process = Command::new(&program).args(["/d", "/k", "echo ready"]).env("CODEX_THREAD_ID", "t-1").current_dir(std::env::temp_dir()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut input = process.stdin.take().unwrap();
        writeln!(input, "cd /d {root}\\System32").unwrap();
        let fake = Fake { process, said: String::new() };
        let key = info(&system, &fake).key;
        eventually("当前文件夹没有更新", || matches!(system.processes.folder(key), Read::Value(folder) if folder.to_string_lossy().eq_ignore_ascii_case(&format!(r"{root}\System32"))));
        assert_eq!(system.processes.environment(key, &["CODEX_THREAD_ID"]), Read::Value(HashMap::from([("CODEX_THREAD_ID".into(), "t-1".into())])), "{program:?}");
        drop(input);
    }
}

/// 进程号重用时启动时间不同：什么都读不到，也不操作
#[test]
fn another_process_with_the_same_number_is_left_alone() {
    let (system, mut fake) = (system(), start("wait", |_| {}));
    let ProcessInfo { key, lowered, .. } = info(&system, &fake);
    let other = ProcessKey { started: key.started + 1, ..key };
    assert_eq!((system.processes.arguments(other), system.processes.folder(other), system.processes.executable(other)), (Read::Missing, Read::Missing, Read::Missing));
    let control = &system.control;
    assert!(control.exists(key) && !control.exists(other) && !control.is_paused(other));
    assert!(control.pause(&[other]).keys.is_empty() && control.terminate(&[other]).is_empty() && control.lower_priority(&[other]).is_empty() && control.resume(&[other]).is_empty());
    assert!(fake.process.try_wait().unwrap().is_none() && info(&system, &fake).lowered == lowered);
    // 自己不可操作
    let (mut created, mut ended, mut kernel, mut user) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
    // SAFETY: 本进程的伪句柄总是有效；四个指针都指向可写的局部变量
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut ended, &mut kernel, &mut user) }.unwrap();
    let own = ProcessKey { pid: std::process::id(), started: number(created) };
    assert!(control.exists(own));
    assert!(control.pause(&[own]).keys.is_empty() && control.terminate(&[own]).is_empty());
}

#[test]
fn orphans_have_no_parent() {
    let (system, fake) = (system(), start("leave", |_| {}));
    let pid: u32 = fake.said.parse().unwrap();
    // fake 仍持有上级的句柄，因此它还在系统的列表中，只是已没有线程
    eventually("没有脱离", || find(&system, pid).expect("应当仍在运行").orphaned);
    let left = find(&system, pid).unwrap();
    assert!(left.parent.is_none() && find(&system, fake.process.id()).is_none(), "已退出的不列出");
    system.control.terminate(&[left.key]);
}

#[test]
fn exited_processes_are_gone() {
    let (system, mut fake) = (system(), start("wait", |_| {}));
    let key = info(&system, &fake).key;
    fake.process.kill().unwrap();
    fake.process.wait().unwrap();
    // 句柄没有关闭，因此仍能打开
    assert!(!system.control.exists(key) && find(&system, key.pid).is_none());
    assert_eq!(system.processes.executable(key), Read::Missing);
}

#[test]
fn listening_ports() {
    let (system, fake, idle) = (system(), start("listen", |_| {}), start("wait", |_| {}));
    assert!(fake.said.parse::<u16>().unwrap() > 0);
    let found = system.processes.listening().unwrap();
    assert!(found.contains(&fake.process.id()) && !found.contains(&idle.process.id()));
}

#[test]
fn visible_windows() {
    let (system, fake, tool, idle) = (system(), start("window", |_| {}), start("window tool", |_| {}), start("wait", |_| {}));
    let from = Instant::now();
    let found = system.processes.windowed().unwrap();
    println!("{} 个有窗口的进程，{:?}", found.len(), from.elapsed());
    assert!(found.contains(&fake.process.id()) && !found.contains(&tool.process.id()) && !found.contains(&idle.process.id()));
}

#[test]
fn holders_of_a_file() {
    let (system, folder) = (system(), Temporary::new());
    let (held, free, absent) = (folder.0.join("甲.lock"), folder.0.join("b.lock"), folder.0.join("c.lock"));
    std::fs::write(&held, "").unwrap();
    std::fs::write(&free, "").unwrap();
    let fake = start(&format!("hold {}", held.display()), |_| {});
    let expected = HashMap::from([(held.clone(), vec![info(&system, &fake).key])]);
    let files: Vec<PathBuf> = vec![free, held.clone(), absent];
    assert_eq!(system.processes.holders(&files), expected);
    // 分别核对两种途径
    println!("直接查询：{:?}", holders::users(&held));
    let from = Instant::now();
    assert_eq!(holders::managed(&files[..2]), expected);
    println!("Restart Manager：{:?}", from.elapsed());
    // 不妨碍对方删除
    drop(fake);
    std::fs::remove_file(&held).unwrap();
}

#[test]
fn paused_until_resumed() {
    let (system, fake) = (system(), start("spin", |_| {}));
    let (key, control) = (info(&system, &fake).key, &system.control);
    if !control.guard(Path::new("")) {
        // Windows 10：不提供暂停
        assert!(!control.abilities().pause && !control.abilities().intervene && control.pause(&[key]).keys.is_empty());
        return;
    }
    assert!(control.abilities().pause && !control.abilities().graceful);
    assert!(work(&system, key.pid, SECOND) > 100);
    assert_eq!(control.pause(&[key]).keys, [key]);
    assert!(control.is_paused(key) && info(&system, &fake).paused && is_still(&system, key.pid));
    assert_eq!(control.pause(&[key]).keys, [key], "再次暂停不另加一层");
    assert_eq!(control.resume(&[key]), [key]);
    assert!(!control.is_paused(key) && !info(&system, &fake).paused && work(&system, key.pid, SECOND) > 100);
    assert_eq!(control.resume(&[key]), [key], "本就在运行");
    // 暂停中的也可结束
    control.pause(&[key]);
    assert_eq!(control.terminate(&[key]), [key]);
    eventually("没有结束", || !control.exists(key));
    assert!(!control.is_paused(key) && control.resume(&[key]).is_empty());
}

/// 本应用被强制结束后，由系统恢复它所暂停的进程
#[test]
fn paused_processes_go_on_after_a_crash() {
    let (system, fake) = (system(), start("spin", |_| {}));
    if !system.control.guard(Path::new("")) {
        return;
    }
    let key = info(&system, &fake).key;
    let mut application = start(&format!("pause {} {}", key.pid, key.started), |_| {});
    assert_eq!(application.said, "1");
    assert!(is_still(&system, key.pid));
    println!("由另一进程暂停的，看得出：{}", system.control.is_paused(key));
    system.control.resume(&[key]);
    assert!(is_still(&system, key.pid), "不触动他人暂停的");
    application.process.kill().unwrap();
    application.process.wait().unwrap();
    eventually("没有恢复", || work(&system, key.pid, SECOND / 5) > 20);
    assert!(!system.control.is_paused(key));
}

#[test]
fn ended_and_lowered() {
    let (system, mut fake) = (system(), start("wait", |_| {}));
    let key = info(&system, &fake).key;
    assert_eq!(system.control.lower_priority(&[key]), [key]);
    // SAFETY: 句柄由 Child 持有
    assert_eq!(unsafe { GetPriorityClass(HANDLE(fake.process.as_raw_handle())) }, BELOW_NORMAL_PRIORITY_CLASS.0);
    assert!(info(&system, &fake).lowered);
    assert_eq!(system.control.lower_priority(&[key]), [key]);
    assert_eq!(system.control.terminate(&[key]), [key]);
    assert_eq!(fake.process.wait().unwrap().code(), Some(1));
    assert!(system.control.terminate(&[key]).is_empty());
}

/// 更新后的版本没有起来时，结束以原处的程序运行的，才能换回；在别处的同名程序不触动
#[test]
fn programs_are_ended_by_their_place() {
    let folders = [Temporary::new(), Temporary::new()];
    let programs = folders.each_ref().map(|folder| folder.0.join("sessions-helper-part.exe"));
    let [mut here, mut there] = programs.each_ref().map(|program| {
        std::fs::copy(std::env::current_exe().unwrap(), program).unwrap();
        start_from(program, "wait", |_| {})
    });
    assert!(std::fs::write(&programs[0], "").is_err(), "运行中的不能改写");
    windows::processes::end(&programs[0]);
    eventually("没有结束", || here.process.try_wait().unwrap().is_some());
    eventually("仍不能改写", || std::fs::write(&programs[0], "").is_ok());
    assert!(there.process.try_wait().unwrap().is_none());
}

/// 更新的安装程序或它装好的程序是否在运行，守护进程据此决定等不等
#[test]
fn installers_are_noticed() {
    let folder = Temporary::new();
    let [setup, program] = ["Sessions Helper-0.0.1-installer.exe", "sessions-helper-new.exe"].map(|name| folder.0.join(name));
    assert!(!windows::processes::installing(&program));
    for path in [&setup, &program] {
        std::fs::copy(std::env::current_exe().unwrap(), path).unwrap();
        let running = start_from(path, "wait", |_| {});
        assert!(windows::processes::installing(&program), "{path:?}");
        drop(running);
        eventually("已经结束", || !windows::processes::installing(&program));
    }
}

/// Claude Code 的记录有两种写法；其中 .NET 的一种由 PowerShell 得出，以实际的结果核对
#[test]
fn records_match_their_process() {
    let (system, fake) = (system(), start("wait", |_| {}));
    let key = info(&system, &fake).key;
    let matches = |start: Option<&str>, domain: Option<&str>| system.processes.matches_record(key, start, domain);
    assert_eq!(matches(Some(&key.started.to_string()), None), Some(true));
    assert_eq!(matches(Some(&(key.started + 30_000_000).to_string()), None), Some(false));
    assert_eq!((matches(None, None), matches(Some("?"), None)), (None, None));
    assert_eq!(matches(Some(&key.started.to_string()), Some("linux:0123:pid:[1]")), Some(false), "WSL 中的");
    assert_eq!(matches(Some(&key.started.to_string()), Some(&format!("win32:{}", system.host.machine()))), Some(true));
    let ticks = Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &format!("(Get-Process -Id {}).StartTime.Ticks", key.pid)]).output().unwrap();
    let ticks = String::from_utf8_lossy(&ticks.stdout).trim().to_string();
    assert_eq!(matches(Some(&ticks), None), Some(true), "{ticks} {}", key.started);
}

/// Git Bash 执行的原生程序：环境中的标记由下级继承并可读出，即使父子链已经断开（DESIGN.md 第 10.1 节第 2 项）。
/// Git Bash 自带的工具（sleep 等）由它自行传递环境，系统中读不到；读不到时只是不归入会话，因此不要求
#[test]
fn commands_of_git_bash_keep_their_marks() {
    let bash = Path::new(&std::env::var("ProgramFiles").unwrap()).join(r"Git\bin\bash.exe");
    if !bash.exists() {
        println!("没有 Git Bash，略过");
        return;
    }
    let system = system();
    let own = std::env::current_exe().unwrap();
    let script = r#"sleep 61 & "$0" windows::helper --exact --ignored --nocapture & exec "$0" windows::helper --exact --ignored --nocapture"#;
    let process = Command::new(bash).args(["-c", script]).arg(&own).env(ROLE, "linger").env("CLAUDE_CODE_SESSION_ID", "s-1").env("CLAUDE_CODE_CHILD_SESSION", "1").stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
    let fake = Fake { process, said: String::new() };
    let names = ["CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_CHILD_SESSION"];
    let mark = |info: &ProcessInfo| matches!(system.processes.environment(info.key, &names), Read::Value(found) if found.get("CLAUDE_CODE_SESSION_ID").is_some_and(|id| id == "s-1") && found.len() == 2);
    let name = own.file_stem().unwrap().to_string_lossy().into_owned();
    let mut found = vec![];
    eventually("没有找到两个原生程序", || {
        found = system.processes.list().into_iter().filter(|info| info.name == name && mark(info)).collect::<Vec<_>>();
        found.len() >= 2
    });
    for info in system.processes.list().iter().filter(|info| info.name.eq_ignore_ascii_case("sleep")) {
        println!("sleep {} 上级 {:?} 能读出标记：{}", info.key.pid, info.parent, mark(info));
    }
    for info in &found {
        println!("{} 上级 {:?} 脱离 {}", info.key.pid, info.parent, info.orphaned);
        assert_eq!(system.control.terminate(&[info.key]), [info.key]);
    }
    drop(fake);
}

#[test]
fn the_computer() {
    let system = system();
    let host = &system.host;
    let load = host.load();
    println!("{load:?}");
    assert!(load.memory > 1 << 30 && load.available > 0 && (1..=100).contains(&load.percent));
    assert!(load.level != PressureLevel::Critical, "测试环境的内存应当充足");
    let before = host.uptime();
    std::thread::sleep(SECOND / 10);
    let passed = host.uptime() - before;
    assert!((SECOND / 20..SECOND).contains(&passed), "{passed:?}");
    println!("空闲 {:?} 锁定 {:?} 前台 {:?} 玻璃 {:?} 防火墙 {:?}", host.idle(), host.locked(), host.frontmost(), host.glass_block(), host.firewall([8443, 8444]));
    assert!(host.frontmost().is_some());
    assert!(!matches!(host.firewall([8443, 8444]), Firewall::Blocked(Some(_))));
    let languages = host.languages();
    assert!(!languages.is_empty() && languages.iter().all(|language| language.len() >= 2), "{languages:?}");
    assert!(!host.device().is_empty() && host.machine().len() == 36);
    assert!(host.can_open("https") && !host.can_open("sessions-helper-no-such-scheme"));
    let gpu = system.processes.gpu();
    println!("GPU {}", gpu.as_ref().map_or("没有".into(), |found| format!("首次 {} 项", found.len())));
    if let Some(first) = gpu {
        assert!(first.is_empty());
        std::thread::sleep(SECOND);
        assert!(system.processes.gpu().unwrap().values().all(|percent| (0.0..=100.0).contains(percent)));
    }
}

/// 没有安装时系统不认识应用标识：如实告知，发送与撤回都不出错
#[test]
fn notifications_without_installation() {
    let system = system();
    let state = system.notifications.state();
    assert_eq!((state.permission, state.sounds.len()), (Permission::Unknown, 4));
    system.notifications.post(Note { id: "a".into(), title: "测试".into(), ..Note::default() });
    system.notifications.withdraw(&["a".into()]);
}

struct Temporary(PathBuf);

impl Temporary {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("sessions-helper-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        Temporary(folder)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
