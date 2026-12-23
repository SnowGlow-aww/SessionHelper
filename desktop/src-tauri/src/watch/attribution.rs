//! 把进程归入会话，并得出各进程的占用。规则见 DESIGN.md 第 8.1 节，移植自原版 `Live/ProcessUsage.swift`。
//!
//! 归属依次为：会话进程的下级；此前记住的归属；命令的进程会话号（仅 Linux）；环境变量中的会话标识。所属会话已关闭的，归入另一组。
//! 环境变量含有敏感信息，只取所需的几项，只留下会话标识。
//!
//! 干预只针对“命令”，因此拿不准的一律往不干预的方向判断：无从读取环境变量的、独立启动的应用、终端与编辑器及其中的进程，都不算命令。
//! 命令也会以 `start`、`xdg-open` 打开图形应用，其中可能有尚未保存的内容，因此显示过窗口的及其下级同样只计入、不干预。

use crate::contract::{Millis, ProcessKey};
use crate::sys::{Processes, ProcessInfo, Read, System};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// 已关闭的会话所遗留的进程，以它代替会话进程。0 号进程不属于任何用户
pub const ENDED: ProcessKey = ProcessKey { pid: 0, started: 0 };

/// 一个会话进程
#[derive(Clone, Debug, PartialEq)]
pub struct Root {
    pub key: ProcessKey,
    pub session: String,
    /// 能够区分命令与 MCP 服务。目前只有 Claude Code 可以；其他工具的进程一律不视为命令，因而不会自动干预
    pub has_commands: bool,
}

/// 一个进程在采样间隔内的占用
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub key: ProcessKey,
    pub name: String,
    pub parent: Option<u32>,
    /// 百分比，以一个核心为 100
    pub cpu: f64,
    /// 自身与已回收的子进程合计的 CPU；由大量短命子进程完成工作的脚本，自身几乎不占用 CPU。
    /// Windows 上没有后者：两次采样之间启动过下级的至少为 1
    pub activity: f64,
    pub memory: u64,
    pub committed: u64,
    /// 取不到时为 `None`
    pub gpu: Option<f64>,
    /// 会话为执行命令而启动的进程。会话进程自身、MCP 服务等为假，不可干预
    pub is_command: bool,
    /// 父进程已退出、由系统接管
    pub orphaned: bool,
    /// 正在监听 TCP 端口：多为有意保持运行的本地服务。无从得知时一律视为正在监听
    pub listening: bool,
    pub paused: bool,
    /// 采样间隔内写入过内容；无从得知时视为写入过
    pub wrote: bool,
}

/// 一个会话进程及其启动的全部进程。cpu 含两次采样之间已结束的进程
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub cpu: f64,
    pub memory: u64,
    pub committed: u64,
    pub gpu: Option<f64>,
    /// 占用多的在前
    pub processes: Vec<Usage>,
}

const SESSION: &str = "CLAUDE_CODE_SESSION_ID";
const CHILD: &str = "CLAUDE_CODE_CHILD_SESSION";
const CLAUDE: &str = "CLAUDE_PID";

/// 钩子也带有命令的标记，但很短：仅凭标记认定的，须已运行这么久
const SETTLED: Millis = 3000;
/// 是否正在监听端口，沿用这么久。执行之前另行核对，不以此为准
const LISTENING: Duration = Duration::from_secs(5);

/// 终端复用器承载用户自己的窗口。Linux 上其服务进程自称“tmux: server”
const MULTIPLEXERS: [&str; 3] = ["tmux", "screen", "zellij"];

