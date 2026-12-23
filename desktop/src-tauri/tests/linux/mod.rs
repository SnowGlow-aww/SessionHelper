//! Linux 系统层的真实进程测试，由 `tests/processes.rs` 引入，只操作自己启动的进程。
//!
//! 标有 `ignore` 的几项不是测试：由其他测试以本程序另行启动，充当“应用”与“守护”。

mod bus;

use sessions_helper::contract::{Permission, PressureLevel, ProcessKey, Tool, TrayKind};
use sessions_helper::sys::linux::{self, control::Controls, guard, proc::Proc};
use sessions_helper::sys::{Control, Note, ProcessInfo, Processes, Read, ShellEvent};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 测试结束时一并结束的进程
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Running {
    fn start(command: &mut Command) -> Self {
        Running(command.spawn().unwrap())
    }

    /// 以 bash 执行；其首个输出行一并返回
    fn script(script: &str) -> (Self, String) {
        let mut child = Command::new("bash").args(["-c", script]).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        (Running(child), line.trim().to_string())
    }

    fn key(&self, proc: &Proc) -> ProcessKey {
        key(proc, self.0.id())
    }
}

fn key(proc: &Proc, pid: u32) -> ProcessKey {
    ProcessKey { pid, started: proc.find(pid).expect("进程不存在").started }
}

/// 每隔 20 毫秒核对一次，至多 limit
fn within(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

const SOON: Duration = Duration::from_secs(5);

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("sessions-helper-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    fs::canonicalize(folder).unwrap()
}

fn info(proc: &Proc, pid: u32) -> Option<ProcessInfo> {
    proc.list().into_iter().find(|info| info.key.pid == pid)
}

/// 某进程的下级中名称相符的
fn below(proc: &Proc, root: u32, name: &str) -> Option<ProcessInfo> {
    let all: HashMap<u32, ProcessInfo> = proc.list().into_iter().map(|info| (info.key.pid, info)).collect();
    let within = |mut pid: u32| {
        for _ in 0..16 {
            match all.get(&pid).and_then(|info| info.parent) {
                Some(parent) if parent == root => return true,
                Some(parent) => pid = parent,
                None => return false,
            }
        }
        false
    };
    all.values().find(|info| info.name == name && within(info.key.pid)).cloned()
}

fn controls() -> (Arc<Proc>, Controls) {
    let proc = Arc::new(linux::processes());
    (proc.clone(), Controls::new(proc))
}

#[test]
fn lists_quickly_and_correctly() {
    let proc = linux::processes();
    let children: Vec<Running> = (0..500).map(|_| Running::start(Command::new("sleep").arg("60"))).collect();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    proc.list();
    let best = (0..10).map(|_| {
        let start = Instant::now();
        let count = proc.list().len();
        assert!(count >= 500, "{count}");
        start.elapsed()
    });
    let best = best.min().unwrap();
    println!("list()：{best:?}");
    // 没有优化的构建慢得多，不能以此衡量
    assert!(best < Duration::from_millis(if cfg!(debug_assertions) { 120 } else { 20 }), "{best:?}");

    let all: HashMap<u32, ProcessInfo> = proc.list().into_iter().map(|info| (info.key.pid, info)).collect();
    for child in &children {
        let one = &all[&child.0.id()];
        assert_eq!((one.name.as_str(), one.parent, one.paused, one.orphaned), ("sleep", Some(std::process::id()), false, false));
        assert!((one.started_at - now).abs() < 30_000 && one.memory > 0 && one.key.started > 0, "{one:?}");
    }
    assert!(!all.contains_key(&std::process::id()));
}

#[test]
fn reads_details() {
    let (proc, folder) = (linux::processes(), folder("details"));
    let mut command = Command::new("sleep");
    command.arg("60").env("CLAUDE_CODE_SESSION_ID", "abc").env("CLAUDE_CODE_CHILD_SESSION", "1").env("SECRET", "x").current_dir(&folder);
    let child = Running::start(&mut command);
    let key = child.key(&proc);
    assert!(within(SOON, || proc.arguments(key) == Read::Value(vec!["sleep".into(), "60".into()])));
    let wanted = ["CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_PID"];
    let expected = HashMap::from([("CLAUDE_CODE_SESSION_ID".to_string(), "abc".to_string()), ("CLAUDE_CODE_CHILD_SESSION".to_string(), "1".to_string())]);
    assert_eq!(proc.environment(key, &wanted), Read::Value(expected));
    assert_eq!(proc.folder(key), Read::Value(folder));
    let program = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|folder| folder.join("sleep")).find(|path| path.is_file()).unwrap();
    assert_eq!(proc.executable(key), Read::Value(fs::canonicalize(program).unwrap()));
    // 启动时间不符的，一律不给出
    let other = ProcessKey { started: key.started + 1, ..key };
    assert_eq!((proc.arguments(other), proc.environment(other, &wanted), proc.folder(other)), (Read::Missing, Read::Missing, Read::Missing));
    // 其他用户的进程：参数可读，环境不可读
    if rustix::process::geteuid().as_raw() != 0 {
        let stat = fs::read("/proc/1/stat").unwrap();
        let first = ProcessKey { pid: 1, started: linux::parse::stat(&stat).unwrap().started };
        assert_eq!(proc.environment(first, &wanted), Read::Denied);
        assert!(info(&proc, 1).is_none());
    }
    // Claude Code 的记录：启动时间的滴答数，与本机、本进程号空间的标识
    let domain = format!("linux:{}:{}", linux::machine_id().unwrap(), fs::read_link("/proc/self/ns/pid").unwrap().display());
    assert_eq!(proc.matches_record(key, Some(&key.started.to_string()), Some(&domain)), Some(true));
    assert_eq!(proc.matches_record(key, Some(&key.started.to_string()), Some("linux:other:pid:[1]")), Some(false));
}

