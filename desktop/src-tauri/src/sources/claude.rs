//! Claude Code 的会话、代理与 workflow。全程只读。
//!
//! 数据来源（默认为 `~/.claude`）：
//!
//! | 文件 | 内容 |
//! | --- | --- |
//! | `sessions/<pid>.json` | 存活的会话进程：名称、忙闲状态（只反映回复是否在进行）。同目录的 `.key` 是通信密钥，不得读取 |
//! | `projects/<项目>/<会话>.jsonl` | 对话记录 |
//! | `projects/<项目>/<会话>/subagents/agent-*.{meta.json,jsonl}` | Agent 工具启动的子代理 |
//! | `projects/<项目>/<会话>/subagents/workflows/<运行>/` | workflow 的 journal 与各代理记录 |
//! | `projects/<项目>/<会话>/workflows/<运行>.json` | workflow 结束时才写入 |
//!
//! 桌面版另在其数据目录的 `claude-code-sessions` 中记录会话当前的模型与 effort；云端会话的名称与状态见 [`super::desktop_cache`]。
//! 后台命令不写入以上记录，由会话进程的下级进程得出。

mod records;

use super::desktop_cache::{DesktopCache, Entry};
use super::process::{is_command, Table};
use super::transcript::{first_time, is_true, names, read, lines, json, text, time, Object, Stamp};
use super::{last_component, model_use, wait_reason, Source, DRIFT};
use crate::contract::*;
use crate::sys::{Processes, System};
use crate::{files, i18n, recorded, t};
use records::{Journal, Start, Tail, Transcript};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 进程的启动时间至多比记录中的晚这么多；更晚的，进程号已被其他程序重新使用
const SLACK: Millis = if cfg!(target_os = "linux") { 10_000 } else { 5_000 };

pub struct ClaudeSource {
    processes: Arc<dyn Processes>,
    claude: PathBuf,
    /// 桌面应用可能的数据目录，不论是否存在：应用可能稍后才安装
    desktops: Vec<PathBuf>,
    cache: DesktopCache,
    /// 本轮取得的云端会话；没有派出过云端会话时不必读取
    cloud: Option<HashMap<String, Entry>>,

    projects: HashMap<String, PathBuf>,
    /// 各会话的桌面版记录所在，以及何时查看过
    hosts: HashMap<String, (Millis, Vec<PathBuf>)>,
    objects: HashMap<PathBuf, (Stamp, Arc<Object>)>,
    listings: HashMap<PathBuf, Listing>,
    transcripts: HashMap<PathBuf, Transcript>,
    journals: HashMap<PathBuf, Journal>,
    /// 文件系统不记录创建时间时，取自记录的开头
    created: HashMap<PathBuf, Option<Millis>>,
    flows: HashMap<String, String>,
    attempts: HashMap<String, u32>,
    /// 下级进程是否为会话执行的命令；键含启动时间，进程号重新使用时不会混淆
    commands: HashMap<ProcessKey, bool>,
    services: HashMap<ProcessKey, (Millis, bool)>,
    /// 本轮用到的文件；没有用到的在扫描结束时清除
    touched: HashSet<PathBuf>,
}

/// 文件夹中的名称。没有增减时沿用上次的结果：长会话的代理文件有数百个，每次扫描都列出较慢
struct Listing {
    modified: Millis,
    names: Arc<[String]>,
    /// 已标明结束的代理。其信息整体替换写入，届时文件夹的修改时间随之改变
    done: HashSet<String>,
}

impl ClaudeSource {
    /// folder 为设置中指定的数据文件夹；`None` 时依次为 `CLAUDE_CONFIG_DIR` 与默认位置
    pub fn new(system: &System, folder: Option<PathBuf>) -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        Self::with(system.processes.clone(), folder.unwrap_or_else(|| data_folder(&home)), desktop_folders(&home))
    }

    fn with(processes: Arc<dyn Processes>, claude: PathBuf, desktops: Vec<PathBuf>) -> Self {
        ClaudeSource {
            processes,
            claude,
            cache: DesktopCache::new(desktops.clone()),
            desktops,
            cloud: None,
            projects: HashMap::new(),
            hosts: HashMap::new(),
            objects: HashMap::new(),
            listings: HashMap::new(),
            transcripts: HashMap::new(),
            journals: HashMap::new(),
            created: HashMap::new(),
            flows: HashMap::new(),
            attempts: HashMap::new(),
            commands: HashMap::new(),
            services: HashMap::new(),
            touched: HashSet::new(),
        }
    }
}

