//! 归属与占用。对应原版 `tests/performance.swift` 的各项，以虚构的进程代替真实的；真实进程见 `tests/processes.rs`。

use super::*;
use crate::sys::demo::{FakeProcess, Machine};

const GB: u64 = 1 << 30;

fn key(pid: u32) -> ProcessKey {
    ProcessKey { pid, started: u64::from(pid) }
}

fn root(pid: u32, session: &str) -> Root {
    Root { key: key(pid), session: session.into(), has_commands: true }
}

struct Scene {
    machine: Arc<Machine>,
    sampler: Sampler,
}

fn marks(session: &str) -> Read<HashMap<String, String>> {
    Read::Value(HashMap::from([(SESSION.into(), session.into()), (CHILD.into(), "1".into()), (CLAUDE.into(), "100".into()), ("SECRET".into(), "x".into())]))
}

fn unmarked(session: &str) -> Read<HashMap<String, String>> {
    Read::Value(HashMap::from([(SESSION.into(), session.into())]))
}

fn words(text: &str) -> Read<Vec<String>> {
    Read::Value(text.split(' ').map(String::from).collect())
}

const SNAPSHOT: &str = "/bin/bash -c source\u{a0}/home/x/.claude/shell-snapshots/snapshot-bash-1.sh";

impl Scene {
    /// 登录 shell（12）之中运行着会话（100），其终端为 11
    fn new() -> Self {
        let machine = Machine::new();
        let sampler = Sampler::new(&machine.clone().system());
        let mut scene = Scene { machine, sampler };
        scene.add(11, None, "myterm", |_| {});
        scene.add(12, Some(11), "bash", |process| process.info.group = Some(12));
        scene.add(100, Some(12), "claude", |process| {
            process.info.group = Some(12);
            process.arguments = words("claude");
        });
        scene
    }

    fn add(&mut self, pid: u32, parent: Option<u32>, name: &str, change: impl FnOnce(&mut FakeProcess)) {
        let mut process = FakeProcess::new(pid, parent, name);
        process.info.group = Some(parent.unwrap_or(pid) as i32);
        change(&mut process);
        self.machine.processes.lock().unwrap().push(process);
    }

    /// 一条命令：由会话启动的 shell，自成一个进程会话
    fn command(&mut self, pid: u32) {
        self.add(pid, Some(100), "bash", |process| {
            process.info.group = Some(pid as i32);
            process.arguments = words(SNAPSHOT);
        });
    }

    fn change(&self, pid: u32, change: impl FnOnce(&mut FakeProcess)) {
        change(self.machine.processes.lock().unwrap().iter_mut().find(|process| process.info.key.pid == pid).unwrap());
    }

    fn remove(&self, pid: u32) {
        let mut processes = self.machine.processes.lock().unwrap();
        processes.retain(|process| process.info.key.pid != pid);
        // 其下级改由系统接管
        for process in processes.iter_mut().filter(|process| process.info.parent == Some(pid)) {
            (process.info.parent, process.info.orphaned) = (None, true);
        }
    }

    fn sample(&mut self, roots: &[Root]) -> HashMap<ProcessKey, Group> {
        *self.machine.uptime.lock().unwrap() += Duration::from_secs(1);
        self.sampler.sample(roots)
    }

    /// 只有一个会话时，其中的进程及是否为命令
    fn commands(&mut self) -> Vec<(u32, bool)> {
        self.members(&[root(100, "s")], 100)
    }

    fn members(&mut self, roots: &[Root], of: u32) -> Vec<(u32, bool)> {
        let of = if of == 0 { ENDED } else { key(of) };
        let mut list: Vec<(u32, bool)> = self.sample(roots).get(&of).map(|group| group.processes.iter().map(|process| (process.key.pid, process.is_command)).collect()).unwrap_or_default();
        list.sort();
        list
    }

    /// 重新开始采样，此前记住的归属一概没有
    fn fresh(&mut self) -> &mut Self {
        self.sampler = Sampler::new(&self.machine.clone().system());
        self
    }
}

