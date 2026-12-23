//! Grok Build（命令名 grok）。打开着的会话连同进程编号记在 `<数据文件夹>/active_sessions.json`：正常退出时移除，意外退出时留下。
//!
//! 会话在 `sessions/<工作目录>/<编号>/`：`events.jsonl` 逐条记录每轮的开始与结束、工具与授权，`summary.json` 有标题与型号。
//! 子代理与会话在同一进程中执行，本身也是一个会话；谁派出了它，记在上级的 `subagents/<编号>/meta.json`。

use super::transcript::{iso, json, lines, names, read, text, Follower, Object, Record, Stamp};
use super::{same_folder, Agent, Millis, Process, Session, State, View, Waiting, SETTLED};
use serde_json::Value as Json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 每次使用工具都会请求授权，先由规则判断，自动模式中再询问模型；停留超过此时长，才是在等待用户
const ASKED: Millis = 3000;
/// 首条消息在 updates.jsonl 的开头，只看这么多
const HEAD: u64 = 256 << 10;

#[derive(Default)]
pub struct GrokBuild {
    homes: HashMap<PathBuf, Home>,
}

/// 一个数据文件夹
#[derive(Default)]
struct Home {
    registry: Kept<Vec<Open>>,
    leader: Kept<Option<u32>>,
    /// 会话与子代理，键为编号
    chats: HashMap<String, Chat>,
    log: Follower,
    undone: Undone,
}

#[derive(Clone)]
struct Open {
    id: String,
    pid: u32,
    folder: String,
    opened: Millis,
}

impl super::Reader for GrokBuild {
    fn sessions(&mut self, view: &View) -> Vec<Session> {
        let folders = homes(view);
        self.homes.retain(|path, _| folders.contains(path));
        folders.into_iter().flat_map(|path| self.homes.entry(path.clone()).or_default().sessions(&path, view)).collect()
    }
}

/// 数据文件夹可以由环境变量更改，因进程而异。安装后有 grok 与 agent 两个名称
fn homes(view: &View) -> Vec<PathBuf> {
    let mut found = vec![view.home.join(".grok")];
    for process in view.running(&["grok", "agent", "xai-grok-pager"], |_| false) {
        if let Some(path) = view.environment(process, "GROK_HOME").map(PathBuf::from) {
            if !found.iter().any(|known| same_folder(known, &path)) {
                found.push(path);
            }
        }
    }
    found
}

// ───────────── 打开着的会话 ─────────────

impl Home {
    fn sessions(&mut self, home: &Path, view: &View) -> Vec<Session> {
        self.registry.update(&home.join("active_sessions.json"), u64::MAX, registry);
        let open: Vec<(Open, &Process)> = self.registry.value.iter().filter_map(|open| Some((open.clone(), view.alive(open.pid, Some(open.opened))?))).collect();
        if open.is_empty() {
            self.chats.clear();
            return vec![];
        }
        // 可以设为由一个后台进程执行全部会话，终端界面只是它的客户端，可能比正在执行的这一轮更晚启动
        self.leader.update(&home.join("leader.lock"), u64::MAX, |bytes| Some(std::str::from_utf8(bytes).ok()?.trim().parse().ok()));
        let leader = self.leader.value.and_then(|pid| view.alive(pid, self.leader.modified()));
        // 进程意外退出后，记录仍停在执行中；早于此时开始的不算在内
        let since = |process: &Process| leader.map_or(process.started, |leader| leader.started.min(process.started)) - SETTLED;

        let sessions = home.join("sessions");
        let mut seen = HashSet::new();
        let agents: Vec<Vec<Agent>> = open.iter().map(|(open, process)| {
            let mut agents = vec![];
            self.read(&sessions, &open.id, &open.folder, None, since(process), &mut seen, &mut agents);
            agents
        }).collect();
        self.chats.retain(|id, _| seen.contains(id));
        self.undo(&home.join("logs/unified.jsonl"), open.iter().map(|(open, process)| (open.id.as_str(), since(process))));

        let build = |((open, process), mut agents): ((Open, &Process), Vec<Agent>)| {
            let chat = &self.chats[&open.id];
            let summary = &chat.summary.value;
            let busy = chat.turn.busy(since(process));
            let mut waiting = chat.plan.modified().filter(|_| chat.plan.value).map(|at| (Waiting::Permission, at)).or_else(|| chat.turn.waiting(busy, view.now));
            for agent in &mut agents {
                let Chat { summary, turn, .. } = &self.chats[&agent.id];
                agent.effort = summary.value.effort.clone();
                agent.active = turn.active.or(agent.started);
                // 子代理等待授权，即会话等待处理
                waiting = waiting.or_else(|| turn.waiting(turn.busy(since(process)), view.now));
            }
            let idle = chat.turn.ended.or(Some(open.opened));
            let (state, since) = match waiting {
                Some((_, at)) => (State::Waiting, Some(at)),
                None if busy.is_some() => (State::Busy, busy),
                None if !agents.is_empty() => (State::Background, idle),
                None => (State::Idle, idle),
            };
            (!summary.subagent).then(|| Session {
                pid: process.pid,
                title: summary.title.clone().or_else(|| chat.first.value.clone()),
                folder: summary.folder.clone().or(Some(open.folder)),
                state,
                since,
                model: summary.model.clone(),
                effort: summary.effort.clone(),
                waiting: waiting.map(|(reason, _)| reason),
                agents,
                id: open.id,
                ..Session::default()
            })
        };
        open.into_iter().zip(agents).filter_map(build).collect()
    }