impl Source for ClaudeSource {
    fn sessions(&mut self, table: &Table, now: Millis) -> Vec<Session> {
        self.touched.clear();
        self.cloud = None;
        let folder = self.claude.join("sessions");
        let mut listening = None;
        let mut sessions: Vec<Session> = vec![];
        for name in names(&folder).into_iter().filter(|name| name.ends_with(".json")) {
            let Some(session) = self.object(&folder.join(name)).and_then(|record| self.session(&record, table, &mut listening, now)) else { continue };
            // 同一会话偶尔会短暂留下两份记录，保留状态较新的一份
            match sessions.iter_mut().find(|other| other.id == session.id) {
                Some(other) if other.state_since > session.state_since => (),
                Some(other) => *other = session,
                None => sessions.push(session),
            }
        }
        let touched = &self.touched;
        self.objects.retain(|path, _| touched.contains(path));
        self.listings.retain(|path, _| touched.contains(path));
        self.transcripts.retain(|path, _| touched.contains(path));
        self.journals.retain(|path, _| touched.contains(path));
        self.created.retain(|path, _| touched.contains(path));
        let alive = |key: &ProcessKey| table.get(key.pid).is_some_and(|info| info.key == *key);
        self.commands.retain(|key, _| alive(key));
        self.services.retain(|key, _| alive(key));
        sessions
    }
}

/// 正在监听的进程，本轮首次用到时才查询；内层 `None` 为无法得知
type Listening = Option<Option<HashSet<u32>>>;

// ───────────── 会话 ─────────────