#[test]
fn descendants_and_commands() {
    let mut s = Scene::new();
    s.command(200);
    s.add(201, Some(200), "cargo", |_| {});
    s.add(202, Some(201), "rustc", |_| {});
    // MCP 服务与 claude 自身使用的工具没有命令的标记
    s.add(300, Some(100), "node", |process| process.environment = unmarked("s"));
    s.add(301, Some(300), "python3", |_| {});
    s.add(302, Some(100), "git", |process| process.info.group = Some(302));
    // 与会话无关的
    s.add(400, Some(12), "vim", |_| {});
    s.add(401, None, "firefox", |_| {});
    let expected = [(100, false), (200, true), (201, true), (202, true), (300, false), (301, false), (302, false)];
    assert_eq!(s.commands(), expected);
    assert_eq!(s.commands(), expected, "再次采样时相同");
}

#[test]
fn how_commands_are_told() {
    let mut s = Scene::new();
    let mut marked = |pid: u32, arguments: &str, environment, own_group: bool| {
        s.add(pid, Some(100), "tool", |process| {
            process.info.group = Some(if own_group { pid as i32 } else { 12 });
            (process.arguments, process.environment) = (words(arguments), environment);
        });
    };
    marked(200, "tool", marks("s"), true); // 以 exec 换成其他程序的命令
    marked(201, "bash -c true;__CLAUDE_CC_RETURN_TO", Read::Value(HashMap::new()), true); // 没有环境快照
    marked(202, "tool", unmarked("s"), true); // claude 自身使用的工具
    marked(203, "tool", marks("s"), false); // 与会话同一个进程会话号
    marked(204, r"C:\git\bash.exe -c source C:\Users\x\.claude\shell-snapshots\snapshot-bash-1.sh", Read::Missing, true);
    marked(205, SNAPSHOT, Read::Denied, true); // 读不到环境变量的一律不算
    marked(206, "tool", Read::Denied, true);
    assert_eq!(s.commands()[1..], [(200, true), (201, true), (202, false), (203, false), (204, true), (205, false), (206, false)]);
    // 其下级同样不算
    s.add(210, Some(205), "node", |_| {});
    assert!(s.commands().contains(&(210, false)));
    // 只有能够区分命令的工具才可干预
    let codex = Root { has_commands: false, ..root(100, "s") };
    assert!(s.fresh().members(&[codex], 100).iter().all(|(_, is_command)| !is_command));
}

/// Windows：没有进程会话号。PowerShell 的命令只有环境变量中的标记，钩子同样有，但很短
#[test]
fn powershell_and_hooks() {
    let mut s = Scene::new();
    let now = crate::demo::now();
    s.machine.processes.lock().unwrap().iter_mut().for_each(|process| process.info.group = None);
    let mut shell = |pid: u32, age: Millis| {
        s.add(pid, Some(100), "pwsh", |process| {
            (process.info.group, process.info.started_at) = (None, now - age);
            process.environment = marks("s");
        });
    };
    shell(200, 60_000);
    shell(201, 500);
    assert_eq!(s.commands()[1..], [(200, true), (201, false)]);
    s.change(201, |process| process.info.started_at = now - 4000);
    assert_eq!(s.commands()[1..], [(200, true), (201, true)], "满三秒后再认定");
    // 父子链断开之后仍然记得
    s.add(202, Some(200), "node", |process| process.info.group = None);
    s.commands();
    s.remove(200);
    assert_eq!(s.commands()[1..], [(201, true), (202, true)]);
}

