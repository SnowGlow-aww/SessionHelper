//! Codex（命令行、桌面版与编辑器扩展）打开着的会话及其子代理。全程只读。
//!
//! 数据来源（默认为 `~/.codex`，也可由 `CODEX_HOME` 指定到别处）：
//!
//! | 文件 | 内容 |
//! | --- | --- |
//! | `sessions/年/月/日/rollout-<时间>-<会话>.jsonl` | 对话记录；会话打开期间由所属进程以可写方式持有 |
//! | `thread-writer-locks/<会话>.lock` | 新版本另有的写入锁，会话打开期间同样由所属进程持有。文件存在不等于会话打开，也不得以尝试加锁来探测 |
//! | `session_index.jsonl`、`state_<版本>.sqlite` | 会话名称与设置 |
//!
//! 能得知进程持有哪些文件的系统（Linux）由此得出数据文件夹，不依赖环境变量，也支持同时使用几处；其他系统（Windows）改由写入锁反查持有者。

mod rollout;

use super::claude::{folder_from, unnamed};
use super::process::{Table, SETTLED};
use super::sqlite::{Reader, Stamps};
use super::transcript::{json, lines, names, read, text, Stamp};
use super::{last_component, model_use, title, wait_reason, Source};
use crate::contract::*;
use crate::sys::{ProcessInfo, Processes, Read, System};
use crate::{i18n, recorded};
use chrono::{Local, TimeZone};
use rollout::{is_uuid, kind_title, thread_in, Condition, Rollout};
use rusqlite::types::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 数据目录由正在运行的进程得出
pub struct CodexSource {
    processes: Arc<dyn Processes>,
    /// 进程没有指明时的数据文件夹
    home: PathBuf,
    rollouts: HashMap<PathBuf, Rollout>,
    located: HashMap<String, PathBuf>,
    indexes: HashMap<PathBuf, (Stamp, HashMap<String, String>)>,
    databases: HashMap<PathBuf, Database>,
    facts: HashMap<ProcessKey, Facts>,
    /// 下级进程的类别，以及环境变量中写明的会话；键含启动时间，进程号重新使用时不会混淆
    children: HashMap<ProcessKey, (Kind, Option<String>)>,
}

/// 进程运行期间不变的情况
#[derive(Clone, Default)]
struct Facts {
    /// 服务进程，可以承载几段会话，也会预先建立会话
    server: bool,
    /// 桌面版的服务进程随应用一同发布；其会话可由链接打开，终端中的会话则不能
    desktop: bool,
}

/// 进程持有的一段会话
struct Thread {
    id: String,
    home: PathBuf,
    process: ProcessInfo,
    rollout: Option<PathBuf>,
}

/// 状态数据库中的内容
#[derive(Clone, Default)]
struct Stored {
    name: Option<String>,
    title: Option<String>,
    model: Option<String>,
    effort: Option<String>,
}

struct Database {
    stamps: Stamps,
    read: Millis,
    threads: HashSet<String>,
    rows: HashMap<String, Stored>,
}

impl CodexSource {
    pub fn new(system: &System) -> Self {
        Self::with(system.processes.clone(), data_folder(&std::env::home_dir().unwrap_or_default()))
    }

    fn with(processes: Arc<dyn Processes>, home: PathBuf) -> Self {
        CodexSource {
            processes,
            home,
            rollouts: HashMap::new(),
            located: HashMap::new(),
            indexes: HashMap::new(),
            databases: HashMap::new(),
            facts: HashMap::new(),
            children: HashMap::new(),
        }
    }
}

/// `~/.codex`，或环境变量指定的位置
pub fn data_folder(home: &Path) -> PathBuf {
    folder_from("CODEX_HOME").unwrap_or_else(|| home.join(".codex"))
}

