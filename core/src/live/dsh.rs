//! DeepSeek Harness。每个会话一个文件夹：`<数据文件夹>/sessions/<项目>/<会话>`，记录在其中的 `session.v4.jsonl.zstd`，
//! 只追加，每写一批即增加一个独立的 zstd 帧；关闭压缩时为 `session.v4.jsonl`。子代理与附带的对话也各有一份，在开头写明上级。
//!
//! 会话开着期间，执行它的进程以可写方式打开着其中的 `session.lock` 并加锁，由此得知哪些会话开着、属于哪个进程。绝不能加锁：
//! 对方会以为会话正由别处执行而报错。Windows 上改用内核对象，没有这个文件，因此由文件夹与时间推断，见 [`opened`]。
//!
//! 各轮的开始与结束、授权的请求与答复、工具的调用与结果都有记录，至多迟 0.2 秒写入。

use super::transcript::{field, json, lines, names, read, text, Object, Stamp};
use super::{same_folder, Agent, Millis, Process, Session, State, View, Waiting};
use crate::services::session_usage_dsh::{scan_zstd_frames, ZSTD_MAGIC};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 只看近期有改动的会话
const RECENT: Millis = 3 * 24 * 3600 * 1000;
/// 没有锁文件时，由网页版或桌面版执行的会话，多久以内有改动的视为开着
const LATELY: Millis = 3600 * 1000;
/// 文件夹在此时长以内有改动的，再次列出：同一时刻可能又有新的文件，而修改时间不变
const FRESH: Millis = 3000;
/// 每次读取的长度。记录可能有数百 MB，不能整体载入
const WINDOW: u64 = 4 << 20;
/// 桌面版，以及 Python 软件包中附带的程序
const NAMES: [&str; 6] =
    ["dsh", "deepseek harness", "deepseek-harness", "deepseek-harness-sdk-runtime-linux-x64", "deepseek-harness-sdk-runtime-linux-arm64", "deepseek-harness-sdk-runtime-win-x64"];
const LOCK: &str = "session.lock";

/// 各文件夹中的名称；文件夹没有改动时不必再次列出
type Listed = HashMap<PathBuf, (Stamp, Arc<Vec<String>>)>;

#[derive(Default)]
pub struct Dsh {
    folders: Listed,
    logs: HashMap<PathBuf, Log>,
}

/// 近期有改动的会话
struct File {
    path: PathBuf,
    stamp: Stamp,
    /// 有锁文件，不论是否有进程打开着它
    locked: bool,
}

/// 开着的会话
struct Open<'a> {
    id: String,
    process: &'a Process,
    record: &'a Record,
}

impl super::Reader for Dsh {
    fn sessions(&mut self, view: &View) -> Vec<Session> {
        // 以 npm 安装的，脚本为 bin 中名为 dsh 的链接；npx、Windows 与桌面版则为软件包中的文件
        let running = view.running(&NAMES, |path| path.ends_with("/dsh") || path.contains("/dsh/") || path.contains("/dsh-desktop-host/"));
        if running.is_empty() {
            *self = Self::default();
            return vec![];
        }
        let mut roots: Vec<(PathBuf, Vec<&Process>)> = vec![];
        for process in running {
            let root = root(view, process);
            match roots.iter_mut().find(|(known, _)| *known == root) {
                Some((_, processes)) => processes.push(process),
                None => roots.push((root, vec![process])),
            }
        }
        let (mut known, mut used, mut sessions) = (std::mem::take(&mut self.folders), HashSet::new(), vec![]);
        for (root, running) in &roots {
            let files = self.recent(root, &mut known, view.now);
            let locks: Vec<PathBuf> = files.iter().filter(|file| file.locked).map(|file| file.path.with_file_name(LOCK)).collect();
            let holders = view.holders(&locks, running);
            let earliest = running.iter().map(|process| process.started).min().unwrap_or(0);
            let mut owned: Vec<(File, Option<&Process>)> = vec![];
            for file in files {
                let owner = holders.get(&file.path.with_file_name(LOCK)).and_then(|pids| running.iter().copied().find(|process| pids.contains(&process.pid)));
                if owner.is_some() || !file.locked && file.stamp.modified >= earliest {
                    self.logs.entry(file.path.clone()).or_default().update(&file.path, &file.stamp);
                    used.insert(file.path.clone());
                    owned.push((file, owner));
                }
            }
            sessions.extend(list(&opened(view, running, owned, &self.logs)));
        }
        self.logs.retain(|path, _| used.contains(path));
        sessions
    }
}

fn root(view: &View, process: &Process) -> PathBuf {
    let home = match view.environment(process, "DSH_HOME").filter(|path| !path.trim().is_empty()) {
        Some(path) if Path::new(&path).is_absolute() => path.into(),
        Some(path) => match path.strip_prefix("~/") {
            Some(rest) => view.home.join(rest),
            None => view.folder(process).unwrap_or_default().join(path),
        },
        None => view.home.join(".dsh"),
    };
    home.join("sessions")
}