#[test]
fn orphans_keep_their_session() {
    let mut s = Scene::new();
    s.command(200);
    s.add(201, Some(200), "sleep", |process| process.environment = Read::Missing);
    s.commands();
    s.remove(200);
    let group = s.sample(&[root(100, "s")]).remove(&key(100)).unwrap();
    let sleep = group.processes.iter().find(|process| process.key == key(201)).unwrap();
    assert!(sleep.orphaned && sleep.is_command, "环境变量不可读取的，沿用此前的归属");

    // 没有见过的，依据环境变量
    assert_eq!(s.fresh().commands(), [(100, false)]);
    s.change(201, |process| process.environment = marks("s"));
    assert_eq!(s.fresh().commands(), [(100, false), (201, true)], "脱离父进程的进程依据环境变量归属原会话，并视为命令");
    s.change(201, |process| process.environment = unmarked("s"));
    assert_eq!(s.fresh().commands(), [(100, false), (201, false)], "没有命令标记的归入会话，但不视为命令");
    s.change(201, |process| process.environment = Read::Value(HashMap::from([(SESSION.into(), "closed".into()), (CHILD.into(), "1".into())])));
    assert_eq!(s.fresh().members(&[root(100, "s")], 0), [(201, true)], "会话已关闭的，归入单独的一组");
    s.change(201, |process| (process.info.orphaned, process.info.parent) = (false, Some(12)));
    assert_eq!(s.fresh().members(&[root(100, "s")], 0), [], "仍有上级而会话不明的，不归入任何一组");
    s.change(201, |process| process.environment = Read::Denied);
    assert_eq!(s.fresh().commands(), [(100, false)], "无权读取的不归入会话");
}

/// 命令的外壳退出前没有见过、环境变量又不可读取的，依据进程会话号
#[test]
fn process_groups() {
    let mut s = Scene::new();
    s.command(200);
    s.commands();
    s.add(201, Some(200), "sleep", |_| {});
    s.remove(200);
    assert_eq!(s.commands(), [(100, false), (201, true)], "依据进程会话号识别命令留下的进程");
    // 由同一命令中能够读到环境变量的得知
    s.add(210, None, "node", |process| (process.info.group, process.environment) = (Some(200), marks("s")));
    s.add(211, None, "bash", |process| process.info.group = Some(200));
    assert_eq!(s.fresh().commands(), [(100, false), (201, false), (210, true), (211, true)].into_iter().filter(|(pid, _)| *pid != 201).collect::<Vec<_>>());
}

/// 进程会话号被重新使用：上次见过的成员都已退出后，不能只凭它认定
#[test]
fn reused_process_groups() {
    for has_leader in [false, true] {
        let mut s = Scene::new();
        s.command(200);
        s.commands();
        s.remove(200);
        if has_leader {
            s.add(200, None, "login", |process| process.info.key.started = 900);
        }
        let environment = if has_leader { Read::Missing } else { Read::Value(HashMap::new()) };
        s.add(250, None, "important", |process| (process.info.key.started, process.info.group, process.environment) = (901, Some(200), environment));
        assert_eq!(s.commands(), [(100, false)]);
        assert_eq!(s.commands(), [(100, false)]);
    }
    // 仍有见过的成员在其中的，确是同一个，不必另看
    let mut s = Scene::new();
    s.command(200);
    s.add(201, Some(200), "node", |_| {});
    s.commands();
    s.remove(200);
    s.add(202, None, "daemon", |process| (process.info.group, process.environment) = (Some(200), Read::Value(HashMap::new())));
    assert_eq!(s.commands(), [(100, false), (201, true), (202, true)]);
    // 会话进程的进程号被他人使用
    s.add(250, None, "important", |process| process.info.key.started = 900);
    let stale = Root { key: ProcessKey { pid: 250, started: 1 }, ..root(100, "s") };
    let groups = s.sample(&[stale]);
    assert_eq!(groups.keys().collect::<Vec<_>>(), [&ENDED], "其命令视为已关闭的会话所遗留的");
    assert!(!groups[&ENDED].processes.iter().any(|process| process.key.pid == 250));
}