impl Source for CodexSource {
    fn sessions(&mut self, table: &Table, now: Millis) -> Vec<Session> {
        let running = table.named(|name| name.starts_with("codex"));
        if running.is_empty() {
            *self = Self::with(self.processes.clone(), std::mem::take(&mut self.home));
            return vec![];
        }
        let (mut threads, databases) = self.opened(&running);
        self.locate(&mut threads);
        for thread in threads.values() {
            if let Some(path) = &thread.rollout {
                self.rollouts.entry(path.clone()).or_insert_with(|| Rollout::new(path.clone())).update();
            }
        }
        let sessions = self.assemble(&threads, &databases, table, now);

        let paths: HashSet<&PathBuf> = threads.values().filter_map(|thread| thread.rollout.as_ref()).collect();
        let homes: HashSet<&PathBuf> = threads.values().map(|thread| &thread.home).collect();
        self.rollouts.retain(|path, _| paths.contains(path));
        self.located.retain(|id, _| threads.contains_key(id));
        self.indexes.retain(|home, _| homes.contains(home));
        self.databases.retain(|home, _| homes.contains(home));
        self.facts.retain(|key, _| running.iter().any(|info| info.key == *key));
        self.children.retain(|key, _| table.get(key.pid).is_some_and(|info| info.key == *key));
        sessions
    }
}

// ───────────── 打开着的会话 ─────────────

type Threads = HashMap<String, Thread>;

impl CodexSource {
    /// 各进程持有的会话，以及它们打开着的状态数据库（可能不在数据文件夹中，因此按所属进程记录）
    fn opened(&self, running: &[ProcessInfo]) -> (Threads, HashMap<u32, PathBuf>) {
        let (mut threads, mut databases) = (Threads::new(), HashMap::new());
        let mut homes: Vec<PathBuf> = vec![];
        for process in running {
            let Read::Value(files) = self.processes.writable(process.key) else {
                let home = self.home_of(process);
                if !homes.contains(&home) {
                    homes.push(home);
                }
                continue;
            };
            for path in files {
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else { continue };
                if let Some(id) = thread_in(name) {
                    let Some(home) = path.ancestors().skip(1).find(|folder| ["sessions", "archived_sessions"].iter().any(|name| folder.ends_with(name))).and_then(Path::parent) else { continue };
                    threads.insert(id.into(), Thread { id: id.into(), home: home.into(), process: process.clone(), rollout: Some(path) });
                } else if let Some((home, id)) = lock(&path) {
                    threads.entry(id.clone()).or_insert_with(|| Thread { id, home, process: process.clone(), rollout: None });
                } else if state_version(name).is_some() {
                    databases.insert(process.key.pid, path);
                }
            }
        }
        let locks: Vec<PathBuf> = homes.iter().map(|home| home.join(LOCKS)).flat_map(|folder| names(&folder).into_iter().map(move |name| folder.join(name))).filter(|path| lock(path).is_some()).collect();
        if !locks.is_empty() {
            for (path, holders) in self.processes.holders(&locks) {
                let Some(process) = running.iter().find(|info| holders.contains(&info.key)) else { continue };
                if let Some((home, id)) = lock(&path) {
                    threads.entry(id.clone()).or_insert_with(|| Thread { id, home, process: process.clone(), rollout: None });
                }
            }
        }
        (threads, databases)
    }

    fn home_of(&self, process: &ProcessInfo) -> PathBuf {
        match self.processes.environment(process.key, &["CODEX_HOME"]) {
            Read::Value(mut found) => found.remove("CODEX_HOME").map(PathBuf::from).filter(|home| home.is_absolute()).unwrap_or_else(|| self.home.clone()),
            _ => self.home.clone(),
        }
    }

    /// 只持有写入锁的会话，其记录可能尚未创建，也可能因写入出错而暂时关闭。
    fn locate(&mut self, threads: &mut Threads) {
        for (id, thread) in threads.iter_mut().filter(|(_, thread)| thread.rollout.is_none()) {
            if let Some(known) = self.located.get(id).filter(|known| known.is_file()) {
                thread.rollout = Some(known.clone());
                continue;
            }
            let Some(created) = created(id) else { continue };
            // 文件夹按本地日期划分；前后各查一天，以免时区不同
            const DAY: Millis = 86_400_000;
            let found = [0, -DAY, DAY].into_iter().find_map(|offset| {
                let day = Local.timestamp_millis_opt(created + offset).single()?;
                let folder = ["%Y", "%m", "%d"].iter().fold(thread.home.join("sessions"), |folder, part| folder.join(day.format(part).to_string()));
                let name = names(&folder).into_iter().filter(|name| thread_in(name) == Some(id)).max()?;
                Some(folder.join(name))
            });
            if let Some(path) = found {
                self.located.insert(id.clone(), path.clone());
                thread.rollout = Some(path);
            }
        }
    }
}