impl Dsh {
    fn recent(&mut self, root: &Path, known: &mut Listed, now: Millis) -> Vec<File> {
        let mut files = vec![];
        for project in self.names(root, known, now).iter() {
            let project = root.join(project);
            for session in self.names(&project, known, now).iter() {
                let folder = project.join(session);
                let names = self.names(&folder, known, now);
                // 格式更新后，旧的文件仍留在原处
                let Some(path) = names.iter().filter_map(|name| Some((version(name)?, name))).max().map(|(_, name)| folder.join(name)) else { continue };
                if let Some(stamp) = Stamp::of(&path).filter(|stamp| now - stamp.modified < RECENT) {
                    files.push(File { path, stamp, locked: names.iter().any(|name| name == LOCK) });
                }
            }
        }
        files
    }

    /// known 为上次列出的，仍然有效的移入 self.folders，其余的随之丢弃
    fn names(&mut self, folder: &Path, known: &mut Listed, now: Millis) -> Arc<Vec<String>> {
        let Some(stamp) = Stamp::of(folder) else { return Arc::default() };
        let kept = known.remove(folder).filter(|(before, _)| *before == stamp && now - stamp.modified >= FRESH);
        let names = kept.map_or_else(|| Arc::new(names(folder)), |(_, names)| names);
        self.folders.insert(folder.into(), (stamp, names.clone()));
        names
    }
}

/// session.jsonl 为最早的格式，其后为 session.v1.jsonl、session.v2.jsonl……；写到一半的另有后缀，不在其中
fn version(name: &str) -> Option<u32> {
    let rest = name.strip_suffix(".zstd").unwrap_or(name).strip_prefix("session.")?.strip_suffix("jsonl")?;
    if rest.is_empty() { Some(0) } else { rest.strip_prefix('v')?.strip_suffix('.')?.parse().ok() }
}

// ───────────── 打开着的会话 ─────────────

/// 各会话由哪个进程执行。没有锁文件的，取最近一次写入之前启动的进程：与会话在同一文件夹中的优先，且每个进程只对应最近的一个会话；
/// 其次为网页版与桌面版，它们执行各处的会话。正在执行的一律列出
fn opened<'a>(view: &View, running: &[&'a Process], mut files: Vec<(File, Option<&'a Process>)>, logs: &'a HashMap<PathBuf, Log>) -> Vec<Open<'a>> {
    let serves = |process: &Process| {
        let server = |argument: &String| argument == "web" || argument == "--profile=web" || argument.replace('\\', "/").contains("/dsh-desktop-host/");
        view.arguments(process).iter().any(server)
    };
    let unknown = files.iter().any(|(_, owner)| owner.is_none());
    let (servers, direct): (Vec<&Process>, Vec<&Process>) = running.iter().copied().filter(|_| unknown).partition(|process| serves(process));
    files.sort_by_key(|(file, _)| Reverse(file.stamp.modified));
    let mut taken = HashSet::new();
    let mut open = vec![];
    for (file, owner) in files {
        let Some(record) = logs.get(&file.path).map(|log| &log.record) else { continue };
        let early = |process: &&&Process| process.started <= file.stamp.modified;
        let busy = |process: &Process| record.running(process).is_some();
        let within = |process: &&&Process| view.folder(process).zip(record.folder.as_deref()).is_some_and(|(here, folder)| same_folder(&here, Path::new(folder)));
        let nearest = || {
            let process = direct.iter().filter(early).filter(within).max_by_key(|process| process.started).copied()?;
            let first = !record.nested && taken.insert(process.pid);
            (first || busy(process)).then_some(process)
        };
        let server = || {
            let process = servers.iter().filter(early).max_by_key(|process| process.started).copied()?;
            (view.now - file.stamp.modified < LATELY || busy(process)).then_some(process)
        };
        let Some(process) = owner.or_else(nearest).or_else(server) else { continue };
        // 与用量统计一致，以文件夹的名称为编号
        let Some(id) = file.path.parent().and_then(Path::file_name) else { continue };
        open.push(Open { id: id.to_string_lossy().into_owned(), process, record });
    }
    open
}