/// 由用户继续使用的应用：终端、编辑器、文件管理器与桌面。由会话打开的同样带有会话的环境变量，因此凭名称排除，连同其中的进程。
/// Linux 上由桌面环境启动的另可凭 `app-*.scope` 识别，直接启动的（如 i3、sway 中）只能凭名称；Windows 上没有别的依据。
/// 名称为小写，以 [`listed`] 比较。
const APPLICATIONS: [&str; 85] = [
    // 终端
    "windowsterminal", "wt", "openconsole", "conemu", "conemu64", "conemuc", "conemuc64", "mintty", "gnome-terminal", "gnome-terminal-server", "kgx", "gnome-console", "ptyxis", "ptyxis-agent",
    "konsole", "yakuake", "xterm", "uxterm", "alacritty", "kitty", "wezterm", "wezterm-gui", "wezterm-mux-server", "foot", "footclient", "tilix", "terminator", "xfce4-terminal", "mate-terminal", "lxterminal",
    "qterminal", "terminology", "urxvt", "urxvtd", "rxvt", "ghostty", "rio", "warp", "warp-terminal", "hyper", "tabby", "guake", "blackbox", "deepin-terminal",
    // 编辑器
    "code", "code-insiders", "code - insiders", "codium", "vscodium", "cursor", "windsurf", "zed", "zed-editor", "sublime_text", "devenv", "fleet", "studio64",
    "idea", "idea64", "pycharm", "pycharm64", "webstorm", "webstorm64", "phpstorm", "phpstorm64", "goland", "goland64", "clion", "clion64", "rider", "rider64", "rustrover", "rustrover64", "datagrip", "datagrip64",
    // 文件管理器与桌面
    "explorer", "nautilus", "dolphin", "nemo", "thunar", "pcmanfm", "gnome-shell", "plasmashell", "obsidian", "steam",
];

/// 浏览器：由会话打开网页时，可能是用户自己的窗口。由测试工具驱动的除外，见 [`automated`]
const BROWSERS: [&str; 20] = [
    "chrome", "google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "msedge", "microsoft-edge", "microsoft-edge-stable", "firefox", "firefox-bin", "firefox-esr", "librewolf", "zen", "zen-bin", "brave",
    "brave-browser", "opera", "vivaldi", "vivaldi-bin", "iexplore",
];

/// Snap 使其中的命令行工具每次执行也各有自己的单元（`snap.node.node-….scope`），这些由命令执行时不算独立的应用
const SNAPS: [&str; 15] = ["node", "go", "docker", "rustup", "ruby", "dotnet", "dotnet-sdk", "deno", "gradle", "kotlin", "cmake", "php", "julia", "swift", "bun"];

/// 从环境变量得知的来源
#[derive(Clone, Debug, Default)]
struct Origin {
    session: Option<String>,
    /// 带有命令才有的标记；MCP 服务没有
    is_command: bool,
    /// 执行该命令的 claude 进程
    claude: Option<u32>,
}

struct Past {
    session: String,
    is_command: bool,
    /// 会话进程自身
    is_root: bool,
    /// 当时所属的会话进程。会话标识可能更换，以进程为准
    root: Option<ProcessKey>,
}

/// 一条命令所在的进程会话。只要还有成员，其编号就不会另作他用；见过的成员都已退出的，则须另看环境变量
struct Shell {
    session: String,
    members: HashSet<ProcessKey>,
    /// 上次见过的成员仍在其中，确是同一个
    certain: bool,
}

/// 逐次记住的内容。Git Bash 的 exec 会换用新进程、断开父子关系，父进程也可能先退出，因此归属不能每次从头推断
#[derive(Default)]
struct Memory {
    origins: HashMap<ProcessKey, Origin>,
    shells: HashMap<ProcessKey, bool>,
    remembered: HashMap<ProcessKey, Past>,
    /// 命令的进程会话号 → 会话
    shell_groups: HashMap<i32, Shell>,
    /// 曾在其他应用之下的进程，及其进程会话号。脱离该应用后同样不归入会话
    outsiders: HashSet<ProcessKey>,
    outside_groups: HashSet<i32>,
    /// 各进程所属的、独立启动的应用。刚启动时桌面环境可能尚未登记，因此起初须再次核对
    applications: HashMap<ProcessKey, Application>,
    /// 是否为 claude 进程自身
    agents: HashMap<ProcessKey, bool>,
    /// 可执行文件的名称，与当时的进程名：以 exec 换成其他程序后须重新读取
    programs: HashMap<ProcessKey, (String, String)>,
    /// 显示过窗口的命令及其下级。窗口此后隐藏的，仍不算命令
    windowed: HashSet<ProcessKey>,
}

#[derive(Clone, Debug, PartialEq)]
enum Application {
    None,
    Some(String),
    Denied,
}

/// 进程的去处
#[derive(Clone, Copy, Debug, PartialEq)]
enum Owner {
    Root(ProcessKey),
    /// 与会话无关
    None,
    /// 来源不明，或确定属于其他应用；其下级同样如此
    Blocked,
}