const LOCKS: &str = "thread-writer-locks";

/// 写入锁所属的数据文件夹与会话
fn lock(path: &Path) -> Option<(PathBuf, String)> {
    let id = path.file_name()?.to_str()?.strip_suffix(".lock").filter(|id| is_uuid(id))?;
    let folder = path.parent().filter(|folder| folder.ends_with(LOCKS))?;
    Some((folder.parent()?.into(), id.into()))
}

/// 会话编号为 UUIDv7，前 48 位是创建时间
fn created(id: &str) -> Option<Millis> {
    let id = uuid::Uuid::parse_str(id).ok().filter(|id| id.get_version_num() == 7)?;
    Some((id.as_u128() >> 80) as Millis)
}

// ───────────── 会话与子代理 ─────────────

/// 一段会话此刻的情况
struct Now<'a> {
    thread: &'a Thread,
    rollout: Option<&'a Rollout>,
    usage: ModelUse,
    condition: Condition,
}

impl Now<'_> {
    fn created(&self) -> Millis {
        self.rollout.and_then(|rollout| rollout.meta.as_ref()?.created).unwrap_or(Millis::MAX)
    }

    fn parent(&self) -> Option<&str> {
        self.rollout?.meta.as_ref()?.parent.as_deref().filter(|parent| *parent != self.thread.id)
    }
}

/// 逐级收集运行中的子代理
struct Collector<'a> {
    all: &'a HashMap<&'a str, Now<'a>>,
    /// 已按创建时间排序
    children: HashMap<&'a str, Vec<&'a str>>,
    visited: HashSet<&'a str>,
    agents: Vec<Agent>,
    waiting_for: Option<String>,
}

impl<'a> Collector<'a> {
    fn collect(&mut self, parent: &'a str, depth: u32) {
        for id in self.children.get(parent).cloned().unwrap_or_default() {
            if !self.visited.insert(id) {
                continue;
            }
            let (child, at) = (&self.all[id], self.agents.len());
            self.collect(id, depth + 1);
            if child.condition.state == Activity::Waiting && self.waiting_for.is_none() {
                self.waiting_for = child.condition.waiting_for.clone();
            }
            let Some((rollout, meta)) = child.rollout.and_then(|rollout| Some((rollout, rollout.meta.as_ref()?))) else { continue };
            // 自身已回复完毕、但仍在等待下级代理的，继续保留
            if child.condition.state == Activity::Idle && self.agents.len() == at {
                continue;
            }
            let title = meta.agent_title.clone().or_else(|| meta.agent_kind.as_deref().map(kind_title)).unwrap_or_else(|| unnamed(id));
            let parent = (depth > 0).then(|| parent.to_string());
            let agent = Agent { id: id.into(), title, phase: None, usage: child.usage.clone(), started_at: meta.created, last_activity: rollout.modified, parent, depth, outcome: None, ended_at: None };
            self.agents.insert(at, agent);
        }
    }
}

