//! OpenCode。会话与消息在 `<数据文件夹>/opencode*.db`，1.x 与 2.x 的表不同，两者都支持。
//!
//! 2.x 由一个后台服务执行全部会话，终端界面只是它的客户端，打开着的会话记在 `<状态文件夹>/latest/tui/tabs.json`；
//! 1.x 的每个终端界面各自执行。忙闲在 2.x 中有明确的时刻（`time_busy`、`time_idle`），1.x 中看最后一条消息是否写完。
//! 等待授权只存在于内存：由“命令标为执行中，却没有真正开始”得出。提问是名为 question 的工具，写有记录。

use super::sqlite::{Reader as Database, Row, Stamps};
use super::transcript::{names, Stamp};
use super::{same_folder, Agent, Millis, Process, Session, State, View, Waiting};
use rusqlite::types::Value;
use serde_json::Value as Json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 只看近期有改动的会话
const RECENT: Millis = 3 * 24 * 3600 * 1000;
/// 没有终端界面时（桌面版、网页版），多久以内有改动的视为开着
const LATELY: Millis = 3600 * 1000;
/// 瞬间即可完成的工具停留超过此时长，是在等待授权
const STALLED: Millis = 3000;
/// 1.x 中，相邻两步之间与发出消息之后，至多过多久会有新的记录
const STEP: Millis = 5000;
const REPLY: Millis = 60_000;
const EDITS: [&str; 5] = ["edit", "write", "patch", "apply_patch", "multiedit"];
const SHELLS: [&str; 2] = ["bash", "shell"];

#[derive(Default)]
pub struct OpenCode {
    stores: HashMap<PathBuf, Store>,
}

/// 一个数据库中近期的会话
#[derive(Default)]
struct Store {
    stamps: Option<Stamps>,
    records: Vec<Record>,
}

#[derive(Clone, Debug, Default)]
struct Record {
    id: String,
    parent: Option<String>,
    project: String,
    folder: PathBuf,
    title: Option<String>,
    agent: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    created: Millis,
    /// 会话、消息与工具最近一次写入的时刻
    updated: Millis,
    /// 正在执行时，本轮开始的时刻
    busy: Option<Millis>,
    /// 到此时仍没有新的记录，即视为已结束：1.x 中一步写完、下一步尚未写入时，看不出是否还有下一步
    until: Option<Millis>,
    idle: Option<Millis>,
    tools: Vec<Running>,
    /// 仍在后台执行的命令，值为开始的时刻
    jobs: Vec<Millis>,
}

/// 标为执行中的工具
#[derive(Clone, Debug)]
struct Running {
    name: String,
    since: Millis,
    /// 1.x 中，命令真正开始后才有；2.x 不提供
    begun: Option<bool>,
}

impl super::Reader for OpenCode {
    fn sessions(&mut self, view: &View) -> Vec<Session> {
        let running = view.running(&["opencode", "opencode2", "opencode-cli"], |_| false);
        let databases = databases(view, &running);
        self.stores.retain(|path, _| databases.contains(path));
        let holders = view.holders(&databases, &running);
        let mut sessions = vec![];
        for path in &databases {
            let owners: Vec<&Process> = running.iter().copied().filter(|process| holders.get(path).is_some_and(|pids| pids.contains(&process.pid))).collect();
            if owners.is_empty() {
                self.stores.remove(path);
                continue;
            }
            let store = self.stores.entry(path.clone()).or_default();
            store.update(path, view.now);
            sessions.extend(open(view, path, &store.records, &running, &owners));
        }
        sessions
    }
}

/// 各进程所用的数据库。更改位置的环境变量因进程而异
fn databases(view: &View, running: &[&Process]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = vec![];
    for process in running {
        let folder = view.environment(process, "XDG_DATA_HOME").map_or_else(|| view.home.join(".local/share"), PathBuf::from).join("opencode");
        let mut add = |path: PathBuf| {
            if !found.contains(&path) {
                found.push(path);
            }
        };
        match view.environment(process, "OPENCODE_DB") {
            Some(path) => add(folder.join(path)),
            // 预览版的文件名带有渠道
            None => names(&folder).into_iter().filter(|name| name.starts_with("opencode") && name.ends_with(".db")).for_each(|name| add(folder.join(name))),
        }
    }
    found
}