/// 会话之中又有会话
#[test]
fn nested_sessions() {
    let mut s = Scene::new();
    s.command(200);
    s.add(201, Some(200), "claude", |process| process.arguments = words("claude -p"));
    s.add(202, Some(200), "node", |_| {});
    s.add(203, Some(201), "zsh", |process| (process.info.group, process.arguments) = (Some(203), words(SNAPSHOT)));
    // 没有列出的，例如隐藏的会话：自身不视为命令，其命令仍可识别
    assert_eq!(s.commands(), [(100, false), (200, true), (201, false), (202, true), (203, true)], "没有列出的 claude 进程不视为命令");
    let both = [root(100, "s"), root(201, "inner")];
    let now = s.sample(&both);
    let pids = |root: u32| now[&key(root)].processes.iter().map(|process| (process.key.pid, process.is_command)).collect::<HashSet<_>>();
    assert_eq!(pids(100), HashSet::from([(100, false), (200, true), (202, true)]), "命令中又启动了会话时，该命令仍属于外层会话");
    assert_eq!(pids(201), HashSet::from([(201, false), (203, true)]));

    // 脱离了命令、又承载着会话的进程
    let mut s = Scene::new();
    s.add(300, None, "host", |process| (process.info.group, process.environment) = (Some(300), marks("s")));
    s.add(301, Some(300), "claude", |process| process.info.group = Some(300));
    assert!(s.commands().contains(&(300, true)));
    assert!(s.members(&[root(100, "s"), root(301, "inner")], 100).contains(&(300, false)), "承载着其他会话的后台任务只计入、不干预");
    assert!(s.commands().contains(&(300, true)), "该会话结束后恢复");
}

/// 会话记录暂时缺失、会话标识更换
#[test]
fn records_go_missing() {
    let mut s = Scene::new();
    s.command(200);
    s.add(201, None, "node", |process| (process.info.group, process.environment) = (Some(201), marks("s")));
    s.commands();
    s.sample(&[]);
    assert_eq!(s.commands(), [(100, false), (200, true), (201, true)], "会话记录暂时缺失后，仍认得其命令");
    let renamed = [root(100, "another")];
    assert_eq!(s.members(&renamed, 100), [(100, false), (200, true), (201, true)], "会话标识更换后，此前的命令仍归该会话");
    assert_eq!(s.fresh().members(&renamed, 100), [(100, false), (200, true), (201, true)], "没有见过的，以执行命令的 claude 进程为准");
    // 该进程号属于更晚启动的会话时不算
    let mut s = Scene::new();
    s.add(90, None, "node", |process| (process.info.group, process.environment) = (Some(90), marks("s")));
    assert_eq!(s.members(&renamed, 100), [(100, false)]);
    assert_eq!(s.members(&renamed, 0), [(90, true)]);
}

/// 会话打开的应用，以及其中由用户运行的程序
#[test]
fn applications_are_not_commands() {
    let mut s = Scene::new();
    s.command(200);
    // 由桌面环境另行启动的（Linux）
    s.add(201, Some(200), "viewer", |process| process.application = Read::Value("app-viewer-201.scope".into()));
    s.add(202, Some(201), "bash", |process| process.info.group = Some(202));
    s.add(203, Some(200), "node", |process| process.application = Read::Value("snap.node.node-1f.scope".into()));
    s.add(204, Some(200), "gimp", |process| process.application = Read::Value("snap.gimp.gimp-2f.scope".into()));
    // 凭名称识别的
    for (pid, name) in [(210, "WindowsTerminal"), (220, "Code.exe"), (230, "explorer.exe"), (240, "gnome-terminal-"), (250, "chrome"), (260, "tmux: server")] {
        s.add(pid, Some(200), name, |process| (process.arguments, process.environment) = (words(name), marks("s")));
        s.add(pid + 1, Some(pid), "bash", |process| (process.info.group, process.environment) = (Some(pid as i32 + 1), marks("s")));
        s.add(pid + 2, Some(pid + 1), "python3", |process| (process.info.group, process.environment) = (Some(pid as i32 + 1), marks("s")));
    }
    assert_eq!(s.commands(), [(100, false), (200, true), (203, true)]);
    s.remove(203);
    // 脱离该应用后同样不归入会话
    for pid in [210, 211, 220, 221, 230, 231, 240, 241, 250, 251, 260, 261] {
        s.remove(pid);
    }
    assert_eq!(s.commands(), [(100, false), (200, true)]);
    assert!(s.members(&[root(100, "s")], 0).is_empty());

    // 由测试工具驱动的浏览器属于命令，连同其各个下级进程
    s.add(270, Some(200), "chrome", |process| process.arguments = words("/opt/chrome --headless=new --user-data-dir=/tmp/x"));
    s.add(271, Some(270), "chrome", |process| process.arguments = words("/opt/chrome --type=renderer"));
    assert_eq!(s.commands(), [(100, false), (200, true), (270, true), (271, true)]);
    // 自行更名的，看可执行文件；以 exec 换成其他程序的，重新判断
    s.add(280, Some(200), "GeckoMain", |process| process.executable = Read::Value("/usr/lib/firefox/firefox-bin".into()));
    s.add(290, Some(200), "sh", |process| process.executable = Read::Value("/usr/bin/dash".into()));
    assert_eq!(s.commands()[4..], [(290, true)]);
    s.change(290, |process| (process.info.name, process.executable) = ("electron".into(), Read::Value("/opt/Cursor/cursor".into())));
    assert_eq!(s.commands()[3..], [(271, true)]);
}