impl CodexSource {
    fn assemble(&mut self, threads: &Threads, databases: &HashMap<u32, PathBuf>, table: &Table, now: Millis) -> Vec<Session> {
        let records = self.stored(threads, databases, now);
        let commands = self.commands(threads, table, now);
        for thread in threads.values() {
            if !self.facts.contains_key(&thread.process.key) {
                let facts = self.look(&thread.process, table);
                self.facts.insert(thread.process.key, facts);
            }
        }
        threads.values().map(|thread| &thread.home).collect::<HashSet<_>>().into_iter().for_each(|home| self.index(home));

        let all: HashMap<&str, Now> = threads
            .iter()
            .map(|(id, thread)| {
                let (rollout, record) = (thread.rollout.as_ref().and_then(|path| self.rollouts.get(path)), records.get(id));
                let model = rollout.and_then(|rollout| rollout.model.clone()).or_else(|| record?.model.clone());
                let effort = rollout.and_then(|rollout| rollout.effort.clone()).or_else(|| record?.effort.clone());
                let started = thread.process.started_at;
                let condition = match rollout {
                    Some(rollout) => rollout.condition(started, now, |at| commands.started(thread.process.key.pid, at)),
                    None => Condition { state: Activity::Idle, since: Some(started), waiting_for: None },
                };
                (id.as_str(), Now { thread, rollout, usage: model_use(model, effort), condition })
            })
            .collect();
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for (id, one) in &all {
            if let Some(parent) = one.parent() {
                children.entry(parent).or_default().push(id);
            }
        }
        children.values_mut().for_each(|list| list.sort_by_key(|id| (all[id].created(), *id)));

        let mut collector = Collector { all: &all, children, visited: HashSet::new(), agents: vec![], waiting_for: None };
        let mut ids: Vec<&str> = all.keys().copied().collect();
        ids.sort_unstable();
        let mut sessions = vec![];
        for id in ids {
            let (one, facts) = (&all[id], &self.facts[&all[id].thread.process.key]);
            if one.parent().is_some_and(|parent| all.contains_key(parent)) {
                continue;
            }
            let meta = one.rollout.and_then(|rollout| rollout.meta.as_ref());
            let mut state = one.condition.state;
            // 上级已不在的子代理与内部任务没有自己的界面，只在运行时显示
            if meta.is_some_and(|meta| meta.is_subagent) && state == Activity::Idle {
                continue;
            }
            // 尚未发出任何消息的新会话：命令行界面照常显示，服务进程预先建立的则不显示
            if one.rollout.is_none() && facts.server {
                continue;
            }
            (collector.visited, collector.agents, collector.waiting_for) = (HashSet::from([id]), vec![], one.condition.waiting_for.clone());
            collector.collect(id, 0);
            let (agents, waiting_for) = (std::mem::take(&mut collector.agents), collector.waiting_for.take());

            let count = commands.counts.get(id).copied().unwrap_or_default();
            if waiting_for.is_some() {
                state = Activity::Waiting;
            }
            if state == Activity::Idle && (!agents.is_empty() || count > 0) {
                state = Activity::Background;
            }
            let (process, record) = (&one.thread.process, records.get(id));
            let name = record
                .and_then(|record| record.name.clone())
                .or_else(|| self.indexes.get(&one.thread.home)?.1.get(id).cloned())
                .or_else(|| record?.title.clone())
                .or_else(|| one.rollout?.first_message.clone())
                .or_else(|| last_component(meta?.folder.as_deref()?))
                .or_else(|| match self.processes.folder(process.key) {
                    Read::Value(folder) => last_component(folder.to_str()?),
                    _ => None,
                })
                .unwrap_or_else(|| recorded!("未命名会话"));
            let link = facts.desktop.then(|| format!("codex://threads/{id}"));
            sessions.push(Session {
                id: id.into(),
                tool: Tool::Codex,
                pid: process.key.pid,
                name: i18n::recorded(&name),
                raw_name: name,
                state,
                label: super::label(state),
                state_since: one.condition.since,
                usage: one.usage.clone(),
                ultracode: false,
                commands: if state == Activity::Background { count } else { 0 },
                services: 0,
                reason: wait_reason(state, waiting_for.as_deref()),
                openable: link.is_some(),
                workflows: vec![],
                agents,
                cloud: vec![],
                process: Some(process.key),
                link,
                waiting_for,
            });
        }
        sessions
    }

    fn look(&self, process: &ProcessInfo, table: &Table) -> Facts {
        let arguments = match self.processes.arguments(process.key) {
            Read::Value(arguments) => arguments,
            _ => vec![],
        };
        let path = |key| match self.processes.executable(key) {
            Read::Value(path) => Some(path),
            _ => None,
        };
        let parent = process.parent.and_then(|pid| table.get(pid)).and_then(|parent| path(parent.key));
        Facts { server: arguments.iter().skip(1).any(|argument| argument.ends_with("-server")), desktop: path(process.key).is_some_and(|path| is_desktop(&path, parent.as_deref())) }
    }
}