impl ClaudeSource {
    fn session(&mut self, record: &Object, table: &Table, listening: &mut Listening, now: Millis) -> Option<Session> {
        // 编号用于拼出路径
        let id = text(record, "sessionId").filter(|id| id.chars().all(|c| c.is_alphanumeric() || "-_".contains(c)))?;
        let process = table.get(record.get("pid")?.as_u64()?.try_into().ok()?)?;
        let started = time(record, "startedAt");
        let start = record.get("procStart").and_then(|value| value.as_str().map(str::to_string).or_else(|| value.as_number().map(|number| number.to_string())));
        // 记录中没有可以核对的内容时，凭启动时间判断：进程号已被其他程序重新使用的，启动时间晚于记录
        let same = self.processes.matches_record(process.key, start.as_deref(), text(record, "pidDomain")).unwrap_or_else(|| started.is_none_or(|at| process.started_at <= at + SLACK));
        if !same {
            return None;
        }
        // Linux 上的启动时间有约一秒误差
        let since = process.started_at - DRIFT;

        let project = self.project(id);
        let host = text(record, "hostSessionId").filter(|host| host.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)));
        let desktop = host.and_then(|host| self.desktop(host, now));
        let desktop = desktop.as_deref();
        let set = |key: &str| desktop.and_then(|record| text(record, key)).map(str::to_string);
        let (mut model, mut effort) = (set("model"), set("effort"));
        let log = project.as_ref().map(|project| project.join(format!("{id}.jsonl")));
        if model.is_none() || effort.is_none() {
            if let Some((log, stamp)) = log.as_deref().and_then(|log| Some((log, Stamp::of(log)?))) {
                let actual = self.tail(log, &stamp);
                (model, effort) = (model.or(actual.model), effort.or(actual.effort));
            }
        }

        let (mut workflows, mut agents) = (vec![], vec![]);
        if let (Some(project), Some(log)) = (&project, &log) {
            let base = project.join(id);
            workflows = self.workflows(&base, log, since);
            agents = self.subagents(&base, since, now);
        }

        let (mut commands, mut services) = (0, 0);
        let (state, label) = match record.get("status").and_then(Value::as_str) {
            Some("busy") => (Activity::Busy, None),
            Some("waiting") => (Activity::Waiting, None),
            Some("idle") | None => {
                // 代理执行的命令同样是会话进程的下级，无法与会话自己的后台命令区分，因此有代理运行时不计
                let quiet = workflows.is_empty() && agents.is_empty();
                if quiet {
                    (commands, services) = self.running(process.key.pid, table, listening, now);
                }
                (if quiet && commands == 0 { Activity::Idle } else { Activity::Background }, None)
            }
            Some(raw) => (Activity::Other, Some(raw.to_string())),
        };
        let folder = text(record, "cwd").and_then(last_component);
        let name = text(record, "name").map(str::to_string).or_else(|| set("title")).or(folder).unwrap_or_else(|| recorded!("未命名会话"));
        let waiting_for = text(record, "waitingFor").map(str::to_string);
        let link = host.map(|host| format!("claude://claude.ai/epitaxy/{host}"));
        Some(Session {
            id: id.into(),
            tool: Tool::Claude,
            pid: process.key.pid,
            name: i18n::recorded(&name),
            raw_name: name,
            state,
            label: label.unwrap_or_else(|| super::label(state)),
            state_since: time(record, "statusUpdatedAt").or(started),
            usage: model_use(model, effort),
            ultracode: desktop.and_then(|record| record.get("sessionSettings")?.as_object()).is_some_and(|settings| is_true(settings, "ultracode")),
            commands,
            services,
            reason: wait_reason(state, waiting_for.as_deref()),
            openable: link.is_some(),
            cloud: desktop.map(|record| self.cloud_tasks(record, now)).unwrap_or_default(),
            workflows,
            agents,
            process: Some(process.key),
            link,
            waiting_for,
        })
    }

    /// 记录中是派出时的标题；现在的名称与状态以桌面应用的缓存为准。已归档的不再列出。
    fn cloud_tasks(&mut self, record: &Object, now: Millis) -> Vec<CloudTask> {
        let Some(tasks) = record.get("cloudSpawnedTasks").and_then(Value::as_array).filter(|tasks| !tasks.is_empty()) else { return vec![] };
        let current = self.cloud.get_or_insert_with(|| self.cache.entries(now));
        let id = |task: &Value| task.get("sessionId").and_then(Value::as_str).map(str::to_string);
        // 缓存只含最近更新的数十个会话。较早派出而已不在其中的，早已结束；最近派出的可能尚未写入，仍然列出
        let seen = tasks.iter().rposition(|task| id(task).and_then(|id| current.get(&id)).is_some_and(|entry| entry.state.is_some() || entry.archived)).unwrap_or(0);
        let valid = |id: &str| id.starts_with("session_") && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        tasks
            .iter()
            .enumerate()
            .filter_map(|(at, task)| {
                let id = id(task).filter(|id| valid(id))?;
                let entry = current.get(&id);
                if entry.is_none() && at < seen || entry.is_some_and(|entry| entry.archived) {
                    return None;
                }
                let title = entry.map(|entry| entry.title.as_str()).or_else(|| task.get("title")?.as_str()).map_or_else(|| recorded!("云端会话"), str::to_string);
                let state = entry.and_then(|entry| entry.state);
                Some(CloudTask { id, title: i18n::recorded(&title), state, label: state.map(super::label).unwrap_or_default() })
            })
            .collect()
    }

    /// 仍在后台执行的命令数，以及其中自身或下级正在监听端口的。后者查询较慢，每条命令每 20 秒至多一次。
    fn running(&mut self, pid: u32, table: &Table, listening: &mut Listening, now: Millis) -> (u32, u32) {
        let (mut commands, mut services) = (0, 0);
        for child in table.children(pid) {
            let known = self.commands.get(&child.key).copied().or_else(|| {
                let found = is_command(&*self.processes, child, now)?;
                self.commands.insert(child.key, found);
                Some(found)
            });
            if known != Some(true) {
                continue;
            }
            commands += 1;
            let service = match self.services.get(&child.key) {
                Some((at, value)) if (now - at).abs() < 20_000 => *value,
                _ => {
                    // 无法得知时一律视为正在监听
                    let value = listening.get_or_insert_with(|| self.processes.listening()).as_ref().is_none_or(|all| table.family(child.key.pid).iter().any(|pid| all.contains(pid)));
                    self.services.insert(child.key, (now, value));
                    value
                }
            };
            services += u32::from(service);
        }
        (commands, services)
    }

    /// 对话记录所在的项目文件夹
    fn project(&mut self, session: &str) -> Option<PathBuf> {
        let name = format!("{session}.jsonl");
        if let Some(known) = self.projects.get(session).filter(|known| Stamp::of(&known.join(&name)).is_some()) {
            return Some(known.clone());
        }
        let root = self.claude.join("projects");
        // 会话移到其他项目后，先前的记录可能仍在，取最近写入的
        let found = names(&root).into_iter().map(|project| root.join(project)).filter_map(|folder| Some((Stamp::of(&folder.join(&name))?.modified, folder))).max()?.1;
        self.projects.insert(session.into(), found.clone());
        Some(found)
    }

    /// 桌面版的记录。同一会话在几个数据目录中都有时取较新的；带 wslConfig、sshConfig 的不在本机，略过。
    fn desktop(&mut self, host: &str, now: Millis) -> Option<Arc<Object>> {
        let known = self.hosts.get(host).filter(|(at, paths)| (now - at).abs() < 60_000 && paths.iter().any(|path| path.is_file())).map(|(_, paths)| paths.clone());
        let paths = known.unwrap_or_else(|| {
            let name = format!("{host}.json");
            let found: Vec<PathBuf> = record_folders(&self.desktops).into_iter().map(|folder| folder.join(&name)).filter(|path| path.is_file()).collect();
            self.hosts.insert(host.into(), (now, found.clone()));
            found
        });
        let mut found: Vec<(Millis, PathBuf)> = paths.into_iter().filter_map(|path| Some((Stamp::of(&path)?.modified, path))).collect();
        found.sort();
        found.into_iter().rev().find_map(|(_, path)| self.object(&path).filter(|record| is_local(record)))
    }
}