/// 由命令打开、供用户使用的图形应用：其中可能有未保存的内容，只计入、不干预，连同其下级；窗口出现之后、隐藏之后都是如此
#[test]
fn windows_are_not_commands() {
    let mut s = Scene::new();
    s.command(200);
    s.add(201, Some(200), "blender", |process| process.environment = marks("s"));
    s.add(202, Some(201), "python3", |process| process.environment = marks("s"));
    s.add(203, Some(200), "node", |_| {});
    assert_eq!(s.commands(), [(100, false), (200, true), (201, true), (202, true), (203, true)], "窗口尚未出现");
    s.change(201, |process| process.windowed = true);
    let expected = [(100, false), (200, true), (201, false), (202, false), (203, true)];
    assert_eq!(s.commands(), expected);
    s.change(201, |process| process.windowed = false);
    assert_eq!(s.commands(), expected, "窗口隐藏之后");
    // 命令退出、应用也退出之后，其下级仍不算
    s.remove(200);
    assert_eq!(s.commands(), [(100, false), (201, false), (202, false), (203, true)]);
    s.remove(201);
    assert_eq!(s.commands(), [(100, false), (202, false), (203, true)]);
    // 首次采样时命令已经退出，只有环境变量中的标记
    s.add(210, None, "gimp", |process| (process.environment, process.info.group, process.windowed) = (marks("s"), Some(210), true));
    assert_eq!(s.fresh().commands(), [(100, false), (202, true), (210, false)]);

    // 会话所在的终端也有窗口，不影响其中的命令；由测试工具驱动的浏览器仍为命令
    let mut s = Scene::new();
    for pid in [11, 12, 100] {
        s.change(pid, |process| process.windowed = true);
    }
    s.command(200);
    s.add(270, Some(200), "chrome", |process| (process.arguments, process.windowed) = (words("/opt/chrome --remote-debugging-pipe"), true));
    s.add(271, Some(270), "chrome", |process| process.arguments = words("/opt/chrome --type=renderer"));
    assert_eq!(s.commands(), [(100, false), (200, true), (270, true), (271, true)]);
    // 无从得知时一律视为有窗口
    s.add(280, Some(200), "node", |_| {});
    *s.machine.knows_windows.lock().unwrap() = false;
    assert_eq!(s.commands()[1..], [(200, false), (270, false), (271, false), (280, false)]);
}