/// 程序是否随桌面版一同发布。Windows 看所在的包；Linux 的桌面版把它放在自己的 resources 中，并由主程序启动。不能确定的一律不算
fn is_desktop(path: &Path, parent: Option<&Path>) -> bool {
    path.to_string_lossy().to_lowercase().replace('/', "\\").contains("\\windowsapps\\openai.") || parent.and_then(Path::parent).is_some_and(|folder| path.starts_with(folder.join("resources")))
}

// ───────────── 命令 ─────────────

#[derive(Default)]
struct Commands {
    /// 所属的 Codex 进程 → 各命令的启动时间
    starts: HashMap<u32, Vec<Millis>>,
    /// 会话 → 仍在执行的命令数
    counts: HashMap<String, u32>,
}

impl Commands {
    fn started(&self, process: u32, after: Millis) -> bool {
        self.starts.get(&process).is_some_and(|starts| starts.iter().any(|at| *at >= after))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Command,
    /// Codex 自己的辅助进程，命令可能由它启动
    Helper,
    Other,
}

/// 命令经由 shell 启动，启用沙盒时外层是沙盒程序；MCP 服务等其他下级进程不在此列。
fn kind(arguments: &[String]) -> Kind {
    let Some(name) = arguments.first().and_then(|first| last_component(first)) else { return Kind::Other };
    let name = name.to_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    // 沙盒程序的名称也以 codex 开头，因此先行判断
    if ["sandbox-exec", "bwrap", "codex-linux-sandbox", "codex-command-runner"].contains(&name) {
        return Kind::Command;
    }
    if name.starts_with("codex") {
        return Kind::Helper;
    }
    let first = |count, options: &[&str]| arguments.iter().skip(1).take(count).any(|argument| options.iter().any(|option| argument.eq_ignore_ascii_case(option)));
    let is_command = match name {
        "zsh" | "bash" | "sh" | "fish" => first(2, &["-c", "-lc", "-ic", "-lic"]),
        "pwsh" | "powershell" => first(6, &["-c", "-lc", "-command", "-encodedcommand"]),
        "cmd" => first(4, &["/c"]),
        _ => false,
    };
    if is_command { Kind::Command } else { Kind::Other }
}

impl CodexSource {
    /// 会话执行的命令是所属进程的下级。一个服务进程可以承载几段会话：环境变量中写明了会话的以其为准，否则按命令启动时正在进行的一轮归属。
    fn commands(&mut self, threads: &Threads, table: &Table, now: Millis) -> Commands {
        let mut groups: HashMap<u32, Vec<&Thread>> = HashMap::new();
        threads.values().for_each(|thread| groups.entry(thread.process.key.pid).or_default().push(thread));
        let (mut commands, mut seen) = (Commands::default(), HashSet::new());
        for (pid, group) in groups {
            let mut waiting: Vec<&ProcessInfo> = table.children(pid).collect();
            while let Some(child) = waiting.pop() {
                if !seen.insert(child.key) {
                    continue;
                }
                let (kind, owner) = self.child(child, now);
                match kind {
                    Kind::Helper => waiting.extend(table.children(child.key.pid)),
                    Kind::Command => {
                        commands.starts.entry(pid).or_default().push(child.started_at);
                        let stated = owner.filter(|owner| group.iter().any(|thread| thread.id == *owner));
                        let current = || group.iter().filter_map(|thread| Some((self.rollouts.get(thread.rollout.as_ref()?)?.turn_at(child.started_at)?, &thread.id))).max().map(|(_, id)| id.clone());
                        if let Some(owner) = stated.or_else(current) {
                            *commands.counts.entry(owner).or_default() += 1;
                        }
                    }
                    Kind::Other => (),
                }
            }
        }
        commands
    }