    /// 读取一个会话，以及它正在运行的子代理，上级在前
    #[allow(clippy::too_many_arguments)]
    fn read(&mut self, sessions: &Path, id: &str, folder: &str, parent: Option<&Agent>, since: Millis, seen: &mut HashSet<String>, found: &mut Vec<Agent>) {
        let chat = self.chats.entry(id.to_string()).or_default();
        chat.update(sessions, id, folder);
        seen.insert(id.to_string());
        let mut running: Vec<Child> = chat.children.values().filter_map(|child| child.value.clone()).filter(|child| child.agent.started >= Some(since)).collect();
        running.sort_by(|a, b| (a.agent.started, &a.agent.id).cmp(&(b.agent.started, &b.agent.id)));
        for Child { mut agent, folder } in running {
            if seen.contains(&agent.id) {
                continue;
            }
            (agent.parent, agent.depth) = (parent.map(|parent| parent.id.clone()), parent.map_or(0, |parent| parent.depth + 1));
            found.push(agent.clone());
            self.read(sessions, &agent.id, &folder, Some(&agent), since, seen, found);
        }
    }

    /// 尚无输出时取消，整轮连同提问一起撤回：没有结束的记录，只在全部会话共用的日志中留有一行
    fn undo<'a>(&mut self, log: &Path, open: impl Iterator<Item = (&'a str, Millis)>) {
        let silent: Vec<(&str, Millis)> = open.filter_map(|(id, since)| Some((id, self.chats[id].turn.busy(since).filter(|_| !self.chats[id].turn.output)?))).collect();
        let Some(from) = silent.iter().map(|(_, began)| *began).min() else {
            (self.log, self.undone) = Default::default();
            return;
        };
        self.undone.from = from;
        follow(&mut self.log, log, &mut self.undone);
        for (id, began) in silent {
            if let (Some(at), Some(chat)) = (self.undone.at.get(id).filter(|at| **at >= began), self.chats.get_mut(id)) {
                chat.turn = Turn { bounded: true, ended: Some(*at), active: Some(*at), ..Turn::default() };
            }
        }
    }
}

fn registry(bytes: &[u8]) -> Option<Vec<Open>> {
    let all: Vec<Object> = serde_json::from_slice(bytes).ok()?;
    let open = |entry: &Object| {
        Some(Open { id: text(entry, "session_id")?.into(), pid: entry.get("pid")?.as_u64()?.try_into().ok()?, folder: text(entry, "cwd").unwrap_or_default().into(), opened: iso(text(entry, "opened_at")?)? })
    };
    Some(all.iter().filter_map(open).collect())
}

/// 被撤回的轮次，键为会话
#[derive(Default)]
struct Undone {
    /// 须读到这一时刻为止
    from: Millis,
    oldest: Option<Millis>,
    at: HashMap<String, Millis>,
}

impl Record for Undone {
    fn restart(&mut self) {
        *self = Undone { from: self.from, ..Undone::default() };
    }