/// 在应用之中启动的会话：其命令与会话属于同一应用
#[test]
fn sessions_inside_applications() {
    let scope = |name: &str| Read::Value(format!("app-{name}.scope"));
    let mut s = Scene::new();
    for pid in [11, 12, 100] {
        s.change(pid, |process| process.application = scope("term-1"));
    }
    s.add(200, None, "node", |process| (process.application, process.environment, process.info.group) = (scope("term-1"), marks("s"), Some(200)));
    s.add(201, None, "node", |process| (process.application, process.environment, process.info.group) = (scope("term-2"), marks("s"), Some(201)));
    s.add(202, None, "node", |process| (process.application, process.environment, process.info.group) = (Read::Denied, marks("s"), Some(202)));
    assert_eq!(s.commands(), [(100, false), (200, true), (202, false)], "同一应用的照常归入；另一应用的不归入；无从得知的不干预");
    // 编辑器中的会话：编辑器自身是会话的上级，其中的会话与命令不受影响
    let mut s = Scene::new();
    s.change(11, |process| process.info.name = "code".into());
    s.command(200);
    s.add(300, Some(11), "node", |process| process.environment = marks("s"));
    assert_eq!(s.commands(), [(100, false), (200, true)]);
}

/// 由在会话之中的进程接管的孤儿（Linux 的 subreaper）仍属于会话；由系统接管的与新的上级无关
#[test]
fn adopted_processes() {
    let mut s = Scene::new();
    s.command(200);
    s.add(50, None, "systemd", |_| {});
    s.add(201, Some(200), "node", |process| process.info.orphaned = true);
    s.add(202, Some(50), "node", |process| (process.info.orphaned, process.info.group) = (true, Some(202)));
    s.add(203, Some(50), "node", |process| (process.info.orphaned, process.info.group, process.environment) = (true, Some(203), marks("s")));
    assert_eq!(s.commands(), [(100, false), (200, true), (201, true), (203, true)]);
}

#[test]
fn usage_between_samples() {
    let mut s = Scene::new();
    s.command(200);
    s.add(201, Some(200), "busy", |process| {
        (process.info.cpu, process.info.cpu_total) = (5_000_000_000, 5_000_000_000);
        (process.info.memory, process.info.committed, process.gpu) = (GB, 2 * GB, 40.0);
    });
    let first = s.sample(&[root(100, "s")]).remove(&key(100)).unwrap();
    assert_eq!((first.cpu, first.memory, first.committed), (0.0, GB, 2 * GB), "首次采样只有内存");
    let advance = |s: &Scene, pid: u32, own: u64, total: u64| s.change(pid, |process| (process.info.cpu, process.info.cpu_total) = (process.info.cpu + own * 1_000_000, process.info.cpu_total + total * 1_000_000));
    advance(&s, 201, 950, 950);
    // 由短命子进程完成工作的脚本：自身几乎不占用，时间计入已回收的子进程
    advance(&s, 200, 10, 1510);
    let second = s.sample(&[root(100, "s")]).remove(&key(100)).unwrap();
    let of = |group: &Group, pid: u32| group.processes.iter().find(|process| process.key.pid == pid).unwrap().clone();
    let near = |a: f64, b: f64| (a - b).abs() < 0.01;
    assert!(near(of(&second, 201).cpu, 95.0) && near(of(&second, 200).cpu, 1.0) && near(of(&second, 200).activity, 151.0));
    assert!(near(second.cpu, 246.0), "两次采样之间已结束的进程也计入整组：{}", second.cpu);
    assert_eq!((second.gpu, second.processes[0].key.pid), (Some(40.0), 201), "占用多的在前");

    // 此前没有归入会话的，不把以往的累计算作这一次的占用
    s.add(300, None, "late", |process| (process.info.cpu, process.info.cpu_total) = (9_000_000_000, 9_000_000_000));
    s.sample(&[root(100, "s")]);
    s.change(300, |process| (process.environment, process.info.group) = (marks("s"), Some(300)));
    s.sampler.memory.origins.clear();
    advance(&s, 300, 20, 20);
    let third = s.sample(&[root(100, "s")]).remove(&key(100)).unwrap();
    assert!(near(of(&third, 300).cpu, 2.0) && near(third.cpu, 2.0), "{}", third.cpu);

    // 无法取得 GPU 的电脑
    *s.machine.knows_gpu.lock().unwrap() = false;
    let fourth = s.sample(&[root(100, "s")]).remove(&key(100)).unwrap();
    assert!(fourth.gpu.is_none() && fourth.processes.iter().all(|process| process.gpu.is_none()));
    // 中断后重新开始
    s.sampler.reset();
    advance(&s, 201, 950, 950);
    assert_eq!(s.sample(&[root(100, "s")])[&key(100)].cpu, 0.0);
}

