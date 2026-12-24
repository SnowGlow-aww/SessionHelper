//! 打开着的会话：读取各工具写在本机的记录，得出哪些会话开着、在做什么。只读文件与进程信息，不与工具通信。
//!
//! Claude Code、Codex 与 Antigravity 由两版应用各自读取；其余工具在这里读取一次，两版共用。每种工具一个文件，登记在 [`TOOLS`]；
//! 格式相同的 DeepSeek Harness 与 FtAi 另有共用的部分，见 [`dsh_like`]。
//! 进程信息由应用提供（[`Host`]）：macOS 版经由 C 接口，桌面版直接实现。

mod grokbuild;
mod dsh;
mod dsh_like;
mod ftai;
mod opencode;
mod pi;
pub mod sqlite;
pub mod transcript;

use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 自 1970 年起的毫秒数
pub type Millis = i64;

// ───────────── 结果 ─────────────

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    /// 工具自己的会话编号，与用量统计中的一致
    pub id: String,
    /// 工具，见 [`TOOLS`]。由 [`Live::scan`] 填写
    pub tool: &'static str,
    /// 所属的进程。多个会话可能同属一个后台服务
    pub pid: u32,
    /// 标题；没有时为首条消息的开头，仍没有则由应用以文件夹的名称代替
    pub title: Option<String>,
    pub folder: Option<String>,
    pub state: State,
    /// 进入此状态的时刻
    pub since: Option<Millis>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// 等待处理的原因，只在 `state` 为 `Waiting` 时有
    pub waiting: Option<Waiting>,
    /// 回复已结束、仍在后台执行的命令数
    pub commands: u32,
    /// 正在运行的子代理，上级在前
    pub agents: Vec<Agent>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Busy,
    Waiting,
    /// 回复已结束，仍有子代理或命令在运行
    Background,
    #[default]
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Waiting {
    Permission,
    Question,
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: String,
    pub title: Option<String>,
    /// 子代理的类型，例如 explore
    pub kind: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub started: Option<Millis>,
    /// 最近一次有新记录的时刻
    pub active: Option<Millis>,
    /// 上级子代理；直接由会话派出的没有
    pub parent: Option<String>,
    pub depth: u32,
}

// ───────────── 进程 ─────────────

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Process {
    pub pid: u32,
    pub parent: Option<u32>,
    /// 可执行文件名，不含 .exe；macOS 只保留前 16 个字节
    pub name: String,
    pub started: Millis,
}

/// 由应用提供的进程信息。只涉及当前用户的进程；读不到的一律返回空
pub trait Host {
    fn processes(&self) -> Vec<Process>;
    fn arguments(&self, pid: u32) -> Vec<String>;
    /// 只取列明的变量
    fn environment(&self, pid: u32, names: &[&str]) -> HashMap<String, String>;
    fn folder(&self, pid: u32) -> Option<PathBuf>;
    /// 正打开着各文件的进程（以可写方式）。among 为可能的进程
    fn holders(&self, files: &[PathBuf], among: &[u32]) -> HashMap<PathBuf, Vec<u32>>;
}

/// 运行脚本的程序：工具以 npm 等方式安装时，进程名是它们，须看参数才知道是哪种工具
const RUNTIMES: [&str; 4] = ["node", "bun", "deno", "electron"];
/// 启动后的片刻，参数可能还是上级的：先复制自身，再换成别的程序。此时的内容不能沿用
const SETTLED: Millis = 2000;

/// 进程启动后不再改变的内容，键为编号与启动时间
type Fixed = HashMap<(u32, Millis), Launch>;

#[derive(Default)]
struct Launch {
    arguments: Option<Arc<Vec<String>>>,
    environment: HashMap<&'static str, Option<String>>,
}

/// 一次扫描所见的进程
pub struct View<'a> {
    pub now: Millis,
    pub home: &'a Path,
    host: &'a dyn Host,
    list: Vec<Process>,
    fixed: RefCell<&'a mut Fixed>,
}

