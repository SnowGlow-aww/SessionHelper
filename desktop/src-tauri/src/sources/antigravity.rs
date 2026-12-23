//! Antigravity（命令行 agy、桌面版与 IDE）打开着的对话及其子代理。全程只读。
//!
//! 数据来源（默认为 `~/.gemini` 下的 `antigravity-cli`、`antigravity`、`antigravity-ide`，也可由启动参数指定到别处）：
//!
//! | 文件 | 内容 |
//! | --- | --- |
//! | `presence/<对话>.lock` | 对话打开期间由所属进程持有；据此确定哪些对话打开着，以及数据文件夹的位置。退出后文件会残留，须看持有者 |
//! | `conversations/<对话>.db` | 步骤、每次生成与每轮执行的记录 |
//! | `conversation_summaries.db` | 标题、忙闲状态、上下级关系；比步骤记录晚约一秒 |

mod conversation;

use super::claude::unnamed;
use super::process::{option, Table};
use super::protobuf::Message;
use super::sqlite::{Reader, Stamps};
use super::transcript::{iso, names, Stamp};
use super::{model_use, title, wait_reason, Source};
use crate::contract::*;
use crate::sys::{ProcessInfo, Processes, Read, System};
use crate::{i18n, recorded};
use conversation::{executed_model, folder_name, Conversation};
use rusqlite::types::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 数据目录由正在运行的进程得出
pub struct AntigravitySource {
    processes: Arc<dyn Processes>,
    /// `~/.gemini`
    gemini: PathBuf,
    conversations: HashMap<PathBuf, Conversation>,
    summaries: HashMap<PathBuf, Summaries>,
    /// 模型编号对应的名称。编号由服务端分配，本机只能从已有记录中得知
    models: HashMap<i64, String>,
    attempts: HashMap<i64, Millis>,
    /// 各进程的启动参数中指定的 effort
    efforts: HashMap<ProcessKey, Option<String>>,
}

/// 摘要中的一段对话
#[derive(Clone, Default)]
struct Summary {
    name: Option<String>,
    parent: Option<String>,
    agent: Option<String>,
    running: bool,
    /// 本轮已结束，但仍有后台任务或子代理
    unsettled: bool,
    steps: i64,
    modified: Option<Millis>,
    background_tasks: u32,
}

struct Summaries {
    stamps: Stamps,
    opened: HashSet<String>,
    rows: HashMap<String, Summary>,
}

/// 各数据文件夹中打开着的对话及其所属的进程
type Opened = HashMap<PathBuf, HashMap<String, ProcessInfo>>;

impl AntigravitySource {
    pub fn new(system: &System) -> Self {
        Self::with(system.processes.clone(), std::env::home_dir().unwrap_or_default().join(".gemini"))
    }

    fn with(processes: Arc<dyn Processes>, gemini: PathBuf) -> Self {
        AntigravitySource { processes, gemini, conversations: HashMap::new(), summaries: HashMap::new(), models: HashMap::new(), attempts: HashMap::new(), efforts: HashMap::new() }
    }
}

/// 默认的数据文件夹
pub fn data_folders(gemini: &Path) -> Vec<PathBuf> {
    ["antigravity-cli", "antigravity", "antigravity-ide"].map(|name| gemini.join(name)).into()
}

impl Source for AntigravitySource {
    fn sessions(&mut self, table: &Table, now: Millis) -> Vec<Session> {
        let running = table.named(|name| name == "agy" || name.starts_with("language_server") || name.starts_with("antigravity"));
        if running.is_empty() {
            self.conversations.clear();
            self.summaries.clear();
            self.efforts.clear();
            return vec![];
        }
        let mut used = HashSet::new();
        let mut roots: Vec<(PathBuf, HashMap<String, ProcessInfo>)> = self.opened(&running).into_iter().collect();
        roots.sort_by(|a, b| a.0.cmp(&b.0));
        let sessions = roots.iter().flat_map(|(root, opened)| self.in_folder(root, opened, &mut used, now)).collect();
        self.conversations.retain(|path, _| used.contains(path));
        self.summaries.retain(|root, _| roots.iter().any(|(known, _)| known == root));
        self.efforts.retain(|key, _| running.iter().any(|info| info.key == *key));
        sessions
    }
}

// ───────────── 打开着的对话 ─────────────