fn list(open: &[Open]) -> Vec<Session> {
    let mut children: HashMap<&str, Vec<&Open>> = HashMap::new();
    for child in open.iter().filter(|child| child.record.nested) {
        children.entry(child.record.parent.as_deref().unwrap_or_default()).or_default().push(child);
    }
    children.values_mut().for_each(|below| below.sort_by_key(|child| Reverse(child.record.created)));
    // 取出后不再留下：编号出自文件，万一重复，也不会循环往复
    let mut below = |parent: &Open| children.remove(parent.record.id.as_str()).unwrap_or_default();

    let mut sessions = vec![];
    for main in open.iter().filter(|main| !main.record.nested) {
        let record = main.record;
        let own = record.running(main.process);
        let mut waiting = own.and_then(|_| record.waiting());
        let mut agents: Vec<Agent> = vec![];
        let mut queue: Vec<(&Open, &Open, u32)> = below(main).into_iter().map(|child| (child, main, 0)).collect();
        while let Some((child, parent, depth)) = queue.pop() {
            // 自身已结束的，下级仍可能在运行，此时将下级归于再上一级
            let started = child.record.running(child.process);
            let next = if started.is_some() { (child, depth + 1) } else { (parent, depth) };
            queue.extend(below(child).into_iter().map(|below| (below, next.0, next.1)));
            if started.is_none() {
                continue;
            }
            waiting = waiting.or_else(|| child.record.waiting());
            agents.push(Agent {
                id: child.id.clone(),
                title: child.record.label.clone().or_else(|| child.record.title()),
                // 未另行指定的，与上级相同
                kind: child.record.preset.clone().filter(|preset| parent.record.preset.as_ref() != Some(preset)),
                model: child.record.model.clone(),
                effort: child.record.effort.clone(),
                started,
                active: Some(child.record.active),
                parent: (depth > 0).then(|| parent.id.clone()),
                depth,
            });
        }
        // 网页版一打开就建立一个空白的会话，它自己也不列出
        if !record.begun && agents.is_empty() {
            continue;
        }
        // 前台执行的命令也记作任务
        let commands = if own.is_some() { 0 } else { record.jobs.iter().filter(|(_, since)| *since >= main.process.started).count() as u32 };
        let ended = record.ended.or(Some(record.active));
        let (state, since) = match waiting {
            Some((_, since)) => (State::Waiting, Some(since)),
            None if own.is_some() => (State::Busy, own),
            None if !agents.is_empty() || commands > 0 => (State::Background, ended),
            None => (State::Idle, ended),
        };
        sessions.push(Session {
            id: main.id.clone(),
            pid: main.process.pid,
            title: record.title(),
            folder: record.folder.clone(),
            state,
            since,
            model: record.model.clone(),
            effort: record.effort.clone(),
            waiting: waiting.map(|(reason, _)| reason),
            commands,
            agents,
            ..Session::default()
        });
    }
    sessions
}

// ───────────── 记录 ─────────────

/// 一份记录读到何处
#[derive(Default)]
struct Log {
    stamp: Option<Stamp>,
    /// 最后一个完整的帧或行之后
    offset: u64,
    record: Record,
}

impl Log {
    /// 只读新增的部分；末尾写到一半的留待下次。读不到时沿用上次的结果
    fn update(&mut self, path: &Path, stamp: &Stamp) {
        if self.stamp.as_ref() == Some(stamp) {
            return;
        }
        if self.stamp.is_some_and(|before| before.identity != stamp.identity) || stamp.size < self.offset {
            *self = Self::default();
        }
        let compressed = path.extension().is_some_and(|extension| extension == "zstd");
        let mut window = WINDOW;
        while self.offset < stamp.size {
            let end = stamp.size.min(self.offset + window);
            let Some(bytes) = read(path, self.offset, end) else { return };
            // 写入失败时，对方会截去这一批再写。若读过的部分也在其中，此处就不是一帧的开头，须从头读起
            if compressed && self.offset > 0 && bytes.len() >= 4 && !bytes.starts_with(&ZSTD_MAGIC.to_le_bytes()) {
                *self = Self::default();
                continue;
            }
            let used = if compressed { self.record.frames(&bytes) } else { self.record.lines(&bytes) };
            self.offset += used;
            if used == 0 {
                if end == stamp.size {
                    break;
                }
                window *= 4;
            }
        }
        self.stamp = Some(*stamp);
    }
}

#[derive(Default)]
struct Record {
    /// 开头写明的编号，下级以此指明上级
    id: String,
    parent: Option<String>,
    /// 子代理，或附带的对话；都归于上级，不单独列出
    nested: bool,
    preset: Option<String>,
    created: Millis,
    folder: Option<String>,
    title: Option<String>,
    /// 首条消息，用于没有标题时
    message: Option<String>,
    /// 派出子代理时的说明
    label: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    /// 本轮与压缩开始的时刻，结束后没有
    turn: Option<Millis>,
    compacting: Option<Millis>,
    /// 最近一次结束的时刻
    ended: Option<Millis>,
    /// 是否有过任何一轮
    begun: bool,
    /// 尚未答复的授权请求、提问，尚未结束的任务，以及各自开始的时刻
    approvals: Vec<(String, Millis)>,
    questions: Vec<(String, Millis)>,
    jobs: Vec<(String, Millis)>,
    /// 最近一条记录的时刻
    active: Millis,
}

impl Record {
    /// 完整的各帧占用的字节数。内容损坏的帧略去
    fn frames(&mut self, bytes: &[u8]) -> u64 {
        let (frames, _) = scan_zstd_frames(bytes);
        for (start, end) in &frames {
            if let Ok(text) = zstd::stream::decode_all(&bytes[*start..*end]) {
                self.lines(&text);
            }
        }
        frames.last().map_or(0, |(_, end)| *end as u64)
    }

    fn lines(&mut self, bytes: &[u8]) -> u64 {
        let (lines, used) = lines(bytes, false);
        lines.into_iter().for_each(|line| self.take(line));
        used
    }