/// 相邻两次采样之差得出 CPU，因此首次只有内存
pub struct Sampler {
    system: System,
    memory: Memory,
    /// 上次各进程的累计 CPU：自身，与另含已回收子进程的
    previous: HashMap<ProcessKey, (u64, u64, u64)>,
    /// 上次各组的累计，与其中的进程
    groups: HashMap<ProcessKey, (u64, HashSet<ProcessKey>)>,
    time: Option<Duration>,
    /// 正在监听端口的进程、查询时已有的命令，与查询的时间
    listeners: Option<(Duration, Option<HashSet<u32>>, HashSet<ProcessKey>)>,
}

impl Sampler {
    pub fn new(system: &System) -> Self {
        Sampler { system: system.clone(), memory: Memory::default(), previous: HashMap::new(), groups: HashMap::new(), time: None, listeners: None }
    }

    /// 清除上次采样，用于中断后重新开始；归属仍然记得
    pub fn reset(&mut self) {
        self.previous.clear();
        self.groups.clear();
        (self.time, self.listeners) = (None, None);
    }

    /// 键为会话进程；[`ENDED`] 为已关闭的会话所遗留的进程
    pub fn sample(&mut self, roots: &[Root]) -> HashMap<ProcessKey, Group> {
        let now = self.system.host.uptime();
        let list = self.system.processes.list();
        let gpu = self.system.processes.gpu();
        let elapsed = self.time.and_then(|time| now.checked_sub(time)).map(|time| time.as_nanos() as f64).filter(|time| *time > 0.0);
        let all: HashMap<u32, &ProcessInfo> = list.iter().map(|info| (info.key.pid, info)).collect();
        let (owner, commands) = classify(&*self.system.processes, &all, roots, &mut self.memory, crate::demo::now());
        let listening = self.listening(now, &commands);
        // Windows 不把已结束子进程的时间计入上级，因此另以有无新启动的下级判断脚本是否仍在工作
        let launching: HashSet<u32> = list.iter().filter(|info| info.group.is_none() && elapsed.is_some() && !self.previous.contains_key(&info.key)).filter_map(|info| info.parent).collect();

        let share = |before: u64, current: u64| elapsed.map_or(0.0, |elapsed| current.saturating_sub(before) as f64 / elapsed * 100.0);
        let mut groups: HashMap<ProcessKey, Group> = HashMap::new();
        let mut totals: HashMap<ProcessKey, (u64, HashSet<ProcessKey>)> = HashMap::new();
        for info in &list {
            let Some(root) = owner.get(&info.key) else { continue };
            // 上次已在运行而当时没有归入会话的，以上次的累计为起点；新启动的从零算起
            let (own, total, before) = self.previous.get(&info.key).copied().unwrap_or((0, 0, 0));
            let is_command = commands.contains(&info.key);
            let known = totals.entry(*root).or_default();
            known.0 += info.cpu_total;
            known.1.insert(info.key);
            groups.entry(*root).or_default().processes.push(Usage {
                key: info.key,
                name: info.name.clone(),
                parent: info.parent,
                cpu: share(own, info.cpu),
                activity: share(total, info.cpu_total).max(if launching.contains(&info.key.pid) { 1.0 } else { 0.0 }),
                memory: info.memory,
                committed: info.committed,
                gpu: gpu.as_ref().map(|gpu| gpu.get(&info.key.pid).copied().unwrap_or(0.0)),
                is_command,
                orphaned: info.orphaned,
                listening: is_command && listening.as_ref().is_none_or(|listening| listening.contains(&info.key.pid)),
                paused: info.paused,
                wrote: info.written.is_none_or(|written| written > before),
            });
        }
        for (root, group) in &mut groups {
            group.memory = group.processes.iter().map(|process| process.memory).sum();
            group.committed = group.processes.iter().map(|process| process.committed).sum();
            group.gpu = gpu.as_ref().map(|_| group.processes.iter().filter_map(|process| process.gpu).sum());
            group.processes.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)).then(b.key.cmp(&a.key)));
            // 编译一类任务由大量短命进程组成，两次采样之间就已结束。它们的时间会计入回收它们的父进程，
            // 因此整组“自身加已回收”的增量更完整；与逐个进程的增量取较大者
            let whole = self.groups.get(root).map_or(0.0, |(before, members)| {
                let joined: u64 = group.processes.iter().filter(|process| !members.contains(&process.key)).filter_map(|process| self.previous.get(&process.key)).map(|(_, total, _)| *total).sum();
                share(before + joined, totals[root].0)
            });
            group.cpu = whole.max(group.processes.iter().map(|process| process.cpu).sum());
        }
        self.previous = list.iter().map(|info| (info.key, (info.cpu, info.cpu_total, info.written.unwrap_or(0)))).collect();
        self.groups = totals;
        self.time = Some(now);
        groups
    }

    /// 一次查询取得全部。沿用一段时间；其间新启动的命令没有查过，须重新查询
    fn listening(&mut self, now: Duration, commands: &HashSet<ProcessKey>) -> Option<HashSet<u32>> {
        if commands.is_empty() {
            return Some(HashSet::new());
        }
        if let Some((at, found, checked)) = &self.listeners {
            if now.saturating_sub(*at) < LISTENING && commands.is_subset(checked) {
                return found.clone();
            }
        }
        let found = self.system.processes.listening();
        self.listeners = Some((now, found.clone(), commands.clone()));
        found
    }
}