/// Windows 上，由短命子进程完成工作的脚本不算闲置
#[test]
fn launching_counts_as_work() {
    let mut s = Scene::new();
    s.command(200);
    s.sample(&[root(100, "s")]);
    let activity = |s: &mut Scene, group: Option<i32>, pid: u32| {
        s.add(pid, Some(200), "sleep", |process| process.info.group = group);
        s.sample(&[root(100, "s")])[&key(100)].processes.iter().find(|process| process.key == key(200)).unwrap().activity
    };
    assert_eq!((activity(&mut s, None, 210), activity(&mut s, Some(200), 211)), (1.0, 0.0));
    s.change(210, |_| {});
    assert_eq!(activity(&mut s, Some(200), 212), 0.0, "只计新启动的");
}

#[test]
fn listeners() {
    let mut s = Scene::new();
    s.command(200);
    s.add(201, Some(200), "server", |_| {});
    let listening = |s: &mut Scene| s.sample(&[root(100, "s")])[&key(100)].processes.iter().filter(|process| process.listening).map(|process| process.key.pid).collect::<HashSet<_>>();
    assert!(listening(&mut s).is_empty());
    s.change(201, |process| process.listening = true);
    s.change(100, |process| process.listening = true);
    *s.machine.uptime.lock().unwrap() += Duration::from_secs(5);
    assert_eq!(listening(&mut s), HashSet::from([201]), "稍后才开始监听端口的服务也能识别");
    s.add(202, Some(200), "other", |process| process.listening = true);
    assert_eq!(listening(&mut s), HashSet::from([201, 202]), "新启动的随即查询");
    // 无从得知时一律视为正在监听
    *s.machine.knows_listening.lock().unwrap() = false;
    *s.machine.uptime.lock().unwrap() += Duration::from_secs(5);
    assert_eq!(listening(&mut s), HashSet::from([200, 201, 202]));
    let processes: Arc<dyn Processes> = s.machine.clone();
    assert!(listens(&processes, &[key(200)]));
    *s.machine.knows_listening.lock().unwrap() = true;
    assert!(!listens(&processes, &[key(200)]) && listens(&processes, &[key(200), key(201)]));
}

/// 上级关系成环或极深时不出错
#[test]
fn odd_trees() {
    let mut s = Scene::new();
    s.add(900, Some(901), "a", |_| {});
    s.add(901, Some(900), "b", |_| {});
    s.command(1000);
    for pid in 1001..6000 {
        s.add(pid, Some(pid - 1), "deep", |_| {});
    }
    let members = s.commands();
    assert!(members.len() == 5001 && members.contains(&(5999, true)));
}

#[test]
fn names() {
    assert_eq!((plain("Code.EXE").as_str(), plain(r"C:\a\b.exe").as_str(), plain("/usr/bin/zsh").as_str()), ("code", "b", "zsh"));
    assert!(is_multiplexer("tmux") && is_multiplexer("tmux: server") && !is_multiplexer("tmuxinator") && is_multiplexer("screen"));
    assert!(listed(&APPLICATIONS, "gnome-terminal-") && listed(&BROWSERS, "chromium-browse") && !listed(&APPLICATIONS, "codec") && !listed(&APPLICATIONS, "cod"));
    assert!(APPLICATIONS.iter().chain(&BROWSERS).all(|name| *name == name.to_lowercase()));
}