impl View<'_> {
    /// 进程仍在，且启动不晚于 before（没有给出时不核对）；编号会被重复使用
    pub fn alive(&self, pid: u32, before: Option<Millis>) -> Option<&Process> {
        self.list.iter().find(|process| process.pid == pid && before.is_none_or(|before| process.started <= before + SETTLED))
    }

    pub fn arguments(&self, process: &Process) -> Arc<Vec<String>> {
        if let Some(known) = self.launch(process, |launch| launch.arguments.clone()) {
            return known;
        }
        let found = Arc::new(self.host.arguments(process.pid));
        self.launch(process, |launch| launch.arguments = Some(found.clone()));
        found
    }

    /// 进程的环境变量；空的视同没有
    pub fn environment(&self, process: &Process, name: &'static str) -> Option<String> {
        if let Some(known) = self.launch(process, |launch| launch.environment.get(name).cloned()) {
            return known;
        }
        let found = self.host.environment(process.pid, &[name]).remove(name).filter(|value| !value.is_empty());
        self.launch(process, |launch| launch.environment.insert(name, found.clone()));
        found
    }

    /// 已知的启动内容。刚启动的进程不沿用
    fn launch<T: Default>(&self, process: &Process, work: impl FnOnce(&mut Launch) -> T) -> T {
        if self.now - process.started < SETTLED {
            return T::default();
        }
        work(self.fixed.borrow_mut().entry((process.pid, process.started)).or_default())
    }

    /// 某种工具的进程：名称为 names 之一；或由 node 等运行，而脚本的路径符合 script（统一以 / 分隔）
    pub fn running(&self, names: &[&str], script: impl Fn(&str) -> bool) -> Vec<&Process> {
        let matches = |process: &&Process| {
            let name = process.name.to_lowercase();
            names.contains(&name.as_str())
                || RUNTIMES.contains(&name.as_str()) && self.script(process).is_some_and(|path| script(&path))
        };
        self.list.iter().filter(matches).collect()
    }

    /// 由 node 等运行的脚本：第一个不是选项的参数
    fn script(&self, process: &Process) -> Option<String> {
        let arguments = self.arguments(process);
        arguments.iter().skip(1).find(|argument| !argument.starts_with('-')).map(|path| path.replace('\\', "/"))
    }

    /// 参数 `--name 值` 或 `--name=值` 的值
    pub fn option(&self, process: &Process, names: &[&str]) -> Option<String> {
        let arguments = self.arguments(process);
        arguments.iter().enumerate().find_map(|(at, argument)| {
            names.iter().find_map(|name| match argument.strip_prefix(name)? {
                "" => arguments.get(at + 1).filter(|next| !next.starts_with('-')).cloned(),
                rest => rest.strip_prefix('=').map(str::to_string),
            })
        })
    }

    pub fn folder(&self, process: &Process) -> Option<PathBuf> {
        self.host.folder(process.pid)
    }

    /// 正以可写方式打开着各文件的进程
    pub fn holders(&self, files: &[PathBuf], among: &[&Process]) -> HashMap<PathBuf, Vec<u32>> {
        if files.is_empty() || among.is_empty() {
            return HashMap::new();
        }
        self.host.holders(files, &among.iter().map(|process| process.pid).collect::<Vec<_>>())
    }

    /// child 是否为 parent 自身或其下级
    pub fn descends(&self, child: u32, parent: u32) -> bool {
        let mut at = Some(child);
        for _ in 0..32 {
            match at {
                Some(pid) if pid == parent => return true,
                Some(pid) => at = self.list.iter().find(|process| process.pid == pid).and_then(|process| process.parent),
                None => return false,
            }
        }
        false
    }
}

// ───────────── 汇总 ─────────────

/// 一种工具的会话。每次返回当前打开的全部会话；不会并发调用，因此可以自行缓存
pub trait Reader: Send {
    fn sessions(&mut self, view: &View) -> Vec<Session>;
}

/// 两个路径是否为同一文件夹，不计符号链接与末尾的斜杠
pub fn same_folder(a: &Path, b: &Path) -> bool {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
    a == b || real(a) == real(b)
}

/// 一种工具
pub struct Tool {
    /// 与用量统计中的标识一致
    pub id: &'static str,
    /// 家目录下的数据文件夹，任一存在即视为用过此工具
    folders: &'static [&'static str],
    reader: fn() -> Box<dyn Reader>,
}

pub const TOOLS: &[Tool] = &[
    Tool { id: "opencode", folders: &[".local/share/opencode"], reader: || Box::new(opencode::OpenCode::default()) },
    Tool { id: "pi", folders: &[".pi/agent"], reader: || Box::new(pi::Pi::default()) },
    Tool { id: "dsh", folders: &[".dsh"], reader: || Box::new(dsh::Dsh::default()) },
    Tool { id: "ftai", folders: &[".ftai/harness"], reader: || Box::new(ftai::Ftai::default()) },
    Tool { id: "grokbuild", folders: &[".grok"], reader: || Box::new(grokbuild::GrokBuild::default()) },
];

/// 在本机有数据文件夹的工具
pub fn found(home: &Path) -> Vec<&'static str> {
    TOOLS.iter().filter(|tool| tool.found(home)).map(|tool| tool.id).collect()
}

impl Tool {
    fn found(&self, home: &Path) -> bool {
        self.folders.iter().any(|folder| home.join(folder).is_dir())
    }
}

/// 保存各工具读取的进度
#[derive(Default)]
pub struct Live {
    readers: HashMap<&'static str, Box<dyn Reader>>,
    fixed: Fixed,
}

impl Live {
    /// 扫描一次。off 为已关闭的工具
    pub fn scan(&mut self, host: &dyn Host, home: &Path, off: &[String], now: Millis) -> Vec<Session> {
        self.scan_tools(TOOLS, host, home, off, now)
    }

    fn scan_tools(&mut self, tools: &[Tool], host: &dyn Host, home: &Path, off: &[String], now: Millis) -> Vec<Session> {
        let wanted: Vec<&Tool> = tools.iter().filter(|tool| !off.iter().any(|id| id == tool.id)).collect();
        self.readers.retain(|id, _| wanted.iter().any(|tool| tool.id == *id));
        if wanted.is_empty() {
            return vec![];
        }
        let list = host.processes();
        self.fixed.retain(|key, _| list.iter().any(|process| (process.pid, process.started) == *key));
        let view = View { now, home, host, list, fixed: RefCell::new(&mut self.fixed) };
        let mut sessions = vec![];
        for tool in wanted {
            let reader = self.readers.entry(tool.id).or_insert_with(tool.reader);
            // 记录出自其他程序，内容无法预料：万一出错，只略去这种工具这一次的结果
            match catch_unwind(AssertUnwindSafe(|| reader.sessions(&view))) {
                Ok(open) => sessions.extend(open.into_iter().map(|session| Session { tool: tool.id, ..session })),
                Err(_) => {
                    log::error!("读取 {} 的会话时出错", tool.id);
                    self.readers.remove(tool.id);
                }
            }
        }
        sessions
    }
}

#[cfg(test)]
pub(crate) mod testing;