/// 去掉路径与 .exe，换为小写。各系统的路径写法都接受
fn plain(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name).to_lowercase();
    name.strip_suffix(".exe").map(String::from).unwrap_or(name)
}

fn is_multiplexer(name: &str) -> bool {
    let name = plain(name);
    MULTIPLEXERS.iter().any(|known| name == *known || name.strip_prefix(known).is_some_and(|rest| rest.starts_with([':', ' '])))
}

/// Linux 有时只给出名称的前 15 个字节
fn listed(names: &[&str], name: &str) -> bool {
    names.iter().any(|known| *known == name || name.len() == 15 && known.starts_with(name))
}

/// 由测试工具驱动的浏览器，可以归入会话
fn automated(arguments: &[String]) -> bool {
    const MARKS: [&str; 7] = ["--headless", "--remote-debugging-p", "--enable-automation", "--test-type", "-juggler", "-marionette", "--marionette"];
    arguments.iter().any(|argument| MARKS.iter().any(|mark| argument.starts_with(mark)))
}

/// 各进程所属的会话进程，以及其中属于命令的进程
fn classify(processes: &dyn Processes, all: &HashMap<u32, &ProcessInfo>, roots: &[Root], memory: &mut Memory, now: Millis) -> (HashMap<ProcessKey, ProcessKey>, HashSet<ProcessKey>) {
    // 会话进程已退出、进程号又被他人使用的，不能当作会话进程
    let live = || roots.iter().filter(|root| all.get(&root.key.pid).is_some_and(|info| info.key == root.key));
    let (mut by_pid, mut by_session) = (HashMap::new(), HashMap::new());
    for root in live() {
        by_pid.entry(root.key.pid).or_insert(root);
        by_session.entry(root.session.as_str()).or_insert(root.key);
    }
    let root_groups: HashSet<i32> = live().filter_map(|root| all[&root.key.pid].group).collect();
    // 会话进程的上级：终端、桌面版等。由另一个会话的命令启动的，上级仍是那个会话的命令
    let mut hosts: HashSet<u32> = HashSet::new();
    for root in live() {
        let (mut chain, mut next) = (vec![], all[&root.key.pid].parent);
        while let Some(pid) = next.filter(|pid| !by_pid.contains_key(pid) && !chain.contains(pid)) {
            chain.push(pid);
            next = all.get(&pid).and_then(|info| info.parent);
        }
        if next.is_none_or(|pid| !by_pid.contains_key(&pid)) {
            hosts.extend(chain);
        }
    }
    memory.shell_groups.retain(|group, shell| {
        shell.certain = shell.members.iter().any(|key| all.get(&key.pid).is_some_and(|info| info.key == *key && info.group == Some(*group)));
        // 首个进程换了一个，编号已属于他人
        shell.certain || u32::try_from(*group).ok().and_then(|leader| all.get(&leader)).is_none_or(|leader| shell.members.contains(&leader.key))
    });

    let mut pass = Pass { processes, all, by_pid, by_session, root_groups, hosts, windows: processes.windowed(), memory, now, known: HashMap::new(), commands: HashSet::new(), used: HashSet::new(), outside: HashSet::new(), outside_now: HashSet::new() };
    // 上级与进程会话的首个进程先启动，因此按启动的先后
    let mut order: Vec<&ProcessInfo> = all.values().copied().collect();
    order.sort_by_key(|info| (info.key.started, info.key.pid));
    for info in &order {
        pass.find(info.key.pid);
    }
    let Pass { by_pid, root_groups, hosts, memory, known, mut commands, used, outside, outside_now, .. } = pass;

    let mut result: HashMap<ProcessKey, ProcessKey> = HashMap::new();
    for info in &order {
        if let Some(Owner::Root(root)) = known.get(&info.key.pid) {
            result.insert(info.key, *root);
        }
    }
    let alive = |key: &ProcessKey| all.get(&key.pid).is_some_and(|info| info.key == *key);
    memory.origins.retain(|key, _| used.contains(key));
    memory.shells.retain(|key, _| alive(key));
    memory.applications.retain(|key, _| alive(key));
    memory.agents.retain(|key, _| alive(key));
    memory.programs.retain(|key, _| alive(key));
    memory.windowed.retain(|key| alive(key));
    let mut members: HashMap<i32, HashSet<ProcessKey>> = HashMap::new();
    for info in &order {
        if let Some(group) = info.group {
            members.entry(group).or_default().insert(info.key);
        }
    }
    memory.shell_groups.retain(|group, shell| {
        // 不能确定是同一个的，只记住已认定的成员
        shell.members = members.get(group).into_iter().flatten().filter(|key| shell.certain || result.contains_key(key)).copied().collect();
        !shell.members.is_empty()
    });
    memory.outsiders = outside;
    // 会话进程自身所在的进程会话号不能算作外部：在终端里启动的会话与其终端标签页共用同一个
    memory.outside_groups.retain(|group| members.contains_key(group));
    memory.outside_groups.extend(outside_now);
    memory.outside_groups.retain(|group| !root_groups.contains(group) && !memory.shell_groups.contains_key(group));

    // 会话记录暂时缺失时，其进程这一次没有归属，但仍须记得
    memory.remembered.retain(|key, _| alive(key));
    for (key, root) in &result {
        let earlier = memory.remembered.get(key);
        let session = by_pid.get(&root.pid).map(|root| root.session.clone()).or_else(|| earlier.map(|past| past.session.clone()));
        let session = session.or_else(|| all[&key.pid].group.and_then(|group| memory.shell_groups.get(&group)).map(|shell| shell.session.clone()));
        let Some(session) = session.or_else(|| memory.origins.get(key)?.session.clone()) else { continue };
        let owner = if *root == ENDED { earlier.and_then(|past| past.root) } else { Some(*root) };
        memory.remembered.insert(*key, Past { session, is_command: commands.contains(&key.pid), is_root: key == root, root: owner });
    }
    // 脱离了命令而仍承载着某个会话的进程，只计入、不干预：结束它会连带其中的会话；它等待该会话时看上去也是闲置的
    commands.retain(|pid| !hosts.contains(pid));
    let commands = commands.into_iter().filter_map(|pid| all.get(&pid).map(|info| info.key)).filter(|key| result.contains_key(key)).collect();
    (result, commands)
}