// ───────────── 打开着的会话 ─────────────

fn open(view: &View, path: &Path, records: &[Record], running: &[&Process], owners: &[&Process]) -> Vec<Session> {
    let command = |process: &Process| view.arguments(process).iter().skip(1).find(|argument| !argument.starts_with('-')).cloned();
    let serves = |process: &Process| command(process).is_some_and(|name| ["serve", "web", "acp", "service"].contains(&name.as_str()));
    let (servers, direct): (Vec<&Process>, Vec<&Process>) = owners.iter().copied().partition(|process| serves(process));
    let clients: Vec<&Process> = running.iter().copied().filter(|process| !owners.iter().any(|owner| owner.pid == process.pid) && !serves(process)).collect();

    // 执行该会话的进程：在同一文件夹中的终端界面优先，其次为后台服务
    let within = |process: &Process, record: &Record| view.folder(process).is_some_and(|folder| same_folder(&folder, &record.folder));
    let owner = |record: &Record| {
        let early = |process: &&&Process| process.started <= record.updated;
        direct.iter().filter(early).filter(|process| within(process, record)).max_by_key(|process| process.started).or_else(|| servers.iter().filter(early).max_by_key(|process| process.started)).copied()
    };
    // 进程意外退出后，记录仍停在执行中
    let active = |record: &Record| {
        let busy = record.busy.filter(|_| record.until.is_none_or(|until| view.now < until))?;
        owner(record).filter(|process| busy >= process.started - super::SETTLED)
    };

    let roots = || records.iter().filter(|record| record.parent.is_none());
    let mut shown: HashSet<&str> = HashSet::new();
    for process in clients.iter().chain(&direct) {
        let folder = view.folder(process);
        let tabs = tabs(view, process, folder.as_deref());
        let known: Vec<&str> = roots().filter(|record| tabs.contains(&record.id)).map(|record| record.id.as_str()).collect();
        if known.is_empty() {
            shown.extend(roots().filter(|record| record.updated >= process.started && within(process, record)).max_by_key(|record| record.updated).map(|record| record.id.as_str()));
        }
        shown.extend(known);
    }
    if clients.is_empty() && direct.is_empty() {
        shown.extend(roots().filter(|record| owner(record).is_some() && view.now - record.updated < LATELY).map(|record| record.id.as_str()));
    }

    let mut children: HashMap<&str, Vec<&Record>> = HashMap::new();
    for record in records {
        if let Some(parent) = &record.parent {
            children.entry(parent).or_default().push(record);
        }
    }
    let shells = Shells::new(path, records);
    let mut sessions = vec![];
    for record in roots() {
        let own = active(record);
        let mut agents = vec![];
        let mut waiting = own.and_then(|_| shells.waiting(record, view.now));
        let mut queue: Vec<(&Record, Option<&str>, u32)> = children.get(record.id.as_str()).into_iter().flatten().map(|child| (*child, None, 0)).collect();
        queue.sort_by_key(|(child, ..)| std::cmp::Reverse(child.created));
        while let Some((child, parent, depth)) = queue.pop() {
            // 自身已结束的，下级也不会仍在运行
            if active(child).is_none() {
                continue;
            }
            waiting = waiting.or_else(|| shells.waiting(child, view.now));
            agents.push(Agent {
                id: child.id.clone(),
                // 1.x 的标题附有“(@类型 subagent)”
                title: child.title.as_deref().map(|title| title.split(" (@").next().unwrap_or(title).to_string()),
                kind: child.agent.clone(),
                model: child.model.clone(),
                effort: child.effort.clone(),
                started: Some(child.created),
                active: Some(child.updated),
                parent: parent.map(str::to_string),
                depth,
            });
            let mut below: Vec<_> = children.get(child.id.as_str()).into_iter().flatten().map(|next| (*next, Some(child.id.as_str()), depth + 1)).collect();
            below.sort_by_key(|(next, ..)| std::cmp::Reverse(next.created));
            queue.extend(below);
        }
        let Some(process) = own.or_else(|| owner(record).filter(|_| shown.contains(record.id.as_str()) || !agents.is_empty())) else { continue };
        let commands = record.jobs.iter().filter(|since| **since >= process.started).count() as u32;
        let (state, since) = match waiting {
            Some((_, since)) => (State::Waiting, Some(since)),
            None if own.is_some() => (State::Busy, record.busy),
            None if !agents.is_empty() || commands > 0 => (State::Background, record.idle),
            None => (State::Idle, record.idle.or(Some(record.updated))),
        };
        sessions.push(Session {
            id: record.id.clone(),
            pid: process.pid,
            // 首条回复之前的标题只是时间
            title: record.title.clone().filter(|title| !title.starts_with("New session - ")),
            folder: Some(record.folder.to_string_lossy().into_owned()),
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

/// 终端界面中开着的标签，按所在的文件夹记录
fn tabs(view: &View, process: &Process, folder: Option<&Path>) -> HashSet<String> {
    let state = view.environment(process, "XDG_STATE_HOME").map_or_else(|| view.home.join(".local/state"), PathBuf::from).join("opencode");
    let mut found = HashSet::new();
    for channel in names(&state) {
        let Some(all) = std::fs::read(state.join(channel).join("tui/tabs.json")).ok().and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok()) else { continue };
        let here = all["cwd"].as_object().into_iter().flatten().filter(|(path, _)| folder.is_some_and(|folder| same_folder(folder, Path::new(path)))).map(|(_, group)| group);
        let ids = here.chain([&all["global"]]).filter_map(|group| group["tabs"].as_array()).flatten().filter_map(|tab| tab["sessionID"].as_str());
        found.extend(ids.map(str::to_string));
    }
    found
}

/// 判断等待处理。2.x 的命令开始执行时，在 `shell/<项目>` 中建立输出文件；没有对应文件的，是在等待授权
struct Shells {
    /// 已开始的命令，键为会话与标为执行中的时刻
    begun: HashSet<(String, Millis)>,
}

impl Shells {
    fn new(path: &Path, records: &[Record]) -> Self {
        let mut wanted: HashMap<&str, Vec<(&str, Millis)>> = HashMap::new();
        for record in records {
            for tool in record.tools.iter().filter(|tool| tool.begun.is_none() && SHELLS.contains(&tool.name.as_str())) {
                wanted.entry(&record.project).or_default().push((&record.id, tool.since));
            }
        }
        let mut begun = HashSet::new();
        for (project, mut commands) in wanted {
            let folder = path.with_file_name("shell").join(project);
            let mut files: Vec<Millis> = names(&folder).iter().filter_map(|name| Stamp::of(&folder.join(name))).filter_map(|stamp| stamp.created.or(Some(stamp.modified))).collect();
            files.sort_unstable();
            commands.sort_by_key(|(_, since)| *since);
            // 由晚到早逐一对应：各取不早于自己的、最早的一个
            for (id, since) in commands.into_iter().rev() {
                if let Some(at) = files.iter().position(|created| *created >= since - 200) {
                    files.remove(at);
                    begun.insert((id.to_string(), since));
                }
            }
        }
        Shells { begun }
    }

    fn waiting(&self, record: &Record, now: Millis) -> Option<(Waiting, Millis)> {
        record.tools.iter().find_map(|tool| {
            let stalled = now - tool.since >= STALLED;
            let name = tool.name.as_str();
            let begun = || tool.begun.unwrap_or_else(|| self.begun.contains(&(record.id.clone(), tool.since)));
            match name {
                "question" => Some((Waiting::Question, tool.since)),
                _ if stalled && EDITS.contains(&name) || stalled && SHELLS.contains(&name) && !begun() => Some((Waiting::Permission, tool.since)),
                _ => None,
            }
        })
    }
}

// ───────────── 数据库 ─────────────

impl Store {
    /// 读不到时沿用上次的结果
    fn update(&mut self, path: &Path, now: Millis) {
        let stamps = Stamps::of(path);
        if stamps.is_some() && self.stamps == stamps {
            return;
        }
        let Some(database) = Database::open(path) else { return };
        let since = Value::Integer(now - RECENT);
        let found = database.snapshot(|| if database.columns("session_v2").is_empty() { first(&database, since) } else { second(&database, since) });
        if let Some(records) = found {
            (self.records, self.stamps) = (records, stamps);
        }
    }
}

fn text(row: &Row, at: usize) -> Option<String> {
    row.text(at).map(str::to_string)
}

fn json(row: &Row, at: usize) -> Json {
    row.text(at).and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default()
}

fn string(value: &Json) -> Option<String> {
    value.as_str().filter(|text| !text.is_empty()).map(str::to_string)
}

/// 没有选择时写作 default
fn effort(value: &Json) -> Option<String> {
    string(value).filter(|effort| effort != "default")
}

/// 2.x
fn second(database: &Database, since: Value) -> Option<Vec<Record>> {
    const SESSIONS: &str = "SELECT id, parent_id, project_id, directory, title, agent, model, time_created, time_updated, time_busy, time_idle,
        (SELECT json_extract(data, '$.model') FROM session_message WHERE session_id = s.id AND type = 'assistant' ORDER BY seq DESC LIMIT 1),
        (SELECT max(time_updated) FROM session_part WHERE session_id = s.id AND time_busy > coalesce(time_idle, 0))
        FROM session_v2 s WHERE time_archived IS NULL AND (time_updated > ?1 OR time_busy > ?1)
        ORDER BY time_busy > coalesce(time_idle, 0) DESC, time_updated DESC LIMIT 100";
    const TOOLS: &str = "SELECT json_extract(data, '$.name'), coalesce(json_extract(data, '$.time.ran'), time_created) FROM session_part
        WHERE session_id = ?1 AND type = 'tool' AND json_extract(data, '$.state.status') = 'running'";
    let mut records = vec![];
    for row in database.rows(SESSIONS, &[since])? {
        let (busy, idle) = (row.integer(9), row.integer(10));
        let busy = busy.filter(|busy| *busy > idle.unwrap_or(0));
        let (chosen, last) = (json(&row, 6), json(&row, 11));
        let model = if last.is_null() { &chosen } else { &last };
        let id = text(&row, 0)?;
        let tools = if busy.is_some() { database.rows(TOOLS, &[Value::Text(id.clone())])? } else { vec![] };
        records.push(Record {
            tools: tools.iter().filter_map(|tool| Some(Running { name: text(tool, 0)?, since: tool.integer(1)?, begun: None })).collect(),
            id,
            parent: text(&row, 1),
            project: text(&row, 2).unwrap_or_default(),
            folder: text(&row, 3).unwrap_or_default().into(),
            title: text(&row, 4),
            agent: text(&row, 5),
            model: string(&model["id"]),
            effort: effort(&model["variant"]),
            created: row.integer(7)?,
            updated: [row.integer(8), row.integer(9), row.integer(10), row.integer(12)].into_iter().flatten().max()?,
            busy,
            idle,
            until: None,
            jobs: vec![],
        });
    }
    // 早先的 2.x 没有此表
    for row in database.rows("SELECT session_id, time_created FROM job WHERE status = 'running' AND kind <> 'subagent'", &[]).unwrap_or_default() {
        if let (Some(id), Some(created)) = (row.text(0), row.integer(1)) {
            records.iter_mut().filter(|record| record.id == id).for_each(|record| record.jobs.push(created));
        }
    }
    Some(records)
}

/// 1.x
fn first(database: &Database, since: Value) -> Option<Vec<Record>> {
    let archived = if database.columns("session").contains("time_archived") { "time_archived IS NULL AND" } else { "" };
    let sessions = format!("SELECT id, parent_id, project_id, directory, title, time_created, time_updated FROM session WHERE {archived} time_updated > ?1 ORDER BY time_updated DESC LIMIT 100");
    const LAST: &str = "SELECT id, data, time_created, time_updated FROM message WHERE session_id = ?1 ORDER BY time_created DESC, id DESC LIMIT 1";
    const TOOLS: &str = "SELECT json_extract(data, '$.tool'), coalesce(json_extract(data, '$.state.time.start'), time_created), json_type(data, '$.state.metadata') FROM part
        WHERE message_id = ?1 AND json_extract(data, '$.type') = 'tool' AND json_extract(data, '$.state.status') = 'running'";
    let mut records = vec![];
    for row in database.rows(&sessions, &[since])? {
        let id = text(&row, 0)?;
        let mut record = Record {
            parent: text(&row, 1),
            project: text(&row, 2).unwrap_or_default(),
            folder: text(&row, 3).unwrap_or_default().into(),
            title: text(&row, 4),
            created: row.integer(5)?,
            updated: row.integer(6)?,
            ..Record::default()
        };
        if let Some(last) = database.rows(LAST, &[Value::Text(id.clone())])?.first() {
            let (message, created) = (json(last, 1), last.integer(2)?);
            let asked = message["role"] == "user";
            let model = if asked { &message["model"] } else { &message };
            record.model = string(&model["modelID"]);
            record.effort = effort(&model["variant"]).or_else(|| effort(&message["variant"]));
            record.agent = string(&message["agent"]);
            let completed = message["time"]["completed"].as_i64();
            let between = completed.filter(|_| message["finish"] == "tool-calls").map(|completed| completed + STEP);
            record.until = if asked { Some(created + REPLY) } else { between };
            record.idle = completed;
            record.updated = record.updated.max(last.integer(3)?);
            if asked || completed.is_none() && message["error"].is_null() || between.is_some() {
                let begun = database.rows("SELECT time_created FROM message WHERE id = ?1", &[Value::Text(string(&message["parentID"]).unwrap_or_default())])?;
                record.busy = begun.first().and_then(|row| row.integer(0)).or(Some(created));
                let message = Value::Text(text(last, 0)?);
                let written = database.rows("SELECT max(time_updated) FROM part WHERE message_id = ?1", std::slice::from_ref(&message))?;
                record.updated = record.updated.max(written.first().and_then(|row| row.integer(0)).unwrap_or(0));
                let tools = database.rows(TOOLS, &[message])?;
                record.tools = tools.iter().filter_map(|tool| Some(Running { name: text(tool, 0)?, since: tool.integer(1)?, begun: Some(tool.text(2).is_some()) })).collect();
            }
        }
        records.push(Record { id, ..record });
    }
    Some(records)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Machine, Place};
    use super::*;
    use rusqlite::Connection;
    use serde_json::json;

    /// 列与 2.6.6 实际建立的一致，只留用到的
    const SECOND: &str = "
        CREATE TABLE session_v2 (id text PRIMARY KEY, project_id text NOT NULL, parent_id text, directory text NOT NULL, title text, agent text, model text,
            time_created integer NOT NULL, time_updated integer NOT NULL, time_busy integer, time_idle integer, time_archived integer);
        CREATE TABLE session_message (id text PRIMARY KEY, session_id text NOT NULL, type text NOT NULL, seq integer NOT NULL, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);
        CREATE TABLE session_part (message_id text NOT NULL, session_id text NOT NULL, ordinal integer NOT NULL, type text NOT NULL, call_id text, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);
        CREATE TABLE job (notification_id text PRIMARY KEY, id text NOT NULL, session_id text NOT NULL, kind text NOT NULL, status text NOT NULL, time_created integer NOT NULL);";
    /// 1.19.6
    const FIRST: &str = "
        CREATE TABLE session (id text PRIMARY KEY, project_id text NOT NULL, parent_id text, directory text NOT NULL, title text NOT NULL, time_created integer NOT NULL, time_updated integer NOT NULL, time_archived integer);
        CREATE TABLE message (id text PRIMARY KEY, session_id text NOT NULL, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);
        CREATE TABLE part (id text PRIMARY KEY, message_id text NOT NULL, session_id text NOT NULL, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);";

    struct Bench {
        place: Place,
        machine: Machine,
        database: Connection,
        reader: OpenCode,
        now: Millis,
    }

    impl Bench {
        fn new(schema: &str) -> Self {
            let place = Place::new();
            let folder = place.join(".local/share/opencode");
            std::fs::create_dir_all(&folder).unwrap();
            let database = Connection::open(folder.join("opencode.db")).unwrap();
            database.execute_batch("PRAGMA journal_mode = WAL").unwrap();
            database.execute_batch(schema).unwrap();
            Bench { place, machine: Machine::default(), database, reader: OpenCode::default(), now: chrono::Utc::now().timestamp_millis() }
        }

        /// ago 为多少秒之前启动
        fn process(&mut self, pid: u32, arguments: &[&str], folder: &str, ago: i64, holds: bool) {
            let files = if holds { vec![self.place.join(".local/share/opencode/opencode.db")] } else { vec![] };
            self.machine.add(pid, arguments, folder, self.now - ago * 1000, files);
        }

        fn at(&self, ago: i64) -> Millis {
            self.now - ago * 1000
        }

        fn run(&self, sql: &str) {
            self.database.execute_batch(sql).unwrap();
        }

        /// 2.x 的会话；busy 与 idle 为多少秒之前，0 为没有
        fn second(&self, id: &str, parent: Option<&str>, folder: &str, busy: i64, idle: i64) {
            let time = |ago: i64| if ago == 0 { "NULL".into() } else { self.at(ago).to_string() };
            let parent = parent.map_or("NULL".into(), |parent| format!("'{parent}'"));
            let updated = self.at(if idle == 0 { busy } else { idle });
            self.run(&format!("INSERT INTO session_v2 VALUES ('{id}', 'p', {parent}, '{folder}', '标题 {id}', NULL, '{{\"id\":\"m1\",\"providerID\":\"x\",\"variant\":\"high\"}}', {0}, {updated}, {1}, {2}, NULL)", self.at(busy), time(busy), time(idle)));
        }

        fn tool(&self, id: &str, name: &str, ago: i64) {
            let data = json!({ "type": "tool", "name": name, "state": { "status": "running", "input": {}, "metadata": {} }, "time": { "created": self.at(ago), "ran": self.at(ago) } });
            self.run(&format!("INSERT INTO session_part VALUES ('m-{id}', '{id}', 0, 'tool', 'c', {0}, {0}, '{data}')", self.at(ago)));
        }

        fn scan(&mut self) -> Vec<Session> {
            let mut found = self.machine.scan(&mut self.reader, &self.place, self.now);
            found.sort_by(|a, b| a.id.cmp(&b.id));
            found
        }

        fn states(&mut self) -> Vec<(String, State, Option<Waiting>)> {
            self.scan().into_iter().map(|session| (session.id, session.state, session.waiting)).collect()
        }
    }

    #[test]
    fn follows_the_tabs_of_a_terminal() {
        let mut bench = Bench::new(SECOND);
        bench.process(10, &["opencode"], "/work", 600, false);
        bench.process(11, &["opencode", "serve", "--service"], "/work", 600, true);
        bench.second("a", None, "/work", 60, 50);
        bench.second("b", None, "/work", 40, 30);
        bench.second("c", None, "/elsewhere", 20, 0);
        // 没有标签的记录时，取该文件夹中最近的一个；正在执行的一律列出
        let ids = |found: Vec<Session>| found.into_iter().map(|session| session.id).collect::<Vec<_>>();
        assert_eq!(ids(bench.scan()), ["b", "c"]);
        let tabs = bench.place.join(".local/state/opencode/latest/tui/tabs.json");
        std::fs::create_dir_all(tabs.parent().unwrap()).unwrap();
        std::fs::write(&tabs, json!({ "global": { "tabs": [] }, "cwd": { "/work": { "tabs": [{ "sessionID": "a" }] }, "/other": { "tabs": [{ "sessionID": "b" }] } } }).to_string()).unwrap();
        let found = bench.scan();
        assert_eq!(ids(found.clone()), ["a", "c"]);
        assert_eq!((found[0].pid, found[0].state, found[0].title.as_deref(), found[0].model.as_deref(), found[0].effort.as_deref()), (11, State::Idle, Some("标题 a"), Some("m1"), Some("high")));
        assert_eq!((found[1].state, found[1].since), (State::Busy, Some(bench.at(20))));
        // 后台服务也退出后，不再有会话
        bench.machine.clear();
        assert!(bench.scan().is_empty());
    }

    #[test]
    fn a_crashed_service_leaves_nothing_running() {
        let mut bench = Bench::new(SECOND);
        bench.second("a", None, "/work", 600, 0);
        bench.process(11, &["opencode", "serve", "--service"], "/work", 60, true);
        assert!(bench.scan().is_empty(), "服务启动之前停在执行中的，不算在内");
    }

    #[test]
    fn tells_waiting_from_running() {
        let mut bench = Bench::new(SECOND);
        bench.process(11, &["opencode", "serve"], "/", 600, true);
        for (id, tool, ago) in [("ask", "question", 1), ("edit", "edit", 10), ("fresh", "shell", 1), ("other", "webfetch", 20), ("shell", "shell", 30)] {
            bench.second(id, None, "/work", 40, 0);
            bench.tool(id, tool, ago);
        }
        let (busy, permission) = (|id: &str| (id.to_string(), State::Busy, None), |id: &str| (id.to_string(), State::Waiting, Some(Waiting::Permission)));
        let question = ("ask".to_string(), State::Waiting, Some(Waiting::Question));
        assert_eq!(bench.states(), [question.clone(), permission("edit"), busy("fresh"), busy("other"), permission("shell")]);
        // 命令开始执行时建立输出文件
        let folder = bench.place.join(".local/share/opencode/shell/p");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("sh_1.out"), "").unwrap();
        std::fs::write(folder.join("sh_2.out"), "").unwrap();
        assert_eq!(bench.states()[4], busy("shell"));
    }

    #[test]
    fn lists_subagents_and_background_work() {
        let mut bench = Bench::new(SECOND);
        bench.process(11, &["opencode", "serve"], "/", 600, true);
        bench.second("main", None, "/work", 40, 30);
        bench.second("one", Some("main"), "/work", 35, 0);
        bench.second("two", Some("one"), "/work", 20, 0);
        bench.second("done", Some("main"), "/work", 38, 32);
        let found = bench.scan();
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].state, found[0].since), (State::Background, Some(bench.at(30))));
        assert_eq!(found[0].agents.iter().map(|agent| (agent.id.as_str(), agent.parent.as_deref(), agent.depth)).collect::<Vec<_>>(), [("one", None, 0), ("two", Some("one"), 1)]);
        // 子代理等待授权，即会话等待处理
        bench.tool("two", "write", 10);
        assert_eq!(bench.scan()[0].waiting, Some(Waiting::Permission));
        bench.run("UPDATE session_v2 SET time_idle = time_busy + 1 WHERE parent_id IS NOT NULL");
        bench.run(&format!("INSERT INTO job VALUES ('n', 'j', 'main', 'shell', 'running', {}), ('o', 'k', 'main', 'shell', 'running', {})", bench.at(20), bench.at(6000)));
        assert_eq!((bench.scan()[0].state, bench.scan()[0].commands), (State::Background, 1), "上次运行遗留的不算在内");
    }

    impl Bench {
        /// 1.x 的会话，有一条提问与一条回复；completed 为多少秒之前写完，0 为尚未写完
        fn first(&self, id: &str, folder: &str, ago: i64, completed: i64, finish: &str) {
            let (asked, replied) = (self.at(ago), self.at(ago) + 5);
            self.run(&format!("INSERT INTO session VALUES ('{id}', 'p', NULL, '{folder}', '标题 {id}', {asked}, {replied}, NULL)"));
            let user = json!({ "role": "user", "time": { "created": asked }, "model": { "modelID": "m1", "providerID": "x", "variant": "low" } });
            let mut reply = json!({ "role": "assistant", "parentID": format!("u-{id}"), "agent": "build", "variant": "high", "modelID": "m1", "time": { "created": replied } });
            if completed > 0 {
                (reply["time"]["completed"], reply["finish"]) = (self.at(completed).into(), finish.into());
            }
            self.run(&format!("INSERT INTO message VALUES ('u-{id}', '{id}', {asked}, {asked}, '{user}'), ('r-{id}', '{id}', {replied}, {replied}, '{reply}')"));
        }

        fn part(&self, id: &str, tool: &str, ago: i64, begun: bool) {
            let mut data = json!({ "type": "tool", "tool": tool, "state": { "status": "running", "input": {}, "time": { "start": self.at(ago) } } });
            if begun {
                data["state"]["metadata"] = json!({ "output": "" });
            }
            self.run(&format!("INSERT INTO part VALUES ('p-{id}', 'r-{id}', '{id}', {0}, {0}, '{data}')", self.at(ago)));
        }
    }

    #[test]
    fn reads_the_first_version() {
        let mut bench = Bench::new(FIRST);
        bench.process(20, &["opencode"], "/one", 600, true);
        bench.process(21, &["opencode"], "/two", 600, true);
        bench.process(22, &["opencode"], "/three", 600, true);
        bench.first("a", "/one", 60, 50, "stop");
        bench.first("b", "/one", 40, 30, "stop");
        bench.first("c", "/two", 40, 0, "");
        bench.first("d", "/three", 40, 1, "tool-calls");
        bench.first("e", "/nobody", 20, 0, "");
        let found = bench.scan();
        assert_eq!(found.iter().map(|session| (session.id.as_str(), session.pid, session.state)).collect::<Vec<_>>(), [("b", 20, State::Idle), ("c", 21, State::Busy), ("d", 22, State::Busy)]);
        assert_eq!((found[1].since, found[1].effort.as_deref(), found[0].since), (Some(bench.at(40)), Some("high"), Some(bench.at(30))));
        // 一步写完后不再有下一步，如授权被拒绝
        bench.now += 10_000;
        assert_eq!(bench.scan()[2].state, State::Idle);
        bench.now -= 10_000;
        bench.part("c", "bash", 10, false);
        assert_eq!(bench.scan()[1].waiting, Some(Waiting::Permission));
        bench.run("UPDATE part SET data = json_set(data, '$.state.metadata', json('{\"output\":\"\"}'))");
        assert_eq!(bench.scan()[1].state, State::Busy);
    }

    #[test]
    fn follows_the_folder_given_to_the_process() {
        let mut bench = Bench::new(SECOND);
        let moved = bench.place.join("moved");
        std::fs::create_dir_all(&moved).unwrap();
        // Windows 上不能移动其中有文件打开着的文件夹
        bench.database = Connection::open_in_memory().unwrap();
        std::fs::rename(bench.place.join(".local/share/opencode"), moved.join("opencode")).unwrap();
        bench.database = Connection::open(moved.join("opencode/opencode.db")).unwrap();
        bench.second("a", None, "/work", 40, 0);
        bench.machine.add(11, &["opencode", "serve"], "/", bench.now - 600_000, vec![moved.join("opencode/opencode.db")]);
        assert!(bench.scan().is_empty());
        let mut bench = Bench { reader: OpenCode::default(), ..bench };
        bench.machine.set(11, "XDG_DATA_HOME", &moved.to_string_lossy());
        assert_eq!(bench.scan().len(), 1);
    }
}