impl AntigravitySource {
    /// 能得知进程持有哪些文件的，由此得出；否则由各数据文件夹中的锁文件反查持有者。
    fn opened(&self, running: &[ProcessInfo]) -> Opened {
        let mut found = Opened::new();
        let mut folders: Vec<PathBuf> = vec![];
        for process in running {
            let Read::Value(files) = self.processes.writable(process.key) else {
                for folder in self.folders_of(process) {
                    if !folders.contains(&folder) {
                        folders.push(folder);
                    }
                }
                continue;
            };
            let held = |folder: &str, suffix: &str| files.iter().filter_map(|path| split(path, folder, suffix)).collect::<Vec<_>>();
            let locks = held("presence", ".lock");
            // 没有 presence 文件夹的旧版本，以打开着的对话数据库为准
            let mut databases = held("conversations", ".db");
            databases.retain(|(root, _)| !locks.iter().any(|(other, _)| other == root) && Stamp::of(&root.join("presence")).is_none());
            for (root, id) in locks.into_iter().chain(databases) {
                found.entry(root).or_default().insert(id, process.clone());
            }
        }
        let locks: Vec<PathBuf> = folders.iter().map(|folder| folder.join("presence")).flat_map(|folder| names(&folder).into_iter().map(move |name| folder.join(name))).filter(|path| split(path, "presence", ".lock").is_some()).collect();
        if !locks.is_empty() {
            for (path, holders) in self.processes.holders(&locks) {
                let Some(process) = running.iter().find(|info| holders.contains(&info.key)) else { continue };
                if let Some((root, id)) = split(&path, "presence", ".lock") {
                    found.entry(root).or_default().insert(id, process.clone());
                }
            }
        }
        found
    }

    /// 默认的数据文件夹，以及启动参数中指定的。`--app_data_dir` 可以是名称，相对于 `--gemini_dir`
    fn folders_of(&self, process: &ProcessInfo) -> Vec<PathBuf> {
        let arguments = match self.processes.arguments(process.key) {
            Read::Value(arguments) => arguments,
            _ => vec![],
        };
        let gemini = option(&arguments, "gemini_dir").map(PathBuf::from).filter(|folder| folder.is_absolute()).unwrap_or_else(|| self.gemini.clone());
        let stated = match self.processes.environment(process.key, &["JETSKI_APP_DATA_DIR"]) {
            Read::Value(mut found) => found.remove("JETSKI_APP_DATA_DIR"),
            _ => None,
        };
        let mut folders = data_folders(&gemini);
        folders.extend(option(&arguments, "app_data_dir").into_iter().chain(stated).filter(|folder| !folder.is_empty()).map(|folder| gemini.join(folder)));
        folders
    }
}

/// `<数据文件夹>/<folder>/<对话><suffix>` 中的数据文件夹与对话
fn split(path: &Path, folder: &str, suffix: &str) -> Option<(PathBuf, String)> {
    let id = path.file_name()?.to_str()?.strip_suffix(suffix).filter(|id| id.len() == 36 && uuid::Uuid::parse_str(id).is_ok())?;
    let parent = path.parent().filter(|parent| parent.ends_with(folder))?;
    Some((parent.parent()?.into(), id.into()))
}

// ───────────── 对话 ─────────────

/// 收集子代理时所需的各项
struct Family<'a> {
    root: &'a Path,
    process: &'a ProcessInfo,
    summaries: &'a HashMap<String, Summary>,
    children: &'a HashMap<&'a str, Vec<&'a str>>,
    visited: HashSet<&'a str>,
    agents: Vec<Agent>,
    waiting_for: Option<&'static str>,
}

impl AntigravitySource {
    fn in_folder(&mut self, root: &Path, opened: &HashMap<String, ProcessInfo>, used: &mut HashSet<PathBuf>, now: Millis) -> Vec<Session> {
        let summaries = self.summary(root, opened.keys().cloned().collect());
        // 子代理与上级同属一个进程；其上级也打开着时，归入上级显示
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for (id, summary) in &summaries {
            if let Some(parent) = &summary.parent {
                children.entry(parent).or_default().push(id);
            }
        }
        let mut ids: Vec<&String> = opened.keys().collect();
        ids.sort_unstable();
        let mut sessions = vec![];
        for id in ids {
            let (process, summary) = (&opened[id], summaries.get(id));
            let Some(main) = self.conversation(root, id, used).filter(|main| !main.hidden) else { continue };
            if summary.and_then(|summary| summary.parent.as_ref()).or(main.parent.as_ref()).is_some_and(|parent| opened.contains_key(parent)) {
                continue;
            }
            let own = main.condition(summary, process.started_at);
            let folder = main.folder.clone();
            let mut family = Family { root, process, summaries: &summaries, children: &children, visited: HashSet::from([id.as_str()]), agents: vec![], waiting_for: own.waiting_for };
            self.collect(id, 0, &mut family, used, now);
            let (agents, waiting_for) = (family.agents, family.waiting_for);
            let state = match own.state {
                _ if waiting_for.is_some() => Activity::Waiting,
                Activity::Idle if !agents.is_empty() => Activity::Background,
                state => state,
            };
            let name = summary.and_then(|summary| summary.name.clone()).or(folder).unwrap_or_else(|| recorded!("未命名会话"));
            sessions.push(Session {
                id: id.clone(),
                tool: Tool::Antigravity,
                pid: process.key.pid,
                name: i18n::recorded(&name),
                raw_name: name,
                state,
                label: super::label(state),
                state_since: own.since,
                usage: self.usage(root, id, process, now),
                ultracode: false,
                commands: if state == Activity::Background { own.commands } else { 0 },
                services: 0,
                reason: wait_reason(state, waiting_for),
                openable: false,
                workflows: vec![],
                agents,
                cloud: vec![],
                process: Some(process.key),
                link: None,
                waiting_for: waiting_for.map(str::to_string),
            });
        }
        sessions
    }