struct Pass<'a> {
    processes: &'a dyn Processes,
    all: &'a HashMap<u32, &'a ProcessInfo>,
    by_pid: HashMap<u32, &'a Root>,
    by_session: HashMap<&'a str, ProcessKey>,
    root_groups: HashSet<i32>,
    hosts: HashSet<u32>,
    /// 正在显示窗口的；无从得知时为 `None`
    windows: Option<HashSet<u32>>,
    memory: &'a mut Memory,
    now: Millis,
    known: HashMap<u32, Owner>,
    commands: HashSet<u32>,
    used: HashSet<ProcessKey>,
    outside: HashSet<ProcessKey>,
    outside_now: HashSet<i32>,
}

impl Pass<'_> {
    /// 先得出各级上级的归属
    fn find(&mut self, pid: u32) {
        let mut chain = vec![];
        let mut next = Some(pid);
        while let Some(pid) = next.filter(|pid| !self.known.contains_key(pid)) {
            // 上级关系成环时，以此为准
            self.known.insert(pid, Owner::Blocked);
            chain.push(pid);
            next = if self.by_pid.contains_key(&pid) { None } else { self.all.get(&pid).and_then(|info| info.parent) };
        }
        for pid in chain.into_iter().rev() {
            let owner = self.resolve(pid);
            self.known.insert(pid, owner);
        }
    }

    fn resolve(&mut self, pid: u32) -> Owner {
        if let Some(root) = self.by_pid.get(&pid) {
            return Owner::Root(root.key);
        }
        // 上级属于其他用户，来源不明
        let Some(info) = self.all.get(&pid).copied() else { return Owner::Blocked };
        let parent = info.parent.map_or(Owner::None, |parent| self.known.get(&parent).copied().unwrap_or(Owner::Blocked));
        // 上级退出后由系统接管的，与新的上级无关；接管者本就在会话之中的除外
        let parent = if info.orphaned && !matches!(parent, Owner::Root(_)) { Owner::None } else { parent };
        let is_host = self.hosts.contains(&pid);
        let (answer, is_command) = self.judge(info, parent, is_host);
        // 有可能干预的，须确认能够读到其环境变量，且没有窗口
        if is_command && matches!(answer, Owner::Root(_)) && !self.is_windowed(info) && !self.denied(info) {
            self.commands.insert(pid);
        }
        if answer == Owner::Blocked && !is_host && !self.memory.remembered.contains_key(&info.key) {
            match info.group {
                Some(group) if group > 1 && !self.memory.shell_groups.contains_key(&group) => {
                    self.outside.insert(info.key);
                    self.outside_now.insert(group);
                }
                Some(_) => {}
                None => {
                    self.outside.insert(info.key);
                }
            }
        }
        answer
    }

    fn judge(&mut self, info: &ProcessInfo, parent: Owner, is_host: bool) -> (Owner, bool) {
        let (pid, key) = (info.key.pid, info.key);
        if is_multiplexer(&info.name) || self.is_application(info, parent) {
            return (Owner::Blocked, false);
        }
        if let Owner::Root(root) = parent {
            if self.is_apart(info, Some(root)) {
                return (Owner::Blocked, false);
            }
            let above = info.parent.unwrap_or_default();
            let (listed, within) = (self.by_pid.get(&above).copied(), self.by_pid.get(&root.pid).copied());
            let mut is_command = false;
            if listed.map_or_else(|| self.is_claude(above), |root| root.has_commands) {
                is_command = self.is_shell(info);
                if let (true, Some(within), Some(group)) = (is_command, within, info.group.filter(|group| *group == pid as i32)) {
                    self.remember_group(group, &within.session, key);
                }
            } else if listed.is_none() {
                is_command = self.commands.contains(&above) || self.memory.remembered.get(&key).is_some_and(|past| past.is_command);
            }
            if within.is_some_and(|root| !root.has_commands) || self.is_claude(pid) {
                is_command = false;
            }
            return (parent, is_command);
        }

        let detached = info.orphaned || info.parent.is_none();
        let owner = |session: &str, root: Option<ProcessKey>, was_root: bool| -> Option<ProcessKey> {
            let found = self.by_session.get(session).copied();
            let found = found.or_else(|| root.filter(|root| self.by_pid.get(&root.pid).is_some_and(|known| known.key == *root)));
            found.or_else(|| (detached && !was_root).then_some(ENDED))
        };
        let past = self.memory.remembered.get(&key);
        let was_root = past.is_some_and(|past| past.is_root);
        if let Some((past, found)) = past.and_then(|past| Some((past, owner(&past.session, past.root, was_root)?))) {
            return (Owner::Root(found), past.is_command);
        }
        let shell = info.group.and_then(|group| self.memory.shell_groups.get(&group)).and_then(|shell| Some((owner(&shell.session, None, was_root)?, shell.certain)));
        if let Some((found, certain)) = shell {
            // 能够读到环境变量而其中没有会话标识的，不是该命令留下的
            if certain || self.is_marked(info) {
                return (Owner::Root(found), true);
            }
        }
        if parent == Owner::Blocked || (detached && info.group.is_some_and(|group| group <= 1)) || self.memory.outsiders.contains(&key) || info.group.is_some_and(|group| self.memory.outside_groups.contains(&group)) {
            return (Owner::Blocked, false);
        }

        let origin = self.origin(info).unwrap_or_default();
        let Some(session) = origin.session.clone() else { return (if is_host { Owner::Blocked } else { Owner::None }, false) };
        // 会话标识可能已更换，此时以执行命令的 claude 进程为准
        let root = self.by_session.get(session.as_str()).copied().or_else(|| {
            let claude = origin.claude.filter(|_| origin.is_command)?;
            self.by_pid.get(&claude).map(|root| root.key).filter(|root| root.started <= key.started)
        });
        // 会话打开的应用（例如终端）里由用户运行的程序，同样继承了会话的环境变量，但与会话无关。
        // 在终端中启动的会话，其命令与会话进程属于同一应用，不在此列
        if self.is_apart(info, root) || (is_host && !origin.is_command) {
            return (Owner::Blocked, false);
        }
        let detached = info.orphaned || info.parent.is_none();
        let Some(found) = root.or_else(|| (detached && !was_root).then_some(ENDED)) else { return (Owner::None, false) };
        let is_command = origin.is_command && self.has_settled(info);
        // 同一命令中环境变量不可读取的程序，此后可凭进程会话号识别
        if let (true, Some(group)) = (is_command, info.group.filter(|group| *group > 1 && !self.root_groups.contains(group))) {
            self.remember_group(group, &session, key);
        }
        (Owner::Root(found), is_command)
    }

    fn remember_group(&mut self, group: i32, session: &str, member: ProcessKey) {
        let shell = self.memory.shell_groups.entry(group).or_insert_with(|| Shell { session: session.into(), members: HashSet::new(), certain: true });
        (shell.session, shell.certain) = (session.into(), true);
        shell.members.insert(member);
    }

    fn has_settled(&self, info: &ProcessInfo) -> bool {
        self.now - info.started_at >= SETTLED
    }

    /// 环境变量中有会话标识，或没有环境变量可看
    fn is_marked(&self, info: &ProcessInfo) -> bool {
        match self.processes.environment(info.key, &[SESSION]) {
            Read::Value(values) => values.contains_key(SESSION),
            Read::Missing => true,
            Read::Denied => false,
        }
    }

    /// 读不到时为 `None`，下次再试
    fn origin(&mut self, info: &ProcessInfo) -> Option<Origin> {
        self.used.insert(info.key);
        if let Some(known) = self.memory.origins.get(&info.key) {
            return Some(known.clone());
        }
        let origin = match self.processes.environment(info.key, &[SESSION, CHILD, CLAUDE]) {
            Read::Value(mut values) => {
                let session = values.remove(SESSION).filter(|session| !session.is_empty());
                Origin { is_command: session.is_some() && values.contains_key(CHILD), claude: values.get(CLAUDE).and_then(|pid| pid.parse().ok()), session }
            }
            Read::Missing => Origin::default(),
            Read::Denied => return None,
        };
        self.memory.origins.insert(info.key, origin.clone());
        Some(origin)
    }

    fn denied(&mut self, info: &ProcessInfo) -> bool {
        self.origin(info).is_none() || self.application(info) == Application::Denied
    }

    /// 会话进程的直接下级是否为命令：参数中有环境快照或命令的收尾标记；没有的（命令以 exec 换成其他程序、载入快照失败、PowerShell）凭环境变量中的标记。
    /// claude 自身使用的 git 等没有此标记。Linux 上另须是独立的进程会话。
    fn is_shell(&mut self, info: &ProcessInfo) -> bool {
        if let Some(known) = self.memory.shells.get(&info.key) {
            return *known;
        }
        let marked = |argument: &String| argument.contains("__CLAUDE_CC_RETURN_TO") || argument.replace('\\', "/").contains("shell-snapshots/snapshot-");
        if matches!(self.processes.arguments(info.key), Read::Value(arguments) if arguments.iter().any(marked)) {
            self.memory.shells.insert(info.key, true);
            return true;
        }
        let Some(origin) = self.origin(info) else { return false };
        let answer = origin.is_command && info.group.is_none_or(|group| group == info.key.pid as i32);
        // 刚启动的无从区分是否为钩子，下次再看；此间也可能以 exec 换成其他程序
        if !self.has_settled(info) {
            return false;
        }
        self.memory.shells.insert(info.key, answer);
        answer
    }

    /// claude 进程，包括没有列出的：隐藏的会话，以及由命令启动、尚未写入记录的
    fn is_claude(&mut self, pid: u32) -> bool {
        let Some(info) = self.all.get(&pid) else { return false };
        let name = plain(&info.name);
        // 以安装包中的版本号为名，或由 node、bun 运行
        if !(["claude", "node", "bun"].contains(&name.as_str()) || name.starts_with(|first: char| first.is_ascii_digit())) {
            return false;
        }
        if let Some(known) = self.memory.agents.get(&info.key) {
            return *known;
        }
        // 同一程序也以其他名称充当 grep 等工具，因此以参数中的名称为准
        let answer = matches!(self.processes.arguments(info.key), Read::Value(arguments)
            if arguments.first().is_some_and(|first| plain(first) == "claude") || arguments.iter().take(4).any(|argument| argument.replace('\\', "/").contains("claude-code/cli.")));
        self.memory.agents.insert(info.key, answer);
        answer
    }

    /// 终端、编辑器、浏览器等由用户继续使用的应用
    fn is_application(&mut self, info: &ProcessInfo, parent: Owner) -> bool {
        let (name, program) = (plain(&info.name), self.program(info));
        let browser = listed(&BROWSERS, &name) || listed(&BROWSERS, &program);
        if !browser && !listed(&APPLICATIONS, &name) && !listed(&APPLICATIONS, &program) {
            return false;
        }
        // 浏览器的各个下级进程随其主进程而定
        let above = info.parent.and_then(|parent| self.all.get(&parent).copied()).is_some_and(|parent| self.program(parent) == program);
        if browser && above && matches!(parent, Owner::Root(_)) {
            return false;
        }
        !(browser && matches!(self.processes.arguments(info.key), Read::Value(arguments) if automated(&arguments)))
    }

    /// 正在显示或显示过窗口，或由这样的命令启动。上级先行判断，因此逐级传下
    fn is_windowed(&mut self, info: &ProcessInfo) -> bool {
        let above = info.parent.and_then(|parent| self.all.get(&parent)).is_some_and(|parent| self.memory.windowed.contains(&parent.key));
        if !above && !self.memory.windowed.contains(&info.key) {
            // 到此处的浏览器都由测试工具驱动，见 is_application
            if self.windows.as_ref().is_some_and(|windows| !windows.contains(&info.key.pid)) || listed(&BROWSERS, &plain(&info.name)) || listed(&BROWSERS, &self.program(info)) {
                return false;
            }
        }
        self.memory.windowed.insert(info.key);
        true
    }

    /// 可执行文件的名称。Linux 上进程可以自行更名，如 Firefox 以主线程的名称为名；Windows 的进程名本就取自文件
    fn program(&mut self, info: &ProcessInfo) -> String {
        if info.group.is_none() {
            return plain(&info.name);
        }
        if let Some((_, program)) = self.memory.programs.get(&info.key).filter(|(name, _)| *name == info.name) {
            return program.clone();
        }
        let program = match self.processes.executable(info.key) {
            Read::Value(path) => plain(&path.to_string_lossy()),
            _ => plain(&info.name),
        };
        self.memory.programs.insert(info.key, (info.name.clone(), program.clone()));
        program
    }

    /// 与会话不属于同一个由桌面环境单独启动的应用
    fn is_apart(&mut self, info: &ProcessInfo, root: Option<ProcessKey>) -> bool {
        // Windows 上的包家族名不能说明是否单独启动：商店版的 Python、PowerShell 同样有，因此只用于无从确认上级的进程
        let has_parent = !info.orphaned && info.parent.is_some();
        if has_parent && info.group.is_none() {
            return false;
        }
        let Application::Some(own) = self.application(info) else { return false };
        if has_parent && own.strip_prefix("snap.").and_then(|rest| rest.split('.').next()).is_some_and(|name| SNAPS.contains(&name)) {
            return false;
        }
        let above = root.and_then(|root| self.all.get(&root.pid).copied()).map(|root| self.application(root));
        above != Some(Application::Some(own))
    }

    fn application(&mut self, info: &ProcessInfo) -> Application {
        if let Some(known) = self.memory.applications.get(&info.key) {
            return known.clone();
        }
        let found = match self.processes.application(info.key) {
            Read::Value(name) => Application::Some(name),
            Read::Missing => Application::None,
            Read::Denied => return Application::Denied,
        };
        if self.now - info.started_at >= 2 * SETTLED {
            self.memory.applications.insert(info.key, found.clone());
        }
        found
    }
}

/// 执行之前核对：正在监听端口，或无从得知
pub fn listens(processes: &Arc<dyn Processes>, keys: &[ProcessKey]) -> bool {
    processes.listening().is_none_or(|found| keys.iter().any(|key| found.contains(&key.pid)))
}

#[cfg(test)]
mod tests;