    fn take(&mut self, line: &str) {
        let decided = line.contains("\"shell.cancel.rewind_decision\"");
        if self.oldest.is_some() && !decided {
            return;
        }
        let Some(entry) = json(line) else { return };
        let Some(at) = text(&entry, "ts").and_then(iso) else { return };
        self.oldest.get_or_insert(at);
        let outcome = entry.get("ctx").and_then(|context| context["rewind_disposition"].as_str());
        if let Some(id) = text(&entry, "sid").filter(|_| decided && matches!(outcome, Some("rewound" | "legacy_rewound"))) {
            self.at.insert(id.into(), at);
        }
    }

    fn satisfied(&self) -> bool {
        self.oldest.is_some_and(|oldest| oldest <= self.from)
    }
}

// ───────────── 一个会话的记录 ─────────────

#[derive(Default)]
struct Chat {
    folder: Option<PathBuf>,
    summary: Kept<Summary>,
    /// 计划写好后等待用户同意。退出后重新打开会话时，会再次询问
    plan: Kept<bool>,
    events: Follower,
    turn: Turn,
    children: HashMap<String, Kept<Option<Child>>>,
    /// 首条消息，只在尚无标题时读取
    first: Kept<Option<String>>,
}

#[derive(Default)]
struct Summary {
    title: Option<String>,
    folder: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    subagent: bool,
}

#[derive(Clone)]
struct Child {
    agent: Agent,
    folder: String,
}

impl Chat {
    fn update(&mut self, sessions: &Path, id: &str, folder: &str) {
        self.folder = self.folder.take().or_else(|| locate(sessions, id, folder));
        let Some(folder) = &self.folder else { return };
        self.summary.update(&folder.join("summary.json"), u64::MAX, summary);
        self.plan.update(&folder.join("plan_mode.json"), u64::MAX, |bytes| Some(serde_json::from_slice::<Json>(bytes).ok()?["awaiting_plan_approval"] == true));
        follow(&mut self.events, &folder.join("events.jsonl"), &mut self.turn);
        let below = folder.join("subagents");
        let known = names(&below);
        self.children.retain(|name, _| known.binary_search(name).is_ok());
        for name in known {
            let meta = below.join(&name).join("meta.json");
            self.children.entry(name).or_default().update(&meta, u64::MAX, |bytes| child(bytes, id));
        }
        if self.summary.value.title.is_none() && self.first.value.is_none() {
            self.first.update(&folder.join("updates.jsonl"), HEAD, |bytes| Some(first(bytes)));
        }
    }
}

/// 以工作目录命名，过长时为另一种写法，须逐一查找
fn locate(sessions: &Path, id: &str, folder: &str) -> Option<PathBuf> {
    let encoded: String = folder.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect();
    let within = |name: &String| Some(sessions.join(name).join(id)).filter(|folder| folder.join("summary.json").is_file());
    within(&encoded).or_else(|| names(sessions).iter().find_map(within))
}

fn summary(bytes: &[u8]) -> Option<Summary> {
    let all: Object = serde_json::from_slice(bytes).ok()?;
    let filled = |key: &str| text(&all, key).map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
    Some(Summary {
        title: filled("generated_title").or_else(|| filled("session_summary")),
        folder: all.get("info").and_then(|info| info["cwd"].as_str()).map(str::to_string),
        model: filled("current_model_id"),
        effort: filled("reasoning_effort"),
        subagent: text(&all, "session_kind").is_some_and(|kind| kind.starts_with("subagent")),
    })
}

/// 正在运行的子代理。已结束的，以及复制会话时带来的，均为空
fn child(bytes: &[u8], parent: &str) -> Option<Option<Child>> {
    let all: Object = serde_json::from_slice(bytes).ok()?;
    if text(&all, "status") != Some("running") || text(&all, "parent_session_id") != Some(parent) {
        return Some(None);
    }
    let own = |key: &str| text(&all, key).map(str::to_string);
    let started = Some(iso(text(&all, "started_at")?)?);
    let agent = Agent { id: own("child_session_id")?, title: own("description"), kind: own("subagent_type"), model: own("effective_model_id"), started, ..Agent::default() };
    Some(Some(Child { agent, folder: own("child_cwd").unwrap_or_default() }))
}