#[test]
fn sees_orphans() {
    let proc = linux::processes();
    let (mut shell, inner) = Running::script("sleep 61 & echo $!; sleep 1; exit 0");
    let inner: u32 = inner.parse().unwrap();
    let before = info(&proc, inner).unwrap();
    assert_eq!((before.parent, before.orphaned), (Some(shell.0.id()), false));
    shell.0.wait().unwrap();
    let after = info(&proc, inner).unwrap();
    assert!(after.orphaned && after.key == before.key && after.group == before.group && after.parent != before.parent, "{after:?}");
    // 首次见到时已经脱离的，由进程会话号得知
    assert!(info(&linux::processes(), inner).unwrap().orphaned);
    let _ = Command::new("kill").arg(inner.to_string()).status();
}

#[test]
fn sees_open_files() {
    let (proc, folder) = (linux::processes(), folder("files"));
    let path = |name: &str| folder.join(name);
    fs::write(path("read"), "x").unwrap();
    let script = format!("cd '{}'; exec 7<read 8>written 9>held.lock; flock 9; echo ready; exec sleep 60", folder.display());
    let (child, ready) = Running::script(&script);
    assert_eq!(ready, "ready");
    let key = child.key(&proc);
    let Read::Value(mut written) = proc.writable(key) else { panic!("读不到打开的文件") };
    // 标准错误可能指向别处的文件
    written.retain(|path| path.starts_with(&folder));
    written.sort();
    assert_eq!(written, [path("held.lock"), path("written")]);
    fs::write(path("unused.lock"), "").unwrap();
    let found = proc.holders(&[path("held.lock"), path("written"), path("unused.lock"), path("missing.lock")]);
    assert_eq!(found, HashMap::from([(path("held.lock"), vec![key]), (path("written"), vec![key])]));
}

#[test]
fn sees_listening_ports() {
    let proc = linux::processes();
    let script = "exec python3 -c 'import socket, time\ns = socket.socket(); s.bind((\"127.0.0.1\", 0)); s.listen(); print(\"ready\", flush=True); time.sleep(60)'";
    let quiet = Running::start(Command::new("sleep").arg("60"));
    let before = proc.listening().unwrap();
    let (server, ready) = Running::script(script);
    assert_eq!(ready, "ready");
    let after = proc.listening().unwrap();
    assert!(!before.contains(&server.0.id()) && after.contains(&server.0.id()) && !after.contains(&quiet.0.id()));
}