    fn collect(&mut self, parent: &str, depth: u32, family: &mut Family, used: &mut HashSet<PathBuf>, now: Millis) {
        let mut found: Vec<(Millis, &str)> = vec![];
        for id in family.children.get(parent).into_iter().flatten() {
            if family.visited.insert(id) {
                if let Some(record) = self.conversation(family.root, id, used) {
                    found.push((record.created.unwrap_or(Millis::MAX), id));
                }
            }
        }
        found.sort_unstable();
        for (_, id) in found {
            let at = family.agents.len();
            self.collect(id, depth + 1, family, used, now);
            let summary = family.summaries.get(id);
            let Some(record) = self.conversations.get(&database(family.root, id)) else { continue };
            let condition = record.condition(summary, family.process.started_at);
            if condition.state == Activity::Waiting {
                family.waiting_for = family.waiting_for.or(condition.waiting_for);
            }
            // 自身已回复完毕、但仍在等待下级代理的，继续保留
            if condition.state == Activity::Idle && family.agents.len() == at {
                continue;
            }
            let title = record.agent_role.clone().or_else(|| record.agent_type.clone()).or_else(|| summary?.agent.clone()).unwrap_or_else(|| unnamed(id));
            let (started_at, last_activity) = (record.created, record.modified);
            let parent = (depth > 0).then(|| parent.to_string());
            let usage = self.usage(family.root, id, family.process, now);
            family.agents.insert(at, Agent { id: id.into(), title, phase: None, usage, started_at, last_activity, parent, depth, outcome: None, ended_at: None });
        }
    }

    fn conversation(&mut self, root: &Path, id: &str, used: &mut HashSet<PathBuf>) -> Option<&Conversation> {
        let path = database(root, id);
        used.insert(path.clone());
        let found = self.conversations.entry(path.clone()).or_insert_with(|| Conversation::new(path));
        found.update().then_some(&*found)
    }
}

fn database(root: &Path, id: &str) -> PathBuf {
    root.join("conversations").join(format!("{id}.db"))
}

// ───────────── 模型 ─────────────

impl AntigravitySource {
    fn usage(&mut self, root: &Path, id: &str, process: &ProcessInfo, now: Millis) -> ModelUse {
        let path = database(root, id);
        let (number, named) = self.conversations.get(&path).map(|record| (record.model, record.named.clone())).unwrap_or_default();
        if let Some((number, name)) = named.clone() {
            self.models.insert(number, name);
        }
        let name = match number {
            Some(number) => self.model_name(number, root, &path, now),
            None => named.map(|(_, name)| name),
        };
        let (model, effort) = split_effort(name.as_deref());
        let effort = effort.or_else(|| if model.is_some() { self.launch_effort(process) } else { None });
        model_use(model, effort)
    }

    /// 首次生成完成之前，对话中只有模型编号；从最近的其他对话中查找其名称。
    fn model_name(&mut self, number: i64, root: &Path, except: &Path, now: Millis) -> Option<String> {
        if let Some(known) = self.models.get(&number) {
            return Some(known.clone());
        }
        if self.attempts.get(&number).is_some_and(|last| (now - last).abs() < 60_000) {
            return None;
        }
        self.attempts.insert(number, now);
        let folder = root.join("conversations");
        let mut recent: Vec<(Millis, PathBuf)> = names(&folder)
            .into_iter()
            .filter(|name| name.ends_with(".db"))
            .map(|name| folder.join(name))
            .filter(|path| path != except)
            .filter_map(|path| Some((Stamp::of(&path)?.modified, path)))
            .collect();
        recent.sort_unstable();
        for (_, path) in recent.iter().rev().take(24) {
            if let Some((found, name)) = Reader::open(path).and_then(|reader| executed_model(&reader)) {
                self.models.entry(found).or_insert(name);
            }
            if let Some(name) = self.models.get(&number) {
                return Some(name.clone());
            }
        }
        None
    }