/// `~/.claude`，或环境变量指定的位置
pub fn data_folder(home: &Path) -> PathBuf {
    folder_from("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"))
}

pub(super) fn folder_from(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable).map(PathBuf::from).filter(|folder| folder.is_absolute())
}

/// Claude 桌面应用可能的数据目录，不论是否存在。
pub fn desktop_folders(home: &Path) -> Vec<PathBuf> {
    candidates(cfg!(windows), home, folder_from)
}

/// 由商店安装的，其数据目录另在包的文件夹中，外部程序须写明完整的位置
fn candidates(windows: bool, home: &Path, folder: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    if !windows {
        let config = folder("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        return ["Claude", "Claude-3p"].map(|name| config.join(name)).into();
    }
    const PACKAGES: [&str; 2] = ["Claude_pzs8sxrjxfjjc", "AnthropicPBC.Claude_fnn82j28hfe8t"];
    let local = folder("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local"));
    let roaming = folder("APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming"));
    let package = |name: &str| local.join("Packages").join(name).join("LocalCache");
    let mut folders: Vec<PathBuf> = PACKAGES.iter().map(|name| local.join("Claude-Data").join(name.to_lowercase())).collect();
    folders.extend(PACKAGES.iter().map(|name| package(name).join("Roaming").join("Claude")));
    folders.extend([roaming.join("Claude"), local.join("Claude-3p"), package(PACKAGES[0]).join("Local").join("Claude-3p")]);
    folders
}

/// 桌面版记录所在的各文件夹：`claude-code-sessions/<账号>/<组织>`
pub(super) fn record_folders(desktops: &[PathBuf]) -> Vec<PathBuf> {
    let inside = |folder: PathBuf| names(&folder).into_iter().map(move |name| folder.join(name));
    desktops.iter().flat_map(|desktop| inside(desktop.join("claude-code-sessions"))).flat_map(inside).collect()
}

/// 不在 WSL 或另一台电脑上
pub(super) fn is_local(record: &Object) -> bool {
    ["wslConfig", "sshConfig"].iter().all(|key| record.get(*key).is_none_or(Value::is_null))
}

// ───────────── 子代理 ─────────────