#[test]
fn abilities_are_available() {
    let abilities = controls().1.abilities();
    assert!(abilities.pause && abilities.intervene && abilities.graceful, "{abilities:?}");
}

/// 各种 shell 中的进程：须一并停下外层的 shell，恢复后外层照常执行完毕
#[test]
fn pauses_and_resumes() {
    let (proc, control) = controls();
    for script in ["(cd /tmp; sleep 62; true); true", "for i in 1; do sleep 62; true; done | cat; true", "x=$(sleep 62; true); true", "bash -ic 'sleep 62; true' 2>/dev/null; true", "sh -c 'sleep 62; true'; true"] {
        let mut shell = Running::start(Command::new("bash").args(["-c", script]).stdin(Stdio::null()));
        let mut found = None;
        assert!(within(SOON, || { found = below(&proc, shell.0.id(), "sleep"); found.is_some() }), "{script}");
        let tool = found.unwrap().key;
        let paused = control.pause(&[tool]);
        let holders = paused.holders[&tool].clone();
        assert!(paused.keys == [tool] && holders.contains(&shell.key(&proc)), "{script}: {paused:?}");
        std::thread::sleep(Duration::from_millis(300));
        assert!(control.is_paused(tool) && holders.iter().all(|key| control.is_paused(*key)), "{script}");
        assert!(info(&proc, tool.pid).unwrap().paused);
        assert_eq!((control.resume(&paused.keys), control.resume(&holders)), (vec![tool], holders.clone()));
        assert!(within(SOON, || !control.is_paused(tool) && holders.iter().all(|key| !control.is_paused(*key))), "{script}");
        assert_eq!(control.terminate(&[tool]), [tool]);
        assert!(within(SOON, || matches!(shell.0.try_wait(), Ok(Some(_)))), "{script}：外层没有执行完毕");
        assert!(!control.exists(tool));
    }
}

/// 停住之后不再占用 CPU
#[test]
fn paused_processes_stand_still() {
    let (proc, control) = controls();
    let child = Running::start(Command::new("bash").args(["-c", "while :; do :; done"]));
    let key = child.key(&proc);
    let used = || info(&proc, key.pid).unwrap().cpu;
    assert!(within(SOON, || used() > 50_000_000));
    assert_eq!(control.pause(&[key]).keys, [key]);
    assert!(within(SOON, || control.is_paused(key)));
    let stopped = used();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(used(), stopped);
    control.resume(&[key]);
    assert!(within(SOON, || used() > stopped));
}

/// 启动时间不符的，任何操作都不执行
#[test]
fn checks_identity() {
    let (proc, control) = controls();
    let child = Running::start(Command::new("sleep").arg("60"));
    let key = child.key(&proc);
    let (wrong, lowered) = (ProcessKey { started: key.started + 1, ..key }, info(&proc, key.pid).unwrap().lowered);
    assert!(control.pause(&[wrong]).keys.is_empty() && control.terminate(&[wrong]).is_empty() && control.lower_priority(&[wrong]).is_empty() && control.resume(&[wrong]).is_empty());
    control.force_quit(&[wrong]);
    std::thread::sleep(Duration::from_millis(100));
    assert!(control.exists(key) && !control.exists(wrong) && !control.is_paused(key));
    assert_eq!(info(&proc, key.pid).unwrap().lowered, lowered);
    // 自身与 1 号进程不在可操作之列
    let own = ProcessKey { pid: std::process::id(), started: linux::parse::stat(&fs::read("/proc/self/stat").unwrap()).unwrap().started };
    assert!(control.pause(&[own, ProcessKey { pid: 1, started: 0 }]).keys.is_empty());
}