    /// 类型与时刻在一行的开头。工具的参数与结果可能很长，用不到的不解析
    fn take(&mut self, line: &str) {
        let Some(kind) = line.strip_prefix(r#"{"type":""#).and_then(|rest| rest.split('"').next()) else { return };
        if kind == "session" {
            return json(line).iter().for_each(|header| self.head(header));
        }
        let Some(time) = field(line, r#""time":"#).and_then(|time| time.parse::<Millis>().ok()) else { return };
        self.active = time;
        let data = || match json(line)?.remove("data")? {
            Value::Object(data) => Some(data),
            _ => None,
        };
        let string = |key: &str| data().and_then(|data| text(&data, key).map(str::to_string));
        match kind {
            "turn/start" | "turn/end" => {
                (self.turn, self.begun) = ((kind == "turn/start").then_some(time), true);
                self.ended = self.turn.is_none().then_some(time).or(self.ended);
                self.approvals.clear();
                self.questions.clear();
            }
            "compaction/start" => self.compacting = Some(time),
            "compaction/end" => (self.compacting, self.ended) = (None, Some(time)),
            "approval/asked" => self.approvals.extend(string("id").map(|id| (id, time))),
            "approval/decided" => settle(&mut self.approvals, string("id")),
            // 提交计划也是提出请求，由用户批准
            "tool/call" | "tool/ptc-dispatch-start" => {
                let id = || string(if kind == "tool/call" { "callId" } else { "subCallId" });
                match field(line, r#""name":""#) {
                    Some("ask_user_question") => self.questions.extend(id().map(|id| (id, time))),
                    Some("exit_plan_mode") => self.approvals.extend(id().map(|id| (id, time))),
                    _ => {}
                }
            }
            "tool/result" | "tool/ptc-dispatch" if !self.questions.is_empty() || !self.approvals.is_empty() => {
                let id = data().and_then(|data| text(&data, "subCallId").or_else(|| data.get("message")?["toolCallId"].as_str()).map(str::to_string));
                settle(&mut self.questions, id.clone());
                settle(&mut self.approvals, id);
            }
            // 由其他会话分出的，开头有对方的任务
            "job/registered" if string("owner").as_ref() == Some(&self.id) => self.jobs.extend(string("jobId").map(|id| (id, time))),
            "job/settled" => settle(&mut self.jobs, string("jobId")),
            "model/selection" => data().iter().for_each(|data| self.choose(data)),
            "request/header" => data().as_ref().and_then(|data| data.get("header")?.get("config")?.as_object()).into_iter().for_each(|config| self.choose(config)),
            "session/title" => self.title = string("title").or(self.title.take()),
            "subagent/descriptor" => self.label = string("label").or(self.label.take()),
            "workspace-root/change" => self.folder = string("cwd").or(self.folder.take()),
            "user/message" if self.message.is_none() => self.message = data().and_then(|data| said(&data)),
            _ => {}
        }
    }

    fn head(&mut self, header: &Object) {
        let string = |key: &str| text(header, key).map(str::to_string);
        self.id = string("id").unwrap_or_default();
        self.parent = string("parentSession");
        self.nested = ["subagent", "side"].contains(&text(header, "origin").unwrap_or_default()) || header.get("delegationDepth").and_then(Value::as_u64).unwrap_or(0) > 0;
        (self.preset, self.folder) = (string("agentPreset"), string("cwd"));
        self.created = header.get("createdAt").and_then(Value::as_i64).unwrap_or(0);
        self.active = self.created;
    }

    fn choose(&mut self, config: &Object) {
        if let Some(model) = text(config, "model") {
            (self.model, self.effort) = (Some(model.into()), text(config, "reasoningEffort").map(str::to_string));
        }
    }

    /// 正在执行时，开始的时刻。进程意外退出后，记录停在一轮之中，因此进程启动之前开始的不算在内
    fn running(&self, process: &Process) -> Option<Millis> {
        self.turn.or(self.compacting).filter(|since| *since >= process.started - super::SETTLED)
    }

    fn waiting(&self) -> Option<(Waiting, Millis)> {
        let first = |list: &[(String, Millis)], reason: Waiting| list.first().map(|(_, since)| (reason, *since));
        first(&self.approvals, Waiting::Permission).or_else(|| first(&self.questions, Waiting::Question))
    }

    fn title(&self) -> Option<String> {
        self.title.clone().or_else(|| self.message.clone())
    }
}

fn settle(list: &mut Vec<(String, Millis)>, id: Option<String>) {
    list.retain(|(known, _)| Some(known) != id.as_ref());
}

/// 用户发出的文字的开头；自动附上的内容也记作用户的消息，以来源区分
fn said(message: &Object) -> Option<String> {
    if message.get("source")?["kind"] != "user" {
        return None;
    }
    let text = message.get("content")?.as_array()?.iter().find_map(|part| part["text"].as_str().map(str::trim).filter(|text| !text.is_empty()))?;
    Some(text.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Machine, Place};
    use super::super::transcript::testing::bytes_read;
    use super::*;
    use serde_json::json;
    use std::io::Write;

    /// 以 npm 安装的
    const CLI: [&str; 3] = ["node", "/opt/bin/dsh", "headless"];
    const WEB: [&str; 3] = ["node", "/opt/lib/node_modules/@deepseek-ai/dsh/lib/bin.js", "web"];

    struct Bench {
        place: Place,
        machine: Machine,
        reader: Dsh,
        now: Millis,
    }

    /// 与实际写入的一致：带校验和的一帧
    fn frame(text: &str) -> Vec<u8> {
        let mut encoder = zstd::stream::Encoder::new(vec![], 3).unwrap();
        encoder.include_checksum(true).unwrap();
        encoder.write_all(text.as_bytes()).unwrap();
        encoder.finish().unwrap()
    }

    impl Bench {
        fn new() -> Self {
            Bench { place: Place::new(), machine: Machine::default(), reader: Dsh::default(), now: chrono::Utc::now().timestamp_millis() }
        }

        fn at(&self, ago: i64) -> Millis {
            self.now - ago * 1000
        }

        fn folder(&self, id: &str) -> PathBuf {
            self.place.join(".dsh/sessions/--work--").join(id)
        }

        fn log(&self, id: &str) -> PathBuf {
            self.folder(id).join("session.v4.jsonl.zstd")
        }

        /// 建立会话；more 为开头另有的项。类型写在最前，与实际一致
        fn create(&self, id: &str, more: &str) {
            std::fs::create_dir_all(self.folder(id)).unwrap();
            std::fs::write(self.folder(id).join(LOCK), "").unwrap();
            let header = format!("{{\"type\":\"session\",\"version\":4,\"id\":\"{id}\",\"createdAt\":{},\"cwd\":\"/work\",\"isSeeded\":false,\"delegationDepth\":0{more}}}\n", self.at(300));
            std::fs::write(self.log(id), frame(&header)).unwrap();
        }

        /// 派出的子代理。开头重复的项以后写的为准
        fn child(&self, id: &str, parent: &str, preset: &str, label: &str, created: i64) {
            let created_at = self.at(created);
            self.create(id, &format!(",\"parentSession\":\"{parent}\",\"origin\":\"subagent\",\"delegationDepth\":1,\"agentPreset\":\"{preset}\",\"createdAt\":{created_at}"));
            self.append(id, &[("subagent/descriptor", created, json!({ "version": 3, "mode": "continuable", "label": label })), ("turn/start", created, json!({ "turn": 1 }))]);
        }

        fn lines(&self, events: &[(&str, i64, Value)]) -> String {
            events.iter().map(|(kind, ago, data)| format!("{{\"type\":\"{kind}\",\"seq\":1,\"time\":{},\"data\":{data}}}\n", self.at(*ago))).collect()
        }

        /// 写入一批记录；各项为类型、多少秒之前与内容
        fn append(&self, id: &str, events: &[(&str, i64, Value)]) -> u64 {
            let bytes = frame(&self.lines(events));
            std::fs::OpenOptions::new().append(true).open(self.log(id)).unwrap().write_all(&bytes).unwrap();
            bytes.len() as u64
        }

        /// 提问后的一轮
        fn turn(&self, id: &str, text: &str, ago: i64) {
            self.append(id, &[
                ("turn/start", ago, json!({ "turn": 1 })),
                ("user/message", ago, json!({ "content": [{ "type": "text", "text": "<system-reminder>" }], "source": { "kind": "runtime-context" } })),
                ("user/message", ago, json!({ "content": [{ "type": "text", "text": text }], "source": { "kind": "user" } })),
                ("request/header", ago, json!({ "header": { "config": { "provider": "x", "model": "m1", "reasoningEffort": "high" }, "tools": [{ "name": "ask_user_question" }] } })),
            ]);
        }

        fn end(&self, id: &str, ago: i64) {
            self.append(id, &[("turn/end", ago, json!({ "turn": 1, "reason": { "kind": "completed" } }))]);
        }

        /// ago 为多少秒之前启动；holds 为它执行的会话
        fn process(&mut self, pid: u32, arguments: &[&str], folder: &str, ago: i64, holds: &[&str]) {
            let files = holds.iter().map(|id| self.folder(id).join(LOCK)).collect();
            self.machine.add(pid, arguments, folder, self.at(ago), files);
        }

        fn scan(&mut self) -> Vec<Session> {
            let mut found = self.machine.scan(&mut self.reader, &self.place, self.now);
            found.sort_by(|a, b| a.id.cmp(&b.id));
            found
        }

        fn ids(&mut self) -> Vec<String> {
            self.scan().into_iter().map(|session| session.id).collect()
        }

        fn state(&mut self) -> (State, Option<Waiting>, Option<Millis>) {
            let found = self.scan();
            assert_eq!(found.len(), 1);
            (found[0].state, found[0].waiting, found[0].since)
        }
    }

    #[test]
    fn lists_the_sessions_held_by_a_process() {
        let mut bench = Bench::new();
        for id in ["a", "b", "closed"] {
            bench.create(id, "");
            bench.turn(id, " 整理文件\n第二行", 60);
            bench.end(id, 50);
        }
        bench.create("blank", "");
        assert!(bench.scan().is_empty());
        bench.process(10, &WEB, "/", 600, &["a", "b", "blank"]);
        let found = bench.scan();
        assert_eq!(found.iter().map(|session| (session.id.as_str(), session.pid)).collect::<Vec<_>>(), [("a", 10), ("b", 10)], "已关闭的与空白的不列出");
        let first = &found[0];
        assert_eq!((first.state, first.since, first.folder.as_deref(), first.model.as_deref(), first.effort.as_deref()), (State::Idle, Some(bench.at(50)), Some("/work"), Some("m1"), Some("high")));
        assert_eq!(first.title.as_deref(), Some("整理文件\n第二行"));
        bench.append("a", &[
            ("session/title", 40, json!({ "title": "整理", "source": { "kind": "fallback" } })),
            ("session/title", 39, json!({ "title": "整理文件夹", "source": { "kind": "user" } })),
            ("model/selection", 38, json!({ "provider": "x", "model": "m2" })),
            ("workspace-root/change", 37, json!({ "cwd": "/moved" })),
        ]);
        let first = &bench.scan()[0];
        assert_eq!((first.title.as_deref(), first.model.as_deref(), first.effort.as_deref(), first.folder.as_deref()), (Some("整理文件夹"), Some("m2"), None, Some("/moved")));
        // 沿用已列出的名称时，新建的会话仍能得知
        bench.now += 10_000;
        assert_eq!((bench.ids(), bench.ids()), (vec!["a".to_string(), "b".into()], vec!["a".to_string(), "b".into()]));
        bench.create("c", "");
        bench.turn("c", "开始", 5);
        bench.machine.clear();
        bench.process(12, &CLI, "/work", 60, &["c"]);
        assert_eq!(bench.ids(), ["c"]);
        bench.machine.clear();
        assert!(bench.scan().is_empty() && bench.reader.logs.is_empty() && bench.reader.folders.is_empty());
    }

    #[test]
    fn tells_waiting_from_running() {
        let mut bench = Bench::new();
        bench.create("a", "");
        bench.process(10, &CLI, "/work", 600, &["a"]);
        bench.turn("a", "开始", 60);
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(60))));
        let call = |id: &str, name: &str| json!({ "turn": 1, "callId": id, "name": name, "arguments": "{\"name\":\"ask_user_question\"}" });
        let result = |id: &str| json!({ "turn": 1, "message": { "role": "tool", "toolCallId": id, "content": [] } });
        // 其他工具执行得再久，也不当作等待处理
        bench.append("a", &[("tool/call", 55, call("c1", "bash"))]);
        assert_eq!(bench.state().0, State::Busy);
        bench.append("a", &[("approval/asked", 50, json!({ "id": "p1", "toolName": "bash", "callId": "c1" })), ("tool/call", 49, call("c2", "read"))]);
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Permission), Some(bench.at(50))));
        bench.append("a", &[("approval/decided", 45, json!({ "id": "p1", "outcome": "allowed-once" }))]);
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(60))));
        bench.append("a", &[("tool/result", 44, result("c1")), ("tool/call", 40, call("c3", "ask_user_question"))]);
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Question), Some(bench.at(40))));
        bench.append("a", &[("tool/result", 39, result("c2"))]);
        assert_eq!(bench.state().1, Some(Waiting::Question));
        bench.append("a", &[("tool/result", 35, result("c3"))]);
        assert_eq!(bench.state().0, State::Busy);
        // 由程序代为调用的
        bench.append("a", &[("tool/ptc-dispatch-start", 34, json!({ "parentCallId": "c4", "subCallId": "c4:ptc:1", "name": "ask_user_question", "arguments": {} }))]);
        assert_eq!(bench.state().1, Some(Waiting::Question));
        bench.append("a", &[("tool/ptc-dispatch", 33, json!({ "parentCallId": "c4", "subCallId": "c4:ptc:1", "name": "ask_user_question", "content": [] }))]);
        assert_eq!(bench.state().0, State::Busy);
        // 提交计划后，等待批准；中止一轮时可能没有答复
        bench.append("a", &[("tool/call", 30, call("c5", "exit_plan_mode"))]);
        assert_eq!(bench.state().1, Some(Waiting::Permission));
        bench.end("a", 20);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(20))));
        // 两轮之间压缩上下文
        bench.append("a", &[("compaction/start", 15, json!({ "compactionId": "k", "turn": null }))]);
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(15))));
        bench.append("a", &[("compaction/end", 10, json!({ "compactionId": "k", "turn": null }))]);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(10))));
    }

    #[test]
    fn lists_subagents_and_background_work() {
        let mut bench = Bench::new();
        bench.create("main", ",\"agentPreset\":\"standard\"");
        bench.turn("main", "分头查看", 60);
        bench.child("one", "main", "standard", "查看甲", 50);
        bench.child("two", "one", "explore", "查看乙", 40);
        bench.child("done", "main", "standard", "查看丙", 45);
        bench.create("side", ",\"parentSession\":\"main\",\"origin\":\"side\"");
        bench.turn("side", "顺便问", 100);
        bench.end("side", 90);
        bench.end("done", 42);
        bench.append("one", &[("model/selection", 50, json!({ "provider": "x", "model": "m3", "reasoningEffort": "low" }))]);
        bench.process(10, &WEB, "/work", 600, &["main", "one", "two", "done", "side"]);
        let shape = |found: &[Session]| found[0].agents.iter().map(|agent| (agent.id.clone(), agent.parent.clone(), agent.depth)).collect::<Vec<_>>();
        let (one, two) = (("one".to_string(), None, 0), ("two".to_string(), Some("one".to_string()), 1));
        let found = bench.scan();
        assert_eq!((found.len(), found[0].state, shape(&found)), (1, State::Busy, vec![one.clone(), two]));
        let agent = &found[0].agents[0];
        assert_eq!((agent.title.as_deref(), agent.model.as_deref(), agent.effort.as_deref()), (Some("查看甲"), Some("m3"), Some("low")));
        assert_eq!((agent.started, agent.active, agent.kind.as_deref()), (Some(bench.at(50)), Some(bench.at(50)), None), "类型与上级相同的不写明");
        assert_eq!(found[0].agents[1].kind.as_deref(), Some("explore"));
        bench.end("main", 30);
        assert_eq!(bench.state(), (State::Background, None, Some(bench.at(30))));
        // 子代理等待授权，即会话等待处理
        bench.append("two", &[("approval/asked", 25, json!({ "id": "p", "toolName": "bash" }))]);
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Permission), Some(bench.at(25))));
        bench.append("two", &[("approval/decided", 24, json!({ "id": "p", "outcome": "rejected" }))]);
        // 上级先结束的，归于再上一级
        bench.end("one", 20);
        assert_eq!(shape(&bench.scan()), [("two".to_string(), None, 0)]);
        bench.end("two", 15);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(30))));
        // 后台命令。其他会话分出时带来的、上次运行遗留的，不算在内
        let job = |id: &str, owner: &str| json!({ "jobId": id, "owner": owner, "kind": "bash", "label": "x" });
        bench.append("main", &[("job/registered", 900, job("old", "main")), ("job/registered", 35, job("other", "origin")), ("job/registered", 34, job("j", "main"))]);
        assert_eq!((bench.scan()[0].state, bench.scan()[0].commands), (State::Background, 1));
        bench.append("main", &[("job/settled", 5, job("j", "main"))]);
        assert_eq!((bench.scan()[0].state, bench.scan()[0].commands), (State::Idle, 0));
        // 编号与上级相同的，内容有误
        bench.create("twin", ",\"id\":\"main\",\"parentSession\":\"main\",\"origin\":\"subagent\"");
        bench.machine.clear();
        bench.process(12, &WEB, "/work", 600, &["main", "twin"]);
        assert_eq!(bench.ids(), ["main"]);
        // 上级没有打开的，不单独列出
        bench.machine.clear();
        bench.process(11, &WEB, "/work", 600, &["one", "two"]);
        assert!(bench.scan().is_empty());
    }

    #[test]
    fn a_crash_leaves_nothing_running() {
        let mut bench = Bench::new();
        bench.create("a", "");
        bench.turn("a", "开始", 300);
        bench.append("a", &[("approval/asked", 290, json!({ "id": "p", "toolName": "bash" }))]);
        // 另一会话正在执行，此会话只留下记录
        bench.create("b", "");
        bench.turn("b", "开始", 20);
        bench.process(10, &CLI, "/work", 60, &["b"]);
        assert_eq!(bench.ids(), ["b"]);
        // 再次打开，而上次中断的一轮尚未补上结尾
        bench.machine.clear();
        bench.process(11, &CLI, "/work", 60, &["a"]);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(290))));
        bench.append("a", &[("turn/end", 290, json!({ "turn": 1, "reason": { "kind": "interrupted" } })), ("session/end-seed", 50, json!({}))]);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(290))));
    }

    #[test]
    fn reads_only_what_was_added() {
        let mut bench = Bench::new();
        bench.create("a", "");
        bench.turn("a", "开始", 60);
        bench.create("closed", "");
        bench.process(10, &CLI, "/work", 600, &["a"]);
        let size = std::fs::metadata(bench.log("a")).unwrap().len();
        assert_eq!(bytes_read(|| assert_eq!(bench.state().0, State::Busy)), size, "没有打开的不读取");
        assert_eq!(bytes_read(|| assert_eq!(bench.state().0, State::Busy)), 0);
        let added = bench.append("a", &[("tool/call", 50, json!({ "turn": 1, "callId": "c", "name": "bash", "arguments": "" }))]);
        assert_eq!(bytes_read(|| assert_eq!(bench.state().0, State::Busy)), added);
        // 写到一半的一帧留待下次
        let last = frame(&bench.lines(&[("turn/end", 40, json!({ "turn": 1 }))]));
        let mut file = std::fs::OpenOptions::new().append(true).open(bench.log("a")).unwrap();
        file.write_all(&last[..last.len() - 3]).unwrap();
        assert_eq!(bench.state().0, State::Busy);
        file.write_all(&last[last.len() - 3..]).unwrap();
        assert_eq!(bytes_read(|| assert_eq!(bench.state().0, State::Idle)), last.len() as u64);
        // 写入失败时，对方截去最后一批再写；不论此时比读过的短还是长，都从头读起
        for (longer, ago) in [(false, 30), (true, 20)] {
            let before = bench.reader.logs[&bench.log("a")].offset;
            // Windows 上只能追加的句柄不能截短文件
            std::fs::OpenOptions::new().write(true).open(bench.log("a")).unwrap().set_len(size).unwrap();
            let noise: String = (0..if longer { 900u32 } else { 0 }).map(|at| char::from_u32(0x4E00 + at * 7).unwrap()).collect();
            bench.append("a", &[("session/title", ago, json!({ "title": "改写", "noise": noise })), ("turn/start", ago, json!({ "turn": 2 }))]);
            assert_eq!(std::fs::metadata(bench.log("a")).unwrap().len() > before, longer);
            assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(ago))));
        }
    }

    #[test]
    fn large_records_are_read_in_parts() {
        let mut bench = Bench::new();
        bench.create("a", "");
        bench.turn("a", "开始", 60);
        // 难以压缩的内容，一帧即超过每次读取的长度
        let mut seed = 1u64;
        let noise: String = (0..WINDOW + WINDOW / 2)
            .map(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                char::from(b'0' + (seed >> 33) as u8 % 64).to_ascii_lowercase()
            })
            .filter(|letter| *letter != '\\')
            .collect();
        for _ in 0..2 {
            bench.append("a", &[("assistant/message", 50, json!({ "text": noise }))]);
        }
        bench.end("a", 40);
        bench.process(10, &CLI, "/work", 600, &["a"]);
        assert!(std::fs::metadata(bench.log("a")).unwrap().len() > 2 * WINDOW);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(40))));
    }

    #[test]
    fn guesses_the_process_without_a_lock() {
        let mut bench = Bench::new();
        for (id, ago) in [("busy", 20), ("early", 500), ("last", 60), ("other", 70), ("stale", 7200)] {
            bench.create(id, "");
            std::fs::remove_file(bench.folder(id).join(LOCK)).unwrap();
            bench.turn(id, "开始", ago);
            if id != "busy" {
                bench.end(id, ago - 5);
            }
        }
        bench.append("other", &[("workspace-root/change", 66, json!({ "cwd": "/elsewhere" }))]);
        for (id, ago) in [("busy", 20), ("early", 495), ("last", 30), ("other", 65), ("stale", 7195)] {
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(bench.at(ago) as u64);
            std::fs::OpenOptions::new().append(true).open(bench.log(id)).unwrap().set_modified(time).unwrap();
        }
        // 每个进程对应最近的一个，正在执行的一律列出
        bench.process(10, &CLI, "/work", 400, &[]);
        assert_eq!(bench.ids(), ["busy"]);
        bench.end("busy", 35);
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(bench.at(35) as u64);
        std::fs::OpenOptions::new().append(true).open(bench.log("busy")).unwrap().set_modified(time).unwrap();
        assert_eq!(bench.ids(), ["last"]);
        // 网页版执行各处的会话，其中只取近来有改动的
        bench.process(11, &["node", r"C:\npm\node_modules\@deepseek-ai\dsh\lib\bin.js", "web"], "/", 9000, &[]);
        assert_eq!(bench.scan().iter().map(|session| (session.id.as_str(), session.pid)).collect::<Vec<_>>(), [("busy", 11), ("early", 11), ("last", 10), ("other", 11)]);
    }

    #[test]
    fn follows_the_folder_given_to_the_process() {
        let mut bench = Bench::new();
        bench.create("a", "");
        bench.turn("a", "旧", 60);
        // 关闭压缩，且格式更新后旧的文件仍在
        let plain = bench.folder("a").join("session.v12.jsonl");
        let turn = bench.lines(&[("turn/start", 9, json!({})), ("turn/end", 8, json!({}))]);
        std::fs::write(&plain, format!("{{\"type\":\"session\",\"id\":\"a\",\"cwd\":\"/work\"}}\n{turn}{{\"type\":\"turn/st")).unwrap();
        std::fs::write(bench.folder("a").join("session.v13.jsonl.0a1b.tmp"), "").unwrap();
        std::fs::create_dir_all(bench.place.join("moved")).unwrap();
        std::fs::rename(bench.place.join(".dsh"), bench.place.join("moved/dsh")).unwrap();
        let lock = bench.place.join("moved/dsh/sessions/--work--/a").join(LOCK);
        let folder = bench.place.to_string_lossy().into_owned();
        bench.machine.add(10, &CLI, &folder, bench.at(600), vec![lock.clone()]);
        // 与此工具无关的，即使打开着也不算
        bench.machine.add(11, &["node", "/work/dsh.js"], "/work", bench.at(600), vec![lock]);
        assert!(bench.scan().is_empty());
        for path in [bench.place.join("moved/dsh").to_string_lossy().as_ref(), "moved/dsh", "~/moved/dsh"] {
            bench.machine.set(10, "DSH_HOME", path);
            let found = bench.scan();
            assert_eq!((found.len(), found[0].pid, found[0].state, found[0].since), (1, 10, State::Idle, Some(bench.at(8))), "{path}");
        }
    }
}