impl ClaudeSource {
    fn subagents(&mut self, base: &Path, since: Millis, now: Millis) -> Vec<Agent> {
        let folder = base.join("subagents");
        let (mut found, mut ended) = (Vec::<Agent>::new(), HashSet::new());
        for name in self.listing(&folder).iter() {
            let Some(id) = name.strip_prefix("agent-").and_then(|name| name.strip_suffix(".meta.json")) else { continue };
            if self.listings.get(&folder).is_some_and(|listing| listing.done.contains(name)) {
                continue;
            }
            let (about, path) = (folder.join(name), folder.join(format!("agent-{id}.jsonl")));
            let log = Stamp::of(&path);
            // 会话进程启动之前就停止写入的代理，已随上一个进程结束
            let latest = log.map(|log| log.modified.max(log.created.unwrap_or_default())).or_else(|| Some(Stamp::of(&about)?.modified));
            let Some(latest) = latest.filter(|latest| *latest >= since) else { continue };
            let Some(meta) = self.object(&about) else { continue };
            if is_true(&meta, "finished") || is_true(&meta, "stoppedByUser") {
                if let Some(listing) = self.listings.get_mut(&folder) {
                    listing.done.insert(name.clone());
                }
                continue;
            }
            let tail = log.map(|log| self.tail(&path, &log));
            if tail.as_ref().is_some_and(|tail| tail.interrupted || tail.failed) {
                continue;
            }
            let mut agent = self.agent(id, Some(&meta), tail.as_ref(), log.as_ref().map(|log| (path.as_path(), log)));
            // 个别版本不写 finished 标记：回复已正常结束且不再写入，即视为完成
            if tail.is_some_and(|tail| tail.ended) && now - agent.last_activity.unwrap_or(latest) > 20_000 {
                ended.insert(agent.id.clone());
            }
            agent.parent = text(&meta, "parentAgentId").map(str::to_string);
            agent.started_at = agent.started_at.max(time(&meta, "revivedAt"));
            found.push(agent);
        }
        // 自身已回复完毕、但仍在等待下级代理的，继续保留
        let mut kept: HashSet<String> = found.iter().map(|agent| agent.id.clone()).filter(|id| !ended.contains(id)).collect();
        while let Some(parent) = found.iter().find(|agent| !kept.contains(&agent.id) && found.iter().any(|child| kept.contains(&child.id) && child.parent.as_ref() == Some(&agent.id))) {
            kept.insert(parent.id.clone());
        }
        found.retain(|agent| kept.contains(&agent.id));
        nested(found)
    }

    fn agent(&mut self, id: &str, meta: Option<&Object>, tail: Option<&Tail>, log: Option<(&Path, &Stamp)>) -> Agent {
        let about = |key: &str| meta.and_then(|meta| text(meta, key)).map(str::to_string);
        // 实际请求中的值优先；尚未发出请求时，用启动时指定的值
        let model = tail.and_then(|tail| tail.model.clone()).or_else(|| about("model").filter(|model| model != "inherit"));
        let effort = tail.and_then(|tail| tail.effort.clone()).or_else(|| about("effort"));
        Agent {
            id: id.into(),
            title: about("description").or_else(|| about("agentType")).unwrap_or_else(|| unnamed(id)),
            phase: about("workflowPhase"),
            usage: model_use(model, effort),
            started_at: log.map(|(path, stamp)| self.begun(path, stamp)),
            last_activity: log.map(|(_, stamp)| stamp.modified.max(tail.and_then(|tail| tail.last).unwrap_or_default())),
            parent: None,
            depth: 0,
            outcome: None,
            ended_at: None,
        }
    }

    /// workflow 中的一个代理。名称与阶段以 journal 中的为准
    fn step(&mut self, folder: &Path, start: &Start, tail: Option<&Tail>, log: Option<(&Path, &Stamp)>, outcome: Option<Ending>) -> Agent {
        let meta = self.object(&folder.join(format!("agent-{}.meta.json", start.agent)));
        let mut agent = self.agent(&start.agent, meta.as_deref(), tail, log);
        if let Some(label) = start.label.as_ref().filter(|label| !label.is_empty()) {
            agent.title = label.clone();
        }
        agent.phase = start.phase.clone().or(agent.phase);
        agent.ended_at = outcome.and(log).map(|(_, stamp)| stamp.modified);
        Agent { outcome, ..agent }
    }

    /// 记录的创建时间。文件系统没有这一项时，取其中最早标明的时刻
    fn begun(&mut self, path: &Path, stamp: &Stamp) -> Millis {
        stamp.created.unwrap_or_else(|| {
            self.touched.insert(path.into());
            self.created.entry(path.into()).or_insert_with(|| first_time(path)).unwrap_or(stamp.modified)
        })
    }
}

/// 没有名称的代理
pub(super) fn unnamed(id: &str) -> String {
    t!("代理 {0}", id.chars().take(8).collect::<String>())
}