/// 进程恰好在暂停时退出，等待它的 shell 不能一直停着
#[test]
fn exiting_processes_do_not_freeze_their_shell() {
    let (proc, control) = controls();
    let mut shell = Running::start(Command::new("bash").args(["-c", "for i in $(seq 100000); do /usr/bin/env true; done"]));
    let outer = shell.key(&proc);
    let mut met = 0;
    for _ in 0..300 {
        for info in proc.list().into_iter().filter(|info| info.parent == Some(outer.pid)) {
            met += 1;
            let result = control.pause(&[info.key]);
            control.resume(&result.keys);
            control.resume(&result.holders.values().flatten().copied().collect::<Vec<_>>());
            assert!(!result.keys.is_empty() || result.holders.is_empty());
        }
    }
    assert!(met > 0);
    assert!(within(SOON, || !control.is_paused(outer)) && matches!(shell.0.try_wait(), Ok(None)));
}

#[test]
fn forces_stubborn_processes() {
    let (proc, control) = controls();
    let (mut child, ready) = Running::script("trap '' TERM; echo ready; while :; do sleep 0.05; done");
    assert_eq!(ready, "ready");
    let key = child.key(&proc);
    control.pause(&[key]);
    assert_eq!(control.terminate(&[key]), [key]);
    std::thread::sleep(Duration::from_millis(300));
    assert!(control.exists(key) && !control.is_paused(key));
    control.force_quit(&[key]);
    assert!(within(SOON, || matches!(child.0.try_wait(), Ok(Some(_)))));
    assert!(!control.exists(key));
}

/// 每个线程都须降低，另有自动编组的一项
#[test]
fn lowers_every_thread() {
    let (proc, control) = controls();
    let script = "exec python3 -c 'import os, threading, time\nos.setsid()\nfor _ in range(3): threading.Thread(target=time.sleep, args=(60,), daemon=True).start()\nprint(\"ready\", flush=True); time.sleep(60)'";
    let (child, ready) = Running::script(script);
    assert_eq!(ready, "ready");
    let key = child.key(&proc);
    assert_eq!(control.lower_priority(&[key]), [key]);
    let threads: Vec<i32> = fs::read_dir(format!("/proc/{}/task", key.pid)).unwrap().flatten().map(|thread| linux::parse::stat(&fs::read(thread.path().join("stat")).unwrap()).unwrap().nice).collect();
    assert!(threads.len() == 4 && threads.iter().all(|nice| *nice == 10), "{threads:?}");
    assert!(info(&proc, key.pid).unwrap().lowered);
    if let Ok(group) = fs::read_to_string(format!("/proc/{}/autogroup", key.pid)) {
        assert!(group.trim().ends_with("nice 10"), "{group}");
    }
}

// MARK: 守护

fn helper(name: &str) -> Vec<OsString> {
    [&format!("linux::{name}"), "--exact", "--ignored", "--nocapture"].map(OsString::from).to_vec()
}

/// 暂停清单，写法与 `watch::pauses` 相同
fn write_list(path: &Path, items: &[(ProcessKey, Vec<ProcessKey>)]) {
    let one = |(key, holders): &(ProcessKey, Vec<ProcessKey>)| serde_json::json!({ "id": "x", "keys": [key], "holders": [[key, holders]], "session": "s", "reason": "r" });
    fs::write(path, serde_json::to_vec(&items.iter().map(one).collect::<Vec<_>>()).unwrap()).unwrap();
}

#[test]
#[ignore = "由其他测试启动，充当守护"]
fn as_guard() {
    guard::run(Path::new(&std::env::args_os().next_back().unwrap()));
}

/// 充当应用：建立守护、暂停 PAUSE_TARGET，写入清单后等候
#[test]
#[ignore = "由其他测试启动，充当应用"]
fn as_application() {
    let list = PathBuf::from(std::env::var_os("PAUSE_LIST").unwrap());
    let proc = Arc::new(linux::processes());
    let control = Controls::with_guard(proc.clone(), std::env::current_exe().unwrap(), helper("as_guard"));
    let target = key(&proc, std::env::var("PAUSE_TARGET").unwrap().parse().unwrap());
    assert!(control.guard(&list) && control.guard(&list));
    let paused = control.pause(&[target]);
    write_list(&list, &[(target, paused.holders[&target].clone())]);
    println!("\npaused");
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    // 正常退出：先自行恢复，再删除清单
    control.resume(&[target]);
    control.resume(&paused.holders[&target]);
    fs::remove_file(&list).unwrap();
}