    fn launch_effort(&mut self, process: &ProcessInfo) -> Option<String> {
        let found = || match self.processes.arguments(process.key) {
            Read::Value(arguments) => option(&arguments, "effort").map(|effort| effort.to_lowercase()),
            _ => None,
        };
        self.efforts.entry(process.key).or_insert_with(found).clone()
    }
}

/// gemini-4-neon-high → gemini-4-neon 与 high
fn split_effort(name: Option<&str>) -> (Option<String>, Option<String>) {
    const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
    match name.and_then(|name| name.rsplit_once('-')) {
        Some((model, effort)) if EFFORTS.contains(&effort) => (Some(model.into()), Some(effort.into())),
        _ => (name.map(str::to_string), None),
    }
}

// ───────────── 摘要 ─────────────

impl AntigravitySource {
    /// 打开着的对话，以及全部仍在运行的子代理
    fn summary(&mut self, root: &Path, opened: HashSet<String>) -> HashMap<String, Summary> {
        let path = root.join("conversation_summaries.db");
        let Some(stamps) = Stamps::of(&path) else { return HashMap::new() };
        let known = self.summaries.get(root);
        if !known.is_some_and(|known| known.stamps == stamps && known.opened == opened) {
            if let Some(rows) = Reader::open(&path).and_then(|reader| read_summaries(&reader, &opened)) {
                self.summaries.insert(root.into(), Summaries { stamps, opened, rows });
            }
        }
        self.summaries.get(root).map(|known| known.rows.clone()).unwrap_or_default()
    }
}

fn read_summaries(reader: &Reader, opened: &HashSet<String>) -> Option<HashMap<String, Summary>> {
    let present = reader.columns("conversation_summaries");
    if !present.contains("conversation_id") {
        return None;
    }
    // 旧版本缺少部分列
    let column = |name: &'static str, missing: &'static str| if present.contains(name) { name } else { missing };
    let nested = ["parent_conversation_id", "status", "not_fully_idle", "killed"].iter().all(|name| present.contains(*name));
    let marks = vec!["?"; opened.len()].join(",");
    let columns = [
        column("title", "''"),
        column("preview", "''"),
        column("workspace_uris", "''"),
        column("status", "''"),
        column("not_fully_idle", "0"),
        column("step_count", "0"),
        column("last_modified_time", "''"),
        column("agent_name", "''"),
        column("parent_conversation_id", "''"),
        column("raw_summary", "NULL"),
    ]
    .join(", ");
    let rest = if nested { " OR (parent_conversation_id <> '' AND killed = 0 AND (status <> 'CASCADE_RUN_STATUS_IDLE' OR not_fully_idle <> 0))" } else { "" };
    let sql = format!("SELECT conversation_id, {columns} FROM conversation_summaries WHERE conversation_id IN ({marks}){rest}");
    let rows = reader.rows(&sql, &opened.iter().map(|id| Value::Text(id.clone())).collect::<Vec<_>>())?;
    let own = |text: Option<&str>| text.map(str::to_string);
    let mut result = HashMap::new();
    for row in &rows {
        let Some(id) = row.text(0) else { continue };
        let folder = || folder_name(serde_json::from_str::<Vec<String>>(row.text(3)?).ok()?.first()?);
        let summary = Summary {
            name: row.text(1).and_then(title).or_else(|| title(row.text(2)?)).or_else(folder),
            parent: own(row.text(9)),
            agent: own(row.text(8)),
            running: ["CASCADE_RUN_STATUS_RUNNING", "CASCADE_RUN_STATUS_CANCELING", "CASCADE_RUN_STATUS_BUSY"].contains(&row.text(4).unwrap_or_default()),
            unsettled: row.integer(5).is_some_and(|value| value != 0),
            steps: row.integer(6).unwrap_or_default(),
            modified: row.text(7).and_then(iso),
            background_tasks: row.bytes(10).and_then(|record| Message(record).integer(&[29])).and_then(|count| count.try_into().ok()).unwrap_or_default(),
        };
        result.insert(id.to_string(), summary);
    }
    Some(result)
}

#[cfg(test)]
mod tests;