    fn child(&mut self, child: &ProcessInfo, now: Millis) -> (Kind, Option<String>) {
        if let Some(known) = self.children.get(&child.key) {
            return known.clone();
        }
        let found = match self.processes.arguments(child.key) {
            Read::Value(arguments) => kind(&arguments),
            _ => Kind::Other,
        };
        let owner = match found {
            Kind::Command => match self.processes.environment(child.key, &["CODEX_THREAD_ID"]) {
                Read::Value(mut names) => names.remove("CODEX_THREAD_ID"),
                _ => None,
            },
            _ => None,
        };
        if found == Kind::Command || now - child.started_at >= SETTLED {
            self.children.insert(child.key, (found, owner.clone()));
        }
        (found, owner)
    }
}

// ───────────── 名称与设置 ─────────────

/// state_5.sqlite → 5
fn state_version(name: &str) -> Option<u32> {
    name.strip_prefix("state_")?.strip_suffix(".sqlite")?.parse().ok()
}

impl CodexSource {
    /// 会话名称索引只追加不修改，同一会话以最后一条为准。
    fn index(&mut self, home: &Path) {
        let path = home.join("session_index.jsonl");
        let Some(stamp) = Stamp::of(&path) else { return drop(self.indexes.remove(home)) };
        if self.indexes.get(home).is_some_and(|(known, _)| *known == stamp) {
            return;
        }
        if let Some(bytes) = read(&path, 0, stamp.size) {
            self.indexes.insert(home.into(), (stamp, indexed(&bytes)));
        }
    }

    fn stored(&mut self, threads: &Threads, databases: &HashMap<u32, PathBuf>, now: Millis) -> HashMap<String, Stored> {
        let mut homes: HashMap<&PathBuf, Vec<&Thread>> = HashMap::new();
        threads.values().for_each(|thread| homes.entry(&thread.home).or_default().push(thread));
        let mut result = HashMap::new();
        for (home, group) in homes {
            let held = group.iter().find_map(|thread| databases.get(&thread.process.key.pid).cloned());
            let path = held.or_else(|| Some(home.join(names(home).into_iter().filter_map(|name| Some((state_version(&name)?, name))).max()?.1)));
            let Some((stamps, path)) = path.and_then(|path| Some((Stamps::of(&path)?, path))) else { continue };
            let ids: HashSet<String> = group.iter().map(|thread| thread.id.clone()).collect();
            // 运行期间数据库不断变化，而其中的名称与设置很少改变，因此隔一段时间才重新读取
            let known = self.databases.get(home);
            let fresh = known.is_some_and(|known| known.threads == ids && (known.stamps == stamps || (now - known.read).abs() < 10_000));
            if !fresh {
                if let Some(rows) = Reader::open(&path).and_then(|reader| stored_rows(&reader, &ids)) {
                    self.databases.insert(home.clone(), Database { stamps, read: now, threads: ids, rows });
                }
            }
            result.extend(self.databases.get(home).into_iter().flat_map(|known| known.rows.clone()));
        }
        result
    }
}

/// session_index.jsonl 中各会话的名称
pub(super) fn indexed(bytes: &[u8]) -> HashMap<String, String> {
    let mut names = HashMap::new();
    for row in lines(bytes, false).0.into_iter().filter_map(json) {
        let Some(id) = text(&row, "id") else { continue };
        match text(&row, "thread_name").and_then(title) {
            Some(name) => drop(names.insert(id.to_string(), name)),
            None => drop(names.remove(id)),
        }
    }
    names
}

fn stored_rows(reader: &Reader, ids: &HashSet<String>) -> Option<HashMap<String, Stored>> {
    let present = reader.columns("threads");
    if !present.contains("id") {
        return None;
    }
    // 各版本的列不同，缺少的以空值代替
    let columns = ["name", "title", "preview", "first_user_message", "model", "reasoning_effort"].map(|name| if present.contains(name) { name } else { "NULL" });
    let marks = vec!["?"; ids.len()].join(",");
    let rows = reader.rows(&format!("SELECT id, {} FROM threads WHERE id IN ({marks})", columns.join(", ")), &ids.iter().map(|id| Value::Text(id.clone())).collect::<Vec<_>>())?;
    let own = |text: Option<&str>| text.map(str::to_string);
    Some(
        rows.iter()
            .filter_map(|row| Some((row.text(0)?.to_string(), Stored { name: row.text(1).and_then(title), title: (2..5).find_map(|at| title(row.text(at)?)), model: own(row.text(5)), effort: own(row.text(6)) })))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