/// 按启动时间排序，下级代理紧随其上级
fn nested(mut agents: Vec<Agent>) -> Vec<Agent> {
    agents.sort_by(|a, b| (a.started_at.unwrap_or(Millis::MAX), &a.id).cmp(&(b.started_at.unwrap_or(Millis::MAX), &b.id)));
    let ids: HashSet<&str> = agents.iter().map(|agent| agent.id.as_str()).collect();
    let top = |agent: &Agent| agent.parent.as_deref().is_none_or(|parent| !ids.contains(parent));
    let (mut result, mut seen) = (vec![], HashSet::new());
    // 后进先出，因此倒序放入
    let mut waiting: Vec<(&Agent, u32)> = agents.iter().rev().filter(|agent| top(agent)).map(|agent| (agent, 0)).collect();
    while let Some((agent, depth)) = waiting.pop() {
        if !seen.insert(&agent.id) {
            continue;
        }
        result.push(Agent { depth, ..agent.clone() });
        waiting.extend(agents.iter().rev().filter(|child| child.parent.as_ref() == Some(&agent.id)).map(|child| (child, depth + 1)));
    }
    result
}

// ───────────── workflow ─────────────

impl ClaudeSource {
    fn workflows(&mut self, base: &Path, transcript: &Path, since: Millis) -> Vec<Workflow> {
        let root = base.join("subagents").join("workflows");
        let mut found: Vec<Workflow> = self.listing(&root).iter().filter(|run| run.starts_with("wf_")).filter_map(|run| self.workflow(run, &root.join(run), base, transcript, since)).collect();
        found.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
        found
    }

    fn workflow(&mut self, run: &str, folder: &Path, base: &Path, transcript: &Path, since: Millis) -> Option<Workflow> {
        let path = folder.join("journal.jsonl");
        let stamp = Stamp::of(&path).filter(|stamp| stamp.modified.max(stamp.created.unwrap_or_default()) >= since)?;
        // 结果文件在运行结束时写入。之后 journal 又有新内容，说明这次运行已续跑
        let result = Stamp::of(&base.join("workflows").join(format!("{run}.json")));
        if result.is_some_and(|result| stamp.modified <= result.modified + 5000) {
            return None;
        }
        self.touched.insert(folder.into());
        let mut journal = self.journals.remove(folder).unwrap_or_default();
        journal.update(&path, &stamp);

        let log = |agent: &str| folder.join(format!("agent-{agent}.jsonl"));
        // 续跑前遗留的代理没有结束记录，按创建时间排除
        let earliest = since.max(result.map_or(0, |result| result.modified));
        let (mut logs, mut left) = (HashMap::<&str, (Stamp, Millis)>::new(), HashSet::new());
        for start in &journal.starts {
            let path = log(&start.agent);
            let Some(stamp) = Stamp::of(&path) else { continue };
            let begun = self.begun(&path, &stamp);
            if begun >= earliest {
                logs.insert(&start.agent, (stamp, begun));
            } else {
                left.insert(start.agent.as_str());
            }
        }
        let (mut agents, mut settled, mut listed) = (vec![], vec![], HashSet::new());
        for start in &journal.starts {
            if !listed.insert(start.agent.as_str()) {
                continue;
            }
            if let Some(known) = journal.settled.get(&start.agent) {
                agents.push(known.clone());
                continue;
            }
            let path = log(&start.agent);
            if journal.finished.contains(&start.agent) {
                let stamp = Stamp::of(&path);
                let tail = stamp.as_ref().map(|stamp| self.tail(&path, stamp));
                let done = self.step(folder, start, tail.as_ref(), stamp.as_ref().map(|stamp| (path.as_path(), stamp)), Some(Ending::Done));
                settled.push(done.clone());
                agents.push(done);
                continue;
            }
            let (known, failed) = (logs.get(start.agent.as_str()), journal.failed.contains(&start.agent));
            // 没有记录文件的：首次运行中为刚启动；续跑的运行中，或没有标签的，是上次停止时尚在排队、并未启动的代理
            if !failed && known.is_none() && (result.is_some() || start.label.is_none() || left.contains(start.agent.as_str())) {
                continue;
            }
            // 同一步骤已重新启动代理，且本代理在那之前就不再写入：已被取代
            let replaced = known.is_some_and(|(stamp, begun)| {
                journal.starts.iter().filter(|other| other.key == start.key && other.agent != start.agent).filter_map(|other| logs.get(other.agent.as_str())).any(|(_, later)| later > begun && *later >= stamp.modified)
            });
            if replaced {
                continue;
            }
            let tail = known.map(|(stamp, _)| self.tail(&path, stamp));
            if !failed && tail.as_ref().is_some_and(|tail| tail.interrupted) {
                continue;
            }
            let outcome = if failed { Some(Ending::Failed) } else { tail.as_ref().filter(|tail| tail.failed).map(|_| Ending::Limited) };
            agents.push(self.step(folder, start, tail.as_ref(), known.map(|(stamp, _)| (path.as_path(), stamp)), outcome));
        }
        let count = |outcome| agents.iter().filter(|agent: &&Agent| agent.outcome == Some(outcome)).count() as u32;
        let first = logs.values().map(|(_, begun)| *begun).min();
        let started_at = match result {
            None => Stamp::of(folder).and_then(|stamp| stamp.created).or(first),
            Some(_) => first,
        };
        let workflow = Workflow {
            id: run.into(),
            name: self.workflow_name(run, base, transcript),
            uses: super::tally(super::running(&agents)),
            finished: count(Ending::Done),
            failed: count(Ending::Failed),
            limited: count(Ending::Limited),
            agents,
            started_at,
        };
        journal.settled.extend(settled.into_iter().map(|agent| (agent.id.clone(), agent)));
        self.journals.insert(folder.into(), journal);
        Some(workflow)
    }