/// 首条消息的文字，由工具自行发出的不算
fn first(bytes: &[u8]) -> Option<String> {
    lines(bytes, false).0.into_iter().filter(|line| line.contains("\"user_message_chunk\"")).find_map(|line| {
        let entry = json(line)?;
        let update = &entry.get("params")?["update"];
        let shown = update["sessionUpdate"] == "user_message_chunk" && update["_meta"]["hideFromScrollback"] != true;
        update["content"]["text"].as_str().map(str::trim).filter(|text| shown && !text.is_empty()).map(|text| text.chars().take(200).collect())
    })
}

/// 最近一轮
#[derive(Debug, Default)]
struct Turn {
    /// 已读到一轮的开始或结束
    bounded: bool,
    began: Option<Millis>,
    ended: Option<Millis>,
    /// 模型已有输出，此后取消不再撤回整轮
    output: bool,
    /// 请求授权而尚无结果
    asked: Option<Millis>,
    /// 尚未回答的提问
    questions: Vec<Millis>,
    active: Option<Millis>,
}

impl Turn {
    /// 正在进行的一轮开始的时刻
    fn busy(&self, since: Millis) -> Option<Millis> {
        self.began.filter(|began| *began >= since)
    }

    fn waiting(&self, busy: Option<Millis>, now: Millis) -> Option<(Waiting, Millis)> {
        busy?;
        match self.asked {
            Some(at) => Some((Waiting::Permission, at)).filter(|_| now - at >= ASKED),
            None => self.questions.first().map(|at| (Waiting::Question, *at)),
        }
    }
}

impl Record for Turn {
    fn restart(&mut self) {
        *self = Turn::default();
    }

    fn take(&mut self, line: &str) {
        let Some(event) = json(line) else { return };
        let (Some(at), Some(kind)) = (text(&event, "ts").and_then(iso), text(&event, "type")) else { return };
        self.active = Some(at);
        let question = text(&event, "tool_name") == Some("ask_user_question");
        match kind {
            "turn_started" => *self = Turn { bounded: true, began: Some(at), active: Some(at), ..Turn::default() },
            "turn_ended" => *self = Turn { bounded: true, ended: Some(at), active: Some(at), ..Turn::default() },
            "phase_changed" => {
                if text(&event, "phase") == Some("waiting_for_model") {
                    // 上一批工具已全部结束。未能执行的没有结束的记录
                    self.questions.clear();
                } else {
                    self.output = true;
                }
                if !self.bounded {
                    // 这一轮很长，开始的记录不在读取的范围内
                    self.began.get_or_insert(at);
                }
            }
            "tool_started" if question => self.questions.push(at),
            "tool_completed" if question && !self.questions.is_empty() => drop(self.questions.remove(0)),
            "permission_requested" => self.asked = Some(at),
            "permission_resolved" => self.asked = None,
            _ => {}
        }
    }

    fn satisfied(&self) -> bool {
        self.bounded
    }
}

// ───────────── 读取 ─────────────

/// 整体改写的文件：有变化才重新读取，读不到或内容不完整时沿用上次的
#[derive(Default)]
struct Kept<T> {
    stamp: Option<Stamp>,
    value: T,
}

impl<T> Kept<T> {
    fn update(&mut self, path: &Path, limit: u64, parse: impl FnOnce(&[u8]) -> Option<T>) {
        let Some(stamp) = Stamp::of(path).filter(|stamp| self.stamp != Some(*stamp)) else { return };
        if let Some(value) = read(path, 0, stamp.size.min(limit)).and_then(|bytes| parse(&bytes)) {
            (self.stamp, self.value) = (Some(stamp), value);
        }
    }

    fn modified(&self) -> Option<Millis> {
        self.stamp.map(|stamp| stamp.modified)
    }
}