/// 应用与其输出；输出须保留到它退出，否则它写不出余下的内容而出错
fn start_application(list: &Path, target: ProcessKey) -> (Running, impl Iterator<Item = String>) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(helper("as_application")).env("PAUSE_LIST", list).env("PAUSE_TARGET", target.pid.to_string());
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
    let child = Running(child);
    assert!(output.any(|line| line.trim() == "paused"), "应用没有暂停进程");
    (child, output)
}

/// 应用被强制结束后，守护恢复清单中的进程与外层的 shell，并删除清单
#[test]
fn resumes_after_a_crash() {
    let ((proc, control), folder) = (controls(), folder("guard"));
    let shell = Running::start(Command::new("bash").args(["-c", "sleep 63; true"]));
    let mut found = None;
    assert!(within(SOON, || { found = below(&proc, shell.0.id(), "sleep"); found.is_some() }));
    let (target, outer, list) = (found.unwrap().key, shell.key(&proc), folder.join("paused.json"));
    let (mut application, _output) = start_application(&list, target);
    assert!(within(SOON, || control.is_paused(target) && control.is_paused(outer)));
    application.0.kill().unwrap();
    application.0.wait().unwrap();
    assert!(within(SOON, || !control.is_paused(target) && !control.is_paused(outer) && !list.exists()), "应用意外退出后没有恢复");
    assert!(control.exists(target) && control.exists(outer));

    // 正常退出时由应用自行恢复，守护随之退出
    let (mut application, _output) = start_application(&list, target);
    let guards = || proc.list().into_iter().filter(|info| info.name == "sessions-guard").count();
    assert!(control.is_paused(target) && guards() == 1);
    application.0.stdin.take().unwrap().write_all(b"\n").unwrap();
    assert!(application.0.wait().unwrap().success());
    assert!(within(SOON, || !control.is_paused(target) && !control.is_paused(outer) && guards() == 0));
    control.terminate(&[target]);
}

/// 清单中启动时间不符的不恢复：进程号可能已属于其他进程
#[test]
fn guard_checks_identity() {
    let ((proc, control), folder) = (controls(), folder("identity"));
    let (one, two) = (Running::start(Command::new("sleep").arg("60")), Running::start(Command::new("sleep").arg("60")));
    let (one, two) = (one.key(&proc), two.key(&proc));
    assert_eq!(control.pause(&[one, two]).keys.len(), 2);
    let list = folder.join("paused.json");
    write_list(&list, &[(one, vec![]), (ProcessKey { started: two.started + 1, ..two }, vec![])]);
    guard::restore(&list);
    assert!(within(SOON, || !control.is_paused(one)) && control.is_paused(two) && !list.exists());
    guard::restore(&list);
}

/// 正式的程序认识 `--guard`；不认识的程序不能充当守护，此时不得暂停
#[test]
fn guards_are_confirmed() {
    let (proc, folder) = (Arc::new(linux::processes()), folder("confirmed"));
    let list = folder.join("paused.json");
    let real = Controls::with_guard(proc.clone(), env!("CARGO_BIN_EXE_sessions-helper").into(), vec!["--guard".into()]);
    assert!(real.guard(&list), "--guard 须由 shell::cli 转交 sys::linux::guard::run");
    for program in ["true", "/nowhere/program"] {
        assert!(!Controls::with_guard(proc.clone(), program.into(), vec![]).guard(&list));
    }
}

// MARK: 窗口

#[test]
#[ignore = "由下一项启动，充当有窗口的程序"]
fn as_window() {
    let _display = std::os::unix::net::UnixStream::connect(std::env::var_os("SESSIONS_HELPER_DISPLAY").unwrap()).unwrap();
    println!("\nconnected");
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read_line(&mut String::new());
}