    /// 脚本通常另存为 `workflows/scripts/<名称>-<运行>.js`；以 scriptPath 启动的没有副本，名称取自对话记录中的启动结果。
    fn workflow_name(&mut self, run: &str, base: &Path, transcript: &Path) -> String {
        if let Some(known) = self.flows.get(run) {
            return known.clone();
        }
        let (folder, suffix) = (base.join("workflows"), format!("-{run}.js"));
        let mut name = names(&folder.join("scripts")).iter().find_map(|name| name.strip_suffix(&suffix)).map(str::to_string);
        name = name.or_else(|| text(&files::object(&folder.join(format!("{run}.json")))?, "workflowName").map(str::to_string));
        if name.is_none() {
            // 刚启动时启动结果可能尚未写入，因此允许重试数次
            let attempts = self.attempts.entry(run.into()).or_default();
            if *attempts < 5 {
                *attempts += 1;
                name = launched_name(run, transcript);
            }
        }
        if let Some(name) = &name {
            self.flows.insert(run.into(), name.clone());
        }
        name.unwrap_or_else(|| run.into())
    }
}

/// 由末尾向前查找，至多 128 MB
fn launched_name(run: &str, transcript: &Path) -> Option<String> {
    const CHUNK: u64 = 16 << 20;
    let marker = format!("\"runId\":\"{run}\"");
    let mut end = Stamp::of(transcript)?.size;
    for _ in 0..8 {
        let start = end.saturating_sub(CHUNK);
        let bytes = read(transcript, start, end)?;
        let found = lines(&bytes, start > 0).0.into_iter().rev().filter(|line| line.contains(&marker)).find_map(|line| text(json(line)?.get("toolUseResult")?.as_object()?, "workflowName").map(str::to_string));
        if found.is_some() || start == 0 {
            return found;
        }
        // 相邻两段重叠 1 MB，避免目标行恰好被切断
        end = start + (1 << 20);
    }
    None
}

// ───────────── 缓存 ─────────────

impl ClaudeSource {
    fn listing(&mut self, folder: &Path) -> Arc<[String]> {
        let Some(modified) = Stamp::of(folder).map(|stamp| stamp.modified) else { return Arc::new([]) };
        self.touched.insert(folder.into());
        if let Some(known) = self.listings.get(folder).filter(|known| known.modified == modified) {
            return known.names.clone();
        }
        let names: Arc<[String]> = names(folder).into();
        // 刚刚改动过的，同一时刻可能还有后续改动，下次重新列出
        let settled = crate::demo::now() - modified > 1000;
        self.listings.insert(folder.into(), Listing { modified: if settled { modified } else { Millis::MIN }, names: names.clone(), done: HashSet::new() });
        names
    }

    /// 正在写入、暂时无法解析时沿用上次的内容
    fn object(&mut self, path: &Path) -> Option<Arc<Object>> {
        let stamp = Stamp::of(path)?;
        self.touched.insert(path.into());
        let known = self.objects.get(path);
        if let Some((_, value)) = known.filter(|(known, _)| *known == stamp) {
            return Some(value.clone());
        }
        let Some(value) = files::object(path) else { return known.map(|(_, value)| value.clone()) };
        let value = Arc::new(value);
        self.objects.insert(path.into(), (stamp, value.clone()));
        Some(value)
    }

    fn tail(&mut self, path: &Path, stamp: &Stamp) -> Tail {
        self.touched.insert(path.into());
        self.transcripts.entry(path.into()).or_default().update(path, stamp).clone()
    }
}

#[cfg(test)]
mod tests;