/// 只读新增的记录；换成了另一份文件或被截短时重新读起
fn follow(follower: &mut Follower, path: &Path, record: &mut impl Record) {
    if let Some(stamp) = Stamp::of(path) {
        follower.replaced(&stamp);
        follower.tail(path, &stamp, record);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Machine, Place};
    use super::super::transcript::testing::bytes_read;
    use super::*;
    use chrono::{DateTime, SecondsFormat};
    use serde_json::json;
    use std::io::Write;

    const FOLDER: &str = "/work/我的 项目";
    const BUCKET: &str = ".grok/sessions/%2Fwork%2F%E6%88%91%E7%9A%84%20%E9%A1%B9%E7%9B%AE";

    struct Bench {
        place: Place,
        machine: Machine,
        reader: GrokBuild,
        now: Millis,
    }

    impl Bench {
        /// 一个终端界面（编号 7，十分钟前启动），开着 main
        fn new() -> Self {
            let mut bench = Bench { place: Place::new(), machine: Machine::default(), reader: GrokBuild::default(), now: chrono::Utc::now().timestamp_millis() };
            bench.machine.add(7, &["/opt/bin/grok"], FOLDER, bench.at(600), vec![]);
            bench.open(&[("main", 7, 590)]);
            bench.chat("main", json!({ "generated_title": "修正登录" }));
            bench
        }

        /// ago 为多少秒之前
        fn at(&self, ago: i64) -> Millis {
            self.now - ago * 1000
        }

        fn stamp(&self, ago: i64, precision: SecondsFormat) -> String {
            DateTime::from_timestamp_millis(self.at(ago)).unwrap().to_rfc3339_opts(precision, true)
        }

        /// 内容为编号、进程与多少秒之前打开
        fn open(&self, sessions: &[(&str, u32, i64)]) {
            let all: Vec<Json> = sessions.iter().map(|(id, pid, ago)| json!({ "session_id": id, "pid": pid, "cwd": FOLDER, "opened_at": self.stamp(*ago, SecondsFormat::Nanos) })).collect();
            self.place.write(".grok/active_sessions.json", &serde_json::to_string_pretty(&all).unwrap());
        }

        fn chat(&self, id: &str, more: Json) {
            let time = self.stamp(500, SecondsFormat::Nanos);
            let mut summary = json!({
                "info": { "id": id, "cwd": FOLDER }, "session_summary": "", "created_at": time, "updated_at": time, "num_messages": 0, "num_chat_messages": 0,
                "current_model_id": "grok-build-1", "next_trace_turn": 0, "chat_format_version": 1, "reasoning_effort": "high",
            });
            summary.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            self.place.write(&format!("{BUCKET}/{id}/summary.json"), &serde_json::to_string_pretty(&summary).unwrap());
        }

        fn append(&self, path: &str, line: &Json) {
            let path = self.place.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            writeln!(std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap(), "{line}").unwrap();
        }

        fn event(&self, id: &str, ago: i64, kind: &str, fields: Json) {
            let mut line = json!({ "ts": self.stamp(ago, SecondsFormat::Millis), "type": kind });
            line.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            self.append(&format!("{BUCKET}/{id}/events.jsonl"), &line);
        }

        fn begin(&self, id: &str, ago: i64) {
            let fields = json!({ "session_id": id, "turn_number": 0, "model_id": "grok-build-1", "yolo_mode": false, "conversation_message_count": 2, "session_relationship": "primary", "schema_version": "1.0" });
            self.event(id, ago, "turn_started", fields);
            self.phase(id, ago, "waiting_for_model");
        }

        fn phase(&self, id: &str, ago: i64, phase: &str) {
            self.event(id, ago, "phase_changed", json!({ "phase": phase }));
        }

        fn end(&self, id: &str, ago: i64) {
            self.event(id, ago, "turn_ended", json!({ "outcome": "completed" }));
        }

        /// 模型决定使用工具
        fn call(&self, id: &str, ago: i64, tool: &str) {
            self.phase(id, ago, "tool_execution");
            self.event(id, ago, "tool_started", json!({ "tool_name": tool }));
        }

        fn ask(&self, id: &str, ago: i64, tool: &str) {
            self.phase(id, ago, "permission_prompt");
            self.event(id, ago, "permission_requested", json!({ "tool_name": tool }));
        }

        fn allow(&self, id: &str, ago: i64, tool: &str) {
            self.event(id, ago, "permission_resolved", json!({ "tool_name": tool, "decision": "allow", "wait_ms": 1 }));
            self.phase(id, ago, "tool_execution");
        }

        fn done(&self, id: &str, ago: i64, tool: &str) {
            self.event(id, ago, "tool_completed", json!({ "tool_name": tool, "duration_ms": 1, "outcome": "success", "tool_call_id": "c" }));
        }

        fn child(&self, parent: &str, id: &str, status: &str, ago: i64) {
            let meta = json!({
                "subagent_id": id, "parent_session_id": parent, "child_session_id": id, "subagent_type": "explore", "description": format!("查找 {id}"), "prompt": "略",
                "status": status, "started_at": self.stamp(ago, SecondsFormat::Nanos), "effective_context_source": "new", "child_cwd": FOLDER, "effective_model_id": "grok-fast",
            });
            self.place.write(&format!("{BUCKET}/{parent}/subagents/{id}/meta.json"), &serde_json::to_string_pretty(&meta).unwrap());
            self.chat(id, json!({ "session_kind": "subagent", "parent_session_id": parent, "reasoning_effort": "low" }));
        }

        fn scan(&mut self) -> Vec<Session> {
            self.machine.scan(&mut self.reader, &self.place, self.now)
        }

        /// 唯一一个会话的状态
        fn state(&mut self) -> (State, Option<Waiting>, Option<Millis>) {
            let found = self.scan();
            assert_eq!(found.len(), 1);
            (found[0].state, found[0].waiting, found[0].since)
        }
    }

    #[test]
    fn follows_a_turn() {
        let mut bench = Bench::new();
        let found = bench.scan().remove(0);
        assert_eq!((found.id.as_str(), found.pid, found.title.as_deref(), found.folder.as_deref()), ("main", 7, Some("修正登录"), Some(FOLDER)));
        assert_eq!((found.model.as_deref(), found.effort.as_deref()), (Some("grok-build-1"), Some("high")));
        assert_eq!((found.state, found.since), (State::Idle, Some(bench.at(590))), "尚无消息时，自打开起空闲");
        bench.begin("main", 60);
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(60))));
        bench.phase("main", 50, "streaming_text");
        bench.call("main", 40, "run_terminal_command");
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(60))));
        bench.end("main", 30);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(30))));
        bench.machine.clear();
        assert!(bench.scan().is_empty(), "进程退出后，登记仍在");
        assert!(bench.reader.homes.values().all(|home| home.chats.is_empty()));
    }

    #[test]
    fn tells_waiting_from_running() {
        let mut bench = Bench::new();
        bench.begin("main", 60);
        bench.call("main", 50, "run_terminal_command");
        bench.ask("main", 1, "run_terminal_command");
        assert_eq!(bench.state().0, State::Busy, "由规则判断，随即就有结果");
        bench.now += 5000;
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Permission), Some(bench.at(6))));
        bench.allow("main", 4, "run_terminal_command");
        assert_eq!(bench.state().0, State::Busy);
        bench.done("main", 4, "run_terminal_command");
        bench.phase("main", 4, "waiting_for_model");

        // 与提问一起使用的工具先完成；提问自身也经过授权
        bench.call("main", 3, "ask_user_question");
        bench.ask("main", 3, "ask_user_question");
        bench.allow("main", 3, "ask_user_question");
        bench.call("main", 3, "read_file");
        bench.done("main", 2, "read_file");
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Question), Some(bench.at(3))));
        bench.done("main", 1, "ask_user_question");
        assert_eq!(bench.state().0, State::Busy);
        // 内容有误而没有执行的提问，没有完成的记录
        bench.call("main", 1, "ask_user_question");
        bench.phase("main", 1, "waiting_for_model");
        assert_eq!(bench.state().0, State::Busy);

        // 取消时，没有授权的结果
        bench.ask("main", 1, "write");
        bench.event("main", 0, "turn_ended", json!({ "outcome": "cancelled", "cancellation_category": "mid_turn_abort", "cancellation_context": { "trigger": "esc" } }));
        bench.now += 5000;
        assert_eq!(bench.state().0, State::Idle);
    }

    #[test]
    fn a_plan_waits_for_approval() {
        let mut bench = Bench::new();
        let plan = |waiting: bool| json!({ "state": "Active", "was_previously_active": false, "reminder_count": 1, "pending_exit_reminder": false, "awaiting_plan_approval": waiting }).to_string();
        let path = format!("{BUCKET}/main/plan_mode.json");
        bench.begin("main", 60);
        bench.call("main", 50, "exit_plan_mode");
        bench.place.write(&path, &plan(false));
        assert_eq!(bench.state().0, State::Busy);
        bench.place.write(&path, &plan(true));
        let (state, waiting, since) = bench.state();
        assert_eq!((state, waiting), (State::Waiting, Some(Waiting::Permission)));
        assert!(since.unwrap() >= bench.now, "自写入计划起");
        // 重新打开后再次询问，此时没有进行中的一轮
        bench.event("main", 1, "turn_ended", json!({ "outcome": "interrupted" }));
        assert_eq!(bench.state().1, Some(Waiting::Permission));
        bench.place.write(&path, &plan(false));
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(1))));
    }

    #[test]
    fn lists_subagents() {
        let mut bench = Bench::new();
        bench.begin("main", 60);
        bench.child("main", "two", "running", 40);
        bench.child("main", "one", "running", 50);
        bench.child("main", "done", "completed", 55);
        bench.child("one", "deep", "running", 45);
        bench.begin("one", 49);
        bench.phase("one", 20, "streaming_text");
        // 复制会话时带来的，属于原来的会话
        let copied = json!({ "parent_session_id": "other", "child_session_id": "copied", "status": "running", "started_at": bench.stamp(5, SecondsFormat::Nanos) });
        bench.place.write(&format!("{BUCKET}/main/subagents/copied/meta.json"), &copied.to_string());
        let found = bench.scan().remove(0);
        assert_eq!(found.state, State::Busy);
        assert_eq!(found.agents.iter().map(|agent| (agent.id.as_str(), agent.parent.as_deref(), agent.depth)).collect::<Vec<_>>(), [("one", None, 0), ("deep", Some("one"), 1), ("two", None, 0)]);
        let one = &found.agents[0];
        assert_eq!((one.title.as_deref(), one.kind.as_deref(), one.model.as_deref(), one.effort.as_deref()), (Some("查找 one"), Some("explore"), Some("grok-fast"), Some("low")));
        assert_eq!((one.started, one.active), (Some(bench.at(50)), Some(bench.at(20))));
        bench.end("main", 10);
        assert_eq!(bench.state(), (State::Background, None, Some(bench.at(10))));
        // 子代理等待授权，即会话等待处理
        bench.call("one", 9, "write");
        bench.ask("one", 9, "write");
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Permission), Some(bench.at(9))));
        for id in ["one", "two"] {
            bench.child("main", id, "cancelled", 50);
        }
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(10))));
        // 子代理不单独列出
        bench.open(&[("main", 7, 590), ("two", 7, 580)]);
        assert_eq!(bench.scan().len(), 1);
    }

    #[test]
    fn a_crash_leaves_nothing_running() {
        let mut bench = Bench::new();
        bench.begin("main", 900);
        bench.ask("main", 890, "write");
        bench.child("main", "one", "running", 880);
        bench.chat("other", json!({}));
        // 编号 7 是十分钟前启动的，在 other 登记之后；8 已不在
        bench.open(&[("other", 7, 700), ("gone", 8, 700), ("main", 7, 590)]);
        let found = bench.scan();
        assert_eq!(found.iter().map(|session| (session.id.as_str(), session.state, session.since, session.agents.len())).collect::<Vec<_>>(), [("main", State::Idle, Some(bench.at(590)), 0)]);
        // 由后台进程执行时，它可能比终端界面更早启动
        bench.machine.add(9, &["/opt/bin/grok", "agent", "leader"], "/", bench.at(1000), vec![]);
        bench.place.write(".grok/leader.lock", "9");
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Permission), Some(bench.at(890))));
        assert_eq!(bench.scan()[0].agents.len(), 1);
    }

    #[test]
    fn a_withdrawn_turn_has_no_end() {
        let mut bench = Bench::new();
        let decide = |bench: &Bench, id: &str, ago: i64, outcome: &str| {
            let context = json!({ "requested_prompt_id": "p", "front_prompt_id": "p", "rewind_disposition": outcome });
            let time = bench.stamp(ago, SecondsFormat::Millis);
            bench.append(".grok/logs/unified.jsonl", &json!({ "ts": time, "src": "shell", "pid": 7, "ver": "1.0.45", "lvl": "info", "sid": id, "msg": "shell.cancel.rewind_decision", "ctx": context }));
        };
        bench.begin("main", 60);
        decide(&bench, "main", 70, "rewound");
        decide(&bench, "other", 50, "rewound");
        decide(&bench, "main", 50, "window_closed");
        assert_eq!(bench.state().0, State::Busy, "都不是这一轮的");
        decide(&bench, "main", 40, "rewound");
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(40))));
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(40))));
        bench.begin("main", 30);
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(30))));
        // 已有输出后不再撤回，也就不必读取日志
        bench.phase("main", 20, "streaming_reasoning");
        decide(&bench, "main", 10, "rewound");
        assert_eq!(bench.state().0, State::Busy);
    }

    #[test]
    fn reads_only_what_is_new() {
        let mut bench = Bench::new();
        bench.begin("main", 300);
        // 开始的记录在第一次读取的范围之外
        for _ in 0..4000 {
            bench.phase("main", 200, "streaming_text");
        }
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(300))));
        assert_eq!(bytes_read(|| assert_eq!(bench.scan().len(), 1)), 0);
        let size = |bench: &Bench| std::fs::metadata(bench.place.join(format!("{BUCKET}/main/events.jsonl"))).unwrap().len();
        let before = size(&bench);
        bench.call("main", 100, "read_file");
        bench.done("main", 90, "read_file");
        assert_eq!(bytes_read(|| assert_eq!(bench.scan().len(), 1)), size(&bench) - before);
        // 开始的记录远在末尾之外时，从读到的第一条算起
        let mut turn = Turn::default();
        for at in ["2026-12-23T01:00:00.000Z", "2026-12-23T01:00:01.000Z"] {
            turn.take(&json!({ "ts": at, "type": "phase_changed", "phase": "streaming_text" }).to_string());
        }
        assert_eq!((turn.began, turn.satisfied()), (iso("2026-12-23T01:00:00Z"), false));
        // 只写到一半的一行，留待写完
        let path = bench.place.join(format!("{BUCKET}/main/events.jsonl"));
        let line = format!("{}\n", json!({ "ts": bench.stamp(80, SecondsFormat::Millis), "type": "turn_ended", "outcome": "error" }));
        let write = |text: &str| std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(text.as_bytes()).unwrap();
        write(&line[..40]);
        assert_eq!(bench.state().0, State::Busy);
        write(&line[40..]);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(80))));
        // 没有进程时，只查看登记的文件
        bench.machine.clear();
        assert_eq!(bytes_read(|| assert!(bench.scan().is_empty())), 0);
    }

    #[test]
    fn falls_back_to_the_first_message() {
        let mut bench = Bench::new();
        bench.chat("main", json!({}));
        assert_eq!(bench.scan()[0].title, None);
        let message = |text: &str, meta: Json| {
            let update = json!({ "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": text }, "_meta": meta });
            json!({ "timestamp": 1, "method": "session/update", "params": { "sessionId": "main", "update": update } })
        };
        let updates = format!("{BUCKET}/main/updates.jsonl");
        bench.append(&updates, &message("自动唤醒", json!({ "modelId": "m", "promptIndex": 0, "hideFromScrollback": true })));
        bench.append(&updates, &message(" 登录后跳回首页 ", json!({ "modelId": "m", "promptIndex": 1 })));
        assert_eq!(bench.scan()[0].title.as_deref(), Some("登录后跳回首页"));
        bench.chat("main", json!({ "session_summary": "摘要", "generated_title": " " }));
        assert_eq!(bench.scan()[0].title.as_deref(), Some("摘要"));
    }

    #[test]
    fn follows_the_folder_given_to_the_process() {
        let mut bench = Bench::new();
        let moved = bench.place.join("moved");
        std::fs::rename(bench.place.join(".grok"), &moved).unwrap();
        // 过长的工作目录不以原文命名
        std::fs::rename(bench.place.join(BUCKET.replace(".grok", "moved")), moved.join("sessions/project-0123456789abcdef")).unwrap();
        assert!(bench.scan().is_empty());
        bench.machine.set(7, "GROK_HOME", &moved.to_string_lossy());
        assert_eq!(bench.scan()[0].title.as_deref(), Some("修正登录"));
    }
}