/// 与显示服务相连的进程由内核的套接字清单得知。此处以普通的套接字代替显示服务
#[test]
fn windows_are_found() {
    let folder = folder("display");
    let path = folder.join("display");
    let server = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap()).args(helper("as_window")).env("SESSIONS_HELPER_DISPLAY", &path).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
    let child = Running(child);
    let (_accepted, _) = server.accept().unwrap();
    assert!(lines.any(|line| line == "connected"));
    let name = path.to_string_lossy().into_owned().into_bytes();
    let proc = Proc::new("/proc".into(), linux::proc::Outside { displays: Box::new(move || linux::connected(|found| found == name)), ..linux::outside() });
    assert_eq!(proc.windowed(), Some(std::collections::HashSet::from([child.0.id()])));
    assert!(linux::processes().windowed().is_some(), "内核应能列出套接字");
}

// MARK: 退出与系统的状况

#[test]
#[ignore = "由其他测试启动，充当应用"]
fn as_terminated() {
    let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
    linux::on_signals(events, || {
        println!("\nexited");
        std::process::exit(0);
    });
    println!("\nwaiting");
    std::io::stdout().flush().unwrap();
    if let Some(ShellEvent::Ending(ending)) = received.blocking_recv() {
        println!("\nended");
        ending.finish();
    }
    std::thread::sleep(Duration::from_secs(10));
}

/// 收到 SIGTERM 时先告知 shell，等到恢复完成后才退出
#[test]
fn ends_in_order() {
    let mut child = Command::new(std::env::current_exe().unwrap()).args(helper("as_terminated")).stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
    let mut child = Running(child);
    assert!(lines.any(|line| line == "waiting"));
    let _ = Command::new("kill").args(["-TERM", &child.0.id().to_string()]).status();
    let rest: Vec<String> = lines.filter(|line| line == "ended" || line == "exited").collect();
    assert_eq!(rest, ["ended", "exited"]);
    assert_eq!(child.0.wait().unwrap().code(), Some(0));
}

/// 以本程序另行执行一项，附上给定的环境变量；为 None 的去掉。总线的连接为全进程共用，因此不能在同一进程中改换环境
fn run_apart(name: &str, variables: &[(&str, Option<&str>)]) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(helper(name));
    for (name, value) in variables {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    assert!(command.status().unwrap().success(), "{name} 没有通过");
}

/// 没有会话总线、显卡与桌面环境时，各项如实返回，不报错也不久等
#[test]
fn falls_back_without_a_desktop() {
    run_apart("without_a_desktop", &[("DBUS_SESSION_BUS_ADDRESS", Some("unix:path=/nowhere/bus")), ("DISPLAY", None), ("WAYLAND_DISPLAY", None), ("XDG_SESSION_TYPE", None), ("XDG_CURRENT_DESKTOP", None)]);
}

#[test]
#[ignore = "由上一项启动"]
fn without_a_desktop() {
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();
    let start = Instant::now();
    let system = linux::system(events);
    assert_eq!(system.tray.kind(), TrayKind::None);
    assert_eq!(system.notifications.state().permission, Permission::Unknown);
    assert_eq!(system.notifications.state().sounds.len(), 4);
    system.notifications.post(Note { id: "a".into(), title: "x".into(), ..Default::default() });
    system.notifications.withdraw(&["a".into()]);
    assert_eq!((system.host.frontmost(), system.host.idle(), system.host.glass_block()), (None, None, None));
    println!("锁定：{:?}，防火墙：{:?}，GPU：{:?}，语言：{:?}", system.host.locked(), system.host.firewall([8443, 8444]), system.processes.gpu().map(|all| all.len()), system.host.languages());
    assert!(!system.host.can_open("sessions-helper-test") && system.host.application_icon(Tool::Claude).is_none());
    assert!(start.elapsed() < Duration::from_secs(12), "{:?}", start.elapsed());

    let load = system.host.load();
    assert!(load.memory > 1 << 28 && load.available > 0 && load.available < 2 * load.memory + (1 << 40) && load.percent <= 100, "{load:?}");
    assert!(load.level != PressureLevel::Critical || load.percent > 50, "{load:?}");
    let up = system.host.uptime();
    std::thread::sleep(Duration::from_millis(50));
    assert!(system.host.uptime() > up && !system.host.device().is_empty() && !system.host.machine().is_empty());
}
