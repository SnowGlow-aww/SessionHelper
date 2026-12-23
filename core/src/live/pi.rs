//! Pi。每个会话一个文件：`<数据文件夹>/sessions/--<文件夹>--/<时间>_<编号>.jsonl`，首行写明编号与文件夹，其后每条记录一行，只在末尾追加。
//!
//! 哪个会话正打开着没有记录，文件也是写完即关闭，因此由进程推断：在该进程的文件夹中，它启动之后写过的最新一个。
//! 尚未写过的进程没有文件，不列出；0.99 之前的版本在首条回复写完之后才建立文件，此前同样看不到。
//! 工具在执行之前记录，回复在写完之后记录。内置的工具不需要授权，扩展的确认框也不留记录，因此没有“等待授权”。
//! 子代理由扩展启动，是上级为 Pi 的另一个 Pi 进程，多数不保存会话。

use super::transcript::{iso, json, lines, names, read, text, Follower, Object, Record, Stamp};
use super::{same_folder, Agent, Millis, Process, Session, State, View, Waiting, SETTLED};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 进程的标题。Node 以它覆盖全部参数，此后看不到脚本与选项；Bun 与 Windows 上参数仍在
const TITLES: [&str; 2] = ["pi", "pi-rpc"];
const SCRIPTS: [&str; 4] = ["cli.js", "bundle/cli.js", "rpc-entry.js", "bundle/rpc-entry.js"];
/// 随附的扩展中用于提问的工具
const QUESTIONS: [&str; 2] = ["question", "questionnaire"];

#[derive(Default)]
pub struct Pi {
    files: HashMap<PathBuf, File>,
    /// 各设置文件中的 sessionDir
    settings: HashMap<PathBuf, (Stamp, Option<String>)>,
}

/// 编号与启动时间
type Key = (u32, Millis);

struct Running<'a> {
    process: &'a Process,
    folder: PathBuf,
    /// 可能存放其会话的文件夹
    stores: Vec<PathBuf>,
    /// 上级中最近的 Pi 进程；有则为子代理
    above: Option<u32>,
}

impl Running<'_> {
    fn key(&self) -> Key {
        (self.process.pid, self.process.started)
    }

    /// 不早于此时的记录才可能由它写入。有的系统上启动时间只精确到秒
    fn since(&self) -> Millis {
        self.process.started - SETTLED
    }

    /// 打开着的可能是这个文件
    fn fits(&self, path: &Path, file: &File) -> bool {
        let written = file.log.written();
        let stored = || self.stores.iter().any(|store| path.parent() == Some(store));
        written >= Some(self.since()) && written != file.left && stored() && same_folder(&self.folder, &file.log.folder)
    }
}

impl super::Reader for Pi {
    fn sessions(&mut self, view: &View) -> Vec<Session> {
        let running = self.running(view);
        let Some(earliest) = running.iter().map(Running::since).min() else {
            *self = Pi::default();
            return vec![];
        };
        let mut seen = HashSet::new();
        for store in running.iter().flat_map(|one| &one.stores).collect::<HashSet<_>>() {
            let wanted = |folder: &Path| running.iter().any(|one| one.stores.contains(store) && same_folder(&one.folder, folder));
            for path in names(store).iter().filter(|name| name.ends_with(".jsonl")).map(|name| store.join(name)) {
                if let Some(stamp) = Stamp::of(&path).filter(|stamp| stamp.modified >= earliest) {
                    self.files.entry(path.clone()).or_default().update(&path, stamp, wanted);
                    seen.insert(path);
                }
            }
        }
        self.files.retain(|path, _| seen.contains(path));

        let logs = self.assign(&running);
        let mut sessions = vec![];
        for (one, log) in running.iter().zip(&logs).filter(|(one, _)| one.above.is_none()) {
            let Some(log) = log else { continue };
            let mut agents = vec![];
            subagents(&running, &logs, one.process.pid, None, &mut agents);
            // 恰有一个子代理，也恰有一个派出它的调用时，类型与任务写在调用中
            if let ([call], [agent]) = (log.calls.as_slice(), agents.as_mut_slice()) {
                if call.name == "subagent" && agent.title.is_none() {
                    (agent.kind, agent.title) = (call.agent.clone().or(agent.kind.take()), call.task.clone());
                }
            }
            let ended = log.ended.or(log.written());
            let (state, since) = match log.busy(one.since()) {
                Some(_) if log.asks() => (State::Waiting, log.turn.last().copied()),
                Some(begun) => (State::Busy, Some(begun)),
                None if !agents.is_empty() => (State::Background, ended),
                None => (State::Idle, ended),
            };
            sessions.push(Session {
                id: log.id.clone(),
                pid: one.process.pid,
                title: log.title(),
                folder: Some(log.folder.to_string_lossy().into_owned()),
                state,
                since,
                model: log.model.clone(),
                effort: log.effort.clone(),
                waiting: (state == State::Waiting).then_some(Waiting::Question),
                agents,
                ..Session::default()
            });
        }
        sessions
    }
}

// ───────────── 进程 ─────────────

impl Pi {
    /// 由新到旧
    fn running<'a>(&mut self, view: &'a View) -> Vec<Running<'a>> {
        let script = |path: &str| path.ends_with("/pi") || path.split_once("/pi-coding-agent/dist/").is_some_and(|(_, file)| SCRIPTS.contains(&file));
        let titled = |process: &&Process| view.arguments(process).first().is_some_and(|title| TITLES.contains(&title.as_str()));
        let mut list = view.running(&TITLES, script);
        list.extend(view.running(&["node", "bun"], |_| false).into_iter().filter(titled));
        list.sort_by_key(|process| Reverse((process.started, process.pid)));
        list.dedup_by_key(|process| process.pid);
        let above = |process: &'a Process| {
            let mut at = process;
            for _ in 0..32 {
                at = view.alive(at.parent?, Some(at.started))?;
                if list.iter().any(|one| one.pid == at.pid) {
                    return Some(at.pid);
                }
            }
            None
        };
        list.iter().map(|process| {
            let folder = view.folder(process).unwrap_or_default();
            Running { process, stores: self.stores(view, process, &folder), folder, above: above(process) }
        }).collect()
    }

    /// 默认按工作文件夹分开存放；另行指定的，全部放在同一处。各处都看，不必区分以哪个为准
    fn stores(&mut self, view: &View, process: &Process, folder: &Path) -> Vec<PathBuf> {
        if view.arguments(process).iter().any(|argument| argument == "--no-session") {
            return vec![];
        }
        let home = |path: &str| Some(view.home.join(path.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']))?.trim_start_matches(['/', '\\'])));
        let full = |path: String| home(&path).unwrap_or_else(|| folder.join(&path));
        let data = view.option(process, &["--agent-dir"]).or_else(|| view.environment(process, "PI_CODING_AGENT_DIR")).map_or_else(|| view.home.join(".pi/agent"), full);
        let given = [view.option(process, &["--session-dir"]), view.environment(process, "PI_CODING_AGENT_SESSION_DIR"), self.setting(data.join("settings.json"))];
        let mut stores = vec![data.join("sessions").join(encoded(folder))];
        stores.extend(given.into_iter().flatten().map(full));
        stores
    }

    fn setting(&mut self, path: PathBuf) -> Option<String> {
        let stamp = Stamp::of(&path)?;
        if self.settings.get(&path).is_none_or(|(known, _)| *known != stamp) {
            let all = String::from_utf8(read(&path, 0, stamp.size)?).ok().and_then(|all| json(&all));
            self.settings.insert(path.clone(), (stamp, all.and_then(|all| text(&all, "sessionDir").map(str::to_string))));
        }
        self.settings.get(&path)?.1.clone()
    }

    /// 各进程打开着的会话，次序与 running 相同
    fn assign(&mut self, running: &[Running]) -> Vec<Option<&Log>> {
        // 所属的进程已退出，且此后没有新记录的，不会由其他进程打开着
        for file in self.files.values_mut() {
            if file.owner.is_some_and(|owner| running.iter().all(|one| one.key() != owner)) {
                file.left = file.log.written();
            }
        }
        // 此进程启动之前，已由更早的进程写过的，多半仍属于后者
        let others = |one: &Running, path: &Path, file: &File| {
            let before = |other: &Running| file.log.times.iter().any(|time| *time >= file.log.created && (other.since()..one.since()).contains(time));
            running.iter().any(|other| other.process.started < one.process.started && before(other) && other.fits(path, file))
        };
        let mut chosen: Vec<Option<&Path>> = vec![None; running.len()];
        for certain in [true, false] {
            for (at, one) in running.iter().enumerate() {
                if chosen[at].is_some() || !certain && one.above.is_some() {
                    continue;
                }
                let free = |path: &Path, file: &File| !chosen.contains(&Some(path)) && one.fits(path, file) && !(certain && others(one, path, file));
                let newest = self.files.iter().filter(|(path, file)| free(path, file)).max_by_key(|(path, file)| (file.log.written(), *path));
                chosen[at] = newest.map(|(path, _)| path.as_path());
            }
        }
        // 无从区分的几个进程，沿用上次的对应，以免随写入的先后来回交换
        for (at, one) in running.iter().enumerate() {
            if let Some(last) = chosen.iter().position(|path| path.is_some_and(|path| self.files[path].owner == Some(one.key()))) {
                chosen.swap(at, last);
            }
        }
        let chosen: Vec<Option<PathBuf>> = chosen.into_iter().map(|path| path.map(Path::to_path_buf)).collect();
        for (path, file) in &mut self.files {
            file.owner = chosen.iter().position(|one| one.as_ref() == Some(path)).map(|at| running[at].key());
        }
        chosen.iter().map(|path| Some(&self.files.get(path.as_ref()?)?.log)).collect()
    }
}

/// 会话所在文件夹的名称
fn encoded(folder: &Path) -> String {
    // 末尾的分隔符不计
    let folder = folder.components().collect::<PathBuf>().to_string_lossy().into_owned();
    format!("--{}--", folder.strip_prefix(['/', '\\']).unwrap_or(&folder).replace(['/', '\\', ':'], "-"))
}

/// above 启动的子代理，以及它们各自的下级
fn subagents(running: &[Running], logs: &[Option<&Log>], above: u32, parent: Option<&Agent>, found: &mut Vec<Agent>) {
    for (one, log) in running.iter().zip(logs).rev().filter(|(one, _)| one.above == Some(above)) {
        let agent = Agent {
            // 会话的编号要等写过才有，而不保存会话的始终没有
            id: one.process.pid.to_string(),
            title: log.and_then(Log::title),
            kind: Some("subagent".into()),
            model: log.and_then(|log| log.model.clone()),
            effort: log.and_then(|log| log.effort.clone()),
            started: Some(one.process.started),
            active: log.and_then(Log::written),
            parent: parent.map(|parent| parent.id.clone()),
            depth: parent.map_or(0, |parent| parent.depth + 1),
        };
        found.push(agent.clone());
        subagents(running, logs, one.process.pid, Some(&agent), found);
    }
}

// ───────────── 记录 ─────────────

#[derive(Default)]
struct File {
    stamp: Option<Stamp>,
    follower: Follower,
    log: Log,
    owner: Option<Key>,
    /// 所属的进程退出时，最后一条记录的时刻
    left: Option<Millis>,
}

impl File {
    /// 文件夹不是所要的（wanted），只读开头
    fn update(&mut self, path: &Path, stamp: Stamp, wanted: impl Fn(&Path) -> bool) {
        if self.stamp == Some(stamp) {
            return;
        }
        if self.follower.replaced(&stamp) || self.log.id.is_empty() {
            self.log = Log::head(path, stamp.size);
        }
        if !self.log.id.is_empty() && wanted(&self.log.folder) {
            self.follower.tail(path, &stamp, &mut self.log);
            self.stamp = Some(stamp);
        }
    }
}

#[derive(Default)]
struct Log {
    id: String,
    folder: PathBuf,
    created: Millis,
    name: Option<String>,
    /// 首条消息
    first: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    /// 各条记录的时刻
    times: Vec<Millis>,
    /// 最近一轮中各条记录的时刻
    turn: Vec<Millis>,
    /// 这一轮结束的时刻
    ended: Option<Millis>,
    /// 因出错而结束的，那条回复的编号
    failed: Option<String>,
    /// 还没有结果的工具调用
    calls: Vec<Call>,
    /// 已读到这一轮的开头
    whole: bool,
}

struct Call {
    id: String,
    name: String,
    /// 只有派出子代理的调用才有
    agent: Option<String>,
    task: Option<String>,
}

impl Log {
    /// 编号、文件夹与首条消息在开头；首条消息之前是系统提示，可能很长
    fn head(path: &Path, size: u64) -> Self {
        let mut log = Log::default();
        for window in [64 << 10, 1 << 20] {
            log = Log::default();
            let bytes = read(path, 0, window).unwrap_or_default();
            lines(&bytes, false).0.into_iter().for_each(|line| log.take(line));
            if log.first.is_some() || size <= window {
                break;
            }
        }
        log
    }

    fn title(&self) -> Option<String> {
        self.name.clone().or_else(|| self.first.clone())
    }

    fn written(&self) -> Option<Millis> {
        self.times.iter().max().copied()
    }

    /// 正在进行的一轮开始的时刻。进程启动之前的记录不算：上次意外退出时，记录停在一轮的中途
    fn busy(&self, since: Millis) -> Option<Millis> {
        self.turn.iter().find(|time| self.ended.is_none() && **time >= since).copied()
    }

    /// 同时执行的几个工具，结果要等全部完成才写入，因此只在全部为提问时才能确定
    fn asks(&self) -> bool {
        !self.calls.is_empty() && self.calls.iter().all(|call| QUESTIONS.contains(&call.name.as_str()))
    }

    fn message(&mut self, id: Option<&str>, message: &Object, time: Millis) {
        match text(message, "role") {
            Some("user") => {
                if self.ended.is_some() {
                    self.turn.clear();
                }
                (self.ended, self.failed, self.whole) = (None, None, true);
                self.calls.clear();
                self.turn.push(time);
                if self.first.is_none() {
                    self.first = asked(message);
                }
            }
            Some("toolResult") => {
                self.calls.retain(|call| Some(call.id.as_str()) != text(message, "toolCallId"));
                self.turn.push(time);
            }
            Some("assistant") => {
                self.model = text(message, "model").map(str::to_string).or(self.model.take());
                self.effort = text(message, "thinkingLevel").map(str::to_string).or(self.effort.take());
                let stopped = text(message, "stopReason").unwrap_or_default();
                self.calls = if ["error", "aborted"].contains(&stopped) { vec![] } else { calls(message) };
                if self.calls.is_empty() {
                    (self.ended, self.whole) = (Some(time), true);
                    self.failed = id.filter(|_| ["error", "length"].contains(&stopped)).map(str::to_string);
                    return;
                }
                // 由扩展发起的一轮，没有用户消息；出错之后的则是重试
                if self.ended.take().is_some() && self.failed.take().is_none() {
                    self.turn.clear();
                }
                self.turn.push(time);
            }
            _ => {}
        }
    }
}

impl Record for Log {
    fn restart(&mut self) {
        let Log { id, folder, created, name, first, .. } = std::mem::take(self);
        *self = Log { id, folder, created, name, first, times: vec![created], ..Log::default() };
    }

    fn take(&mut self, line: &str) {
        let Some(entry) = json(line) else { return };
        let Some(time) = text(&entry, "timestamp").and_then(iso) else { return };
        let string = |key: &str| text(&entry, key).map(str::to_string);
        match text(&entry, "type") {
            Some("session") => (self.id, self.folder, self.created) = (string("id").unwrap_or_default(), string("cwd").unwrap_or_default().into(), time),
            // 在会话列表中可以为没有打开的会话改名，因此不算作写过
            Some("session_info") => {
                self.name = string("name").map(|name| name.trim().to_string()).filter(|name| !name.is_empty());
                return;
            }
            Some("model_change") => self.model = string("modelId"),
            Some("thinking_level_change") => self.effort = string("thinkingLevel"),
            // 重试之前，先将出错的回复移出上下文
            Some("context_edit") if self.failed.is_some() && self.failed.as_deref() == text(&entry, "targetId") && entry.get("replacement") == Some(&Value::Null) => {
                (self.ended, self.failed) = (None, None);
                self.turn.push(time);
            }
            Some("message") => {
                if let Some(message) = entry.get("message").and_then(Value::as_object) {
                    self.message(text(&entry, "id"), message, time);
                }
            }
            _ => {}
        }
        self.times.push(time);
    }

    fn satisfied(&self) -> bool {
        self.whole && self.model.is_some() && self.name.is_some()
    }
}

fn calls(message: &Object) -> Vec<Call> {
    let parts = message.get("content").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object);
    parts.filter(|part| text(part, "type") == Some("toolCall")).filter_map(|part| {
        let given = |key: &str| part.get("arguments")?.as_object().and_then(|all| text(all, key)).map(str::to_string);
        let name = text(part, "name")?.to_string();
        let (agent, task) = if name == "subagent" { (given("agent"), given("task")) } else { (None, None) };
        Some(Call { id: text(part, "id")?.into(), name, agent, task })
    }).collect()
}

/// 用户消息的开头。以 /skill:名称 发出的，前面是技能的全文，其后才是输入的文字
fn asked(message: &Object) -> Option<String> {
    let all = match message.get("content")? {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => return None,
    };
    let skill = all.strip_prefix("<skill name=\"").and_then(|rest| Some((rest.split_once('"')?.0, rest.split_once("</skill>")?.1.trim())));
    let words = match skill {
        Some((name, "")) => name,
        Some((_, rest)) => rest,
        None => all.trim(),
    };
    Some(words.chars().take(200).collect()).filter(|words: &String| !words.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Machine, Place};
    use super::super::transcript::testing::bytes_read;
    use super::*;
    use serde_json::json;
    use std::io::Write;

    struct Bench {
        place: Place,
        machine: Machine,
        reader: Pi,
        now: Millis,
    }

    impl Bench {
        fn new() -> Self {
            Bench { place: Place::new(), machine: Machine::default(), reader: Pi::default(), now: chrono::Utc::now().timestamp_millis() }
        }

        fn at(&self, ago: i64) -> Millis {
            self.now - ago * 1000
        }

        /// Node 上的进程：参数已被标题覆盖。ago 为多少秒之前启动
        fn process(&mut self, pid: u32, folder: &str, ago: i64) {
            self.machine.add(pid, &["pi", "", ""], folder, self.at(ago), vec![]);
        }

        fn path(&self, folder: &str, id: &str) -> PathBuf {
            self.place.join(".pi/agent/sessions").join(encoded(Path::new(folder))).join(format!("2026-12-23T01-00-00-000Z_{id}.jsonl"))
        }

        /// 新的会话，记录的写法与 1.11.0 实际写出的一致，只留用到的
        fn open(&self, folder: &str, id: &str, ago: i64) -> PathBuf {
            let path = self.path(folder, id);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            self.add(&path, ago, json!({ "type": "session", "version": 3, "id": id, "cwd": folder }));
            self.add(&path, ago, json!({ "type": "model_change", "id": "m", "provider": "x", "modelId": "m1" }));
            self.add(&path, ago, json!({ "type": "thinking_level_change", "id": "t", "thinkingLevel": "high" }));
            path
        }

        fn add(&self, path: &Path, ago: i64, mut entry: Value) {
            entry["timestamp"] = chrono::DateTime::from_timestamp_millis(self.at(ago)).unwrap().to_rfc3339().into();
            writeln!(std::fs::OpenOptions::new().append(true).open(path).unwrap(), "{entry}").unwrap();
        }

        fn ask(&self, path: &Path, ago: i64, text: &str) {
            self.add(path, ago, json!({ "type": "message", "id": "u", "message": { "role": "user", "content": [{ "type": "text", "text": text }] } }));
        }

        fn reply(&self, path: &Path, ago: i64, stop: &str) {
            let message = json!({ "role": "assistant", "content": [{ "type": "text", "text": "好" }], "model": "m2", "stopReason": stop, "thinkingLevel": "low" });
            self.add(path, ago, json!({ "type": "message", "id": format!("r{ago}"), "message": message }));
        }

        fn call(&self, path: &Path, ago: i64, tools: &[(&str, &str, Value)]) {
            let calls: Vec<Value> = tools.iter().map(|(id, name, arguments)| json!({ "type": "toolCall", "id": id, "name": name, "arguments": arguments })).collect();
            self.add(path, ago, json!({ "type": "message", "id": "c", "message": { "role": "assistant", "content": calls, "model": "m2", "stopReason": "toolUse" } }));
        }

        fn result(&self, path: &Path, ago: i64, id: &str) {
            self.add(path, ago, json!({ "type": "message", "id": "o", "message": { "role": "toolResult", "toolCallId": id, "content": [] } }));
        }

        fn scan(&mut self) -> Vec<Session> {
            let mut found = self.machine.scan(&mut self.reader, &self.place, self.now);
            found.sort_by(|a, b| a.id.cmp(&b.id));
            found
        }

        fn owners(&mut self) -> Vec<(String, u32)> {
            self.scan().into_iter().map(|session| (session.id, session.pid)).collect()
        }

        /// 唯一一个会话的状态，以及多少秒之前开始
        fn state(&mut self) -> (State, i64) {
            let found = self.scan();
            assert_eq!(found.len(), 1);
            (found[0].state, (self.now - found[0].since.unwrap()) / 1000)
        }
    }

    #[test]
    fn lists_what_the_process_has_written() {
        let mut bench = Bench::new();
        bench.process(10, "/work/a", 600);
        assert!(bench.scan().is_empty(), "尚未写过的进程没有文件");
        let old = bench.open("/work/a", "old", 900);
        bench.ask(&old, 900, "先前的");
        assert!(bench.scan().is_empty(), "启动之前写的，不是它打开的");
        // 两个文件夹的会话存放在同一处
        let other = bench.path("/work/a", "other");
        std::fs::write(&other, "").unwrap();
        bench.add(&other, 5, json!({ "type": "session", "id": "other", "cwd": "/work-a" }));
        let path = bench.open("/work/a", "one", 300);
        bench.ask(&path, 290, "看看这里\n有什么");
        bench.reply(&path, 280, "stop");
        let found = bench.scan();
        assert_eq!(found, [Session {
            id: "one".into(),
            pid: 10,
            title: Some("看看这里\n有什么".into()),
            folder: Some("/work/a".into()),
            state: State::Idle,
            since: Some(bench.at(280)),
            model: Some("m2".into()),
            effort: Some("low".into()),
            ..Session::default()
        }]);
        bench.add(&path, 200, json!({ "type": "session_info", "id": "n", "name": " 新的名称 " }));
        bench.add(&path, 200, json!({ "type": "model_change", "id": "m", "provider": "x", "modelId": "m3" }));
        bench.add(&path, 200, json!({ "type": "thinking_level_change", "id": "t", "thinkingLevel": "xhigh" }));
        // 给没有打开的会话改名，不算打开
        bench.add(&old, 100, json!({ "type": "session_info", "id": "n", "name": "改名" }));
        let found = bench.scan();
        assert_eq!((found.len(), found[0].title.as_deref(), found[0].model.as_deref(), found[0].effort.as_deref()), (1, Some("新的名称"), Some("m3"), Some("xhigh")));
        bench.add(&path, 190, json!({ "type": "session_info", "id": "n", "name": "" }));
        assert_eq!(bench.scan()[0].title.as_deref(), Some("看看这里\n有什么"));
        // 继续较早的会话
        bench.ask(&old, 20, "继续");
        assert_eq!(bench.owners(), [("old".into(), 10)]);
        bench.machine.clear();
        assert!(bench.scan().is_empty());
        assert!(bench.reader.files.is_empty());
    }

    #[test]
    fn follows_a_turn() {
        let mut bench = Bench::new();
        bench.process(10, "/work", 600);
        let path = bench.open("/work", "one", 500);
        bench.ask(&path, 400, "开始");
        assert_eq!(bench.state(), (State::Busy, 400));
        bench.call(&path, 390, &[("1", "bash", json!({})), ("2", "read", json!({}))]);
        bench.result(&path, 380, "1");
        bench.result(&path, 380, "2");
        bench.ask(&path, 370, "补充一句");
        assert_eq!(bench.state(), (State::Busy, 400), "中途补充的，仍是同一轮");
        bench.reply(&path, 360, "stop");
        bench.add(&path, 350, json!({ "type": "usage", "id": "x", "kind": "cache_warm" }));
        assert_eq!(bench.state(), (State::Idle, 360));
        bench.ask(&path, 340, "再来");
        assert_eq!(bench.state(), (State::Busy, 340));
        // 中断时，写到一半的调用不会执行
        bench.add(&path, 330, json!({ "type": "message", "id": "c", "message": { "role": "assistant", "content": [{ "type": "toolCall", "id": "0", "name": "edit" }], "stopReason": "aborted" } }));
        assert_eq!(bench.state(), (State::Idle, 330));
        // 扩展发起的一轮没有用户消息；写到上限时，截断的调用以失败告终，随后继续
        bench.add(&path, 320, json!({ "type": "message", "id": "c", "message": { "role": "assistant", "content": [{ "type": "toolCall", "id": "3", "name": "edit" }], "stopReason": "length" } }));
        assert_eq!(bench.state(), (State::Busy, 320));
        bench.result(&path, 310, "3");
        // 出错后重试，其间仍在运行；不再重试的即已结束
        bench.reply(&path, 300, "error");
        assert_eq!(bench.state(), (State::Idle, 300));
        bench.add(&path, 300, json!({ "type": "context_edit", "id": "e", "targetId": "r300", "replacement": null }));
        assert_eq!(bench.state(), (State::Busy, 320));
        bench.reply(&path, 290, "error");
        bench.add(&path, 285, json!({ "type": "context_edit", "id": "e", "targetId": "r300", "replacement": null }));
        assert_eq!(bench.state(), (State::Idle, 290));
        // 0.87 之前的重试不留记录，由其后的回复得知
        bench.call(&path, 280, &[("4", "bash", json!({}))]);
        assert_eq!(bench.state(), (State::Busy, 320));
    }

    #[test]
    fn waits_for_an_answer() {
        let mut bench = Bench::new();
        bench.process(10, "/work", 600);
        let path = bench.open("/work", "one", 500);
        bench.ask(&path, 400, "问我");
        bench.call(&path, 390, &[("1", "bash", json!({})), ("2", "question", json!({}))]);
        assert_eq!(bench.state(), (State::Busy, 400));
        bench.result(&path, 380, "1");
        assert_eq!(bench.state(), (State::Waiting, 380));
        assert_eq!(bench.scan()[0].waiting, Some(Waiting::Question));
        bench.result(&path, 370, "2");
        assert_eq!((bench.state(), bench.scan()[0].waiting), ((State::Busy, 400), None));
    }

    #[test]
    fn a_crash_leaves_nothing_running() {
        let mut bench = Bench::new();
        let path = bench.open("/work", "one", 900);
        bench.ask(&path, 890, "问我");
        bench.call(&path, 880, &[("1", "question", json!({}))]);
        bench.process(10, "/work", 600);
        assert!(bench.scan().is_empty());
        // 重新打开后，只选了模型
        bench.add(&path, 500, json!({ "type": "model_change", "id": "m", "modelId": "m9" }));
        assert_eq!(bench.state(), (State::Idle, 500));
        bench.ask(&path, 400, "继续");
        assert_eq!(bench.state(), (State::Busy, 400));
    }

    #[test]
    fn counts_subagents() {
        let mut bench = Bench::new();
        bench.process(10, "/work", 600);
        let path = bench.open("/work", "one", 500);
        bench.ask(&path, 400, "派出去");
        bench.call(&path, 390, &[("1", "subagent", json!({ "agent": "scout", "task": "找一找" }))]);
        bench.process(20, "/work", 389);
        bench.machine.set_parent(20, 10);
        let found = bench.scan();
        assert_eq!((found.len(), found[0].state), (1, State::Busy));
        assert_eq!(found[0].agents, [Agent { id: "20".into(), title: Some("找一找".into()), kind: Some("scout".into()), started: Some(bench.at(389)), ..Agent::default() }]);
        // 由命令启动的，保存自己的会话，不会当作上级打开的
        bench.machine.add(29, &["zsh"], "/work", bench.at(301), vec![]);
        bench.machine.set_parent(29, 20);
        bench.process(30, "/work", 300);
        bench.machine.set_parent(30, 29);
        let own = bench.open("/work", "two", 299);
        bench.ask(&own, 299, "细看");
        let found = bench.scan();
        assert_eq!((found.len(), found[0].id.as_str()), (1, "one"));
        let agents: Vec<_> = found[0].agents.iter().map(|agent| (agent.id.as_str(), agent.title.as_deref(), agent.model.as_deref(), agent.parent.as_deref(), agent.depth)).collect();
        assert_eq!(agents, [("20", None, None, None, 0), ("30", Some("细看"), Some("m1"), Some("20"), 1)]);
        // 回复结束后仍在运行
        bench.result(&path, 280, "1");
        bench.reply(&path, 270, "stop");
        assert_eq!(bench.state(), (State::Background, 270));
        bench.machine.remove(20);
        bench.machine.remove(30);
        bench.reply(&own, 100, "stop");
        assert_eq!((bench.state(), bench.owners()), ((State::Idle, 270), vec![("one".into(), 10)]));
        // 继续的会话在更早的进程运行时写过，但不会是子代理的
        let resumed = bench.open("/work", "three", 590);
        bench.process(50, "/work", 90);
        bench.process(51, "/work", 80);
        bench.machine.set_parent(51, 50);
        bench.ask(&resumed, 70, "继续");
        bench.reply(&path, 60, "stop");
        assert_eq!(bench.owners(), [("one".into(), 10), ("three".into(), 50)]);
        bench.machine.remove(50);
        bench.machine.remove(51);
        // 上级没有会话的，不列出
        bench.process(40, "/elsewhere", 50);
        bench.process(41, "/elsewhere", 40);
        bench.machine.set_parent(41, 40);
        assert_eq!(bench.scan().len(), 1);
    }

    #[test]
    fn tells_processes_in_one_folder_apart() {
        let mut bench = Bench::new();
        bench.process(10, "/work", 600);
        let first = bench.open("/work", "a", 500);
        bench.ask(&first, 500, "一");
        bench.process(20, "/work", 400);
        bench.call(&first, 390, &[("1", "bash", json!({}))]);
        // 后启动的尚未写过；先启动的一轮跨过了它的启动
        assert_eq!((bench.owners(), bench.state()), (vec![("a".into(), 10)], (State::Busy, 500)));
        let second = bench.open("/work", "b", 300);
        bench.ask(&second, 300, "二");
        let both = [("a".to_string(), 10), ("b".to_string(), 20)];
        assert_eq!(bench.owners(), both);
        bench.reply(&first, 200, "stop");
        assert_eq!(bench.owners(), both);
        // 不知道先前的情况时，得出的相同
        bench.reader = Pi::default();
        assert_eq!(bench.owners(), both);
        // 后启动的退出后，它的会话较新，但不会是先启动的打开着的
        bench.reply(&second, 100, "stop");
        assert_eq!(bench.owners(), both);
        bench.machine.remove(20);
        assert_eq!(bench.owners(), both[..1]);
        bench.ask(&second, 50, "由先启动的继续");
        assert_eq!(bench.owners(), [("b".into(), 10)]);
    }

    #[test]
    fn keeps_the_pairs_it_cannot_tell_apart() {
        let mut bench = Bench::new();
        bench.process(10, "/work", 600);
        bench.process(20, "/work", 500);
        let (first, second) = (bench.open("/work", "a", 400), bench.open("/work", "b", 300));
        let before = bench.owners();
        for (path, ago) in [(&first, 200), (&second, 150), (&first, 100)] {
            bench.ask(path, ago, "继续");
            assert_eq!(bench.owners(), before);
        }
    }

    #[test]
    fn reads_only_what_was_added() {
        let mut bench = Bench::new();
        bench.process(10, "/work", 600);
        let path = bench.open("/work", "one", 500);
        bench.ask(&path, 490, "<skill name=\"整理\" location=\"/s\">\n全文\n</skill>\n\n把这些排好");
        for at in 0..40 {
            if at == 20 {
                bench.add(&path, 460, json!({ "type": "session_info", "id": "n", "name": "名称" }));
            }
            bench.ask(&path, 460, &"长".repeat(20_000));
            bench.reply(&path, 450, "stop");
        }
        assert!(std::fs::metadata(&path).unwrap().len() > 2 << 20);
        assert_eq!(bench.scan()[0].title.as_deref(), Some("名称"));
        bench.add(&path, 440, json!({ "type": "session_info", "id": "n", "name": "" }));
        assert_eq!(bench.scan()[0].title.as_deref(), Some("把这些排好"));
        assert_eq!(bytes_read(|| assert_eq!(bench.state(), (State::Idle, 450))), 0);
        let size = std::fs::metadata(&path).unwrap().len();
        bench.ask(&path, 20, "再来");
        let added = std::fs::metadata(&path).unwrap().len() - size;
        assert_eq!(bytes_read(|| assert_eq!(bench.state(), (State::Busy, 20))), added);
        // 一轮很长，开头不在末尾的一段中
        for at in 0..10 {
            bench.call(&path, 14, &[(&at.to_string(), "write", json!({ "text": "长".repeat(20_000) }))]);
            bench.result(&path, 13, &at.to_string());
        }
        bench.add(&path, 12, json!({ "type": "session_info", "id": "n", "name": "名称" }));
        bench.reader = Pi::default();
        assert_eq!(bench.state(), (State::Busy, 20));
        // 末行只写了一半
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        write!(file, "{{\"type\":\"message\"").unwrap();
        assert_eq!(bench.state(), (State::Busy, 20));
    }

    #[test]
    fn recognises_the_process() {
        let mut bench = Bench::new();
        let package = "/lib/node_modules/@earendil-works/pi-coding-agent/dist";
        let commands: [&[&str]; 8] = [
            &["/opt/pi", "--continue"],
            &["/bin/node", "/usr/local/bin/pi"],
            &["/bin/node", "--no-warnings", &format!("{package}/bundle/cli.js")],
            &["/bin/bun", "C:\\n\\node_modules\\@mariozechner\\pi-coding-agent\\dist\\cli.js", "-p", "你好"],
            &["/bin/node", &format!("{package}/bundle/rpc-entry.js")],
            &["/bin/node", "/work/pi-coding-agent/scripts/cli.js"],
            &["/bin/node", "/work/server.js"],
            &["/bin/bun", &format!("{package}/bundle/cli.js"), "--no-session"],
        ];
        for (at, command) in commands.iter().enumerate() {
            let folder = format!("/work/{at}");
            bench.machine.add(at as u32, command, &folder, bench.at(100), vec![]);
            let path = bench.open(&folder, &at.to_string(), 50);
            bench.ask(&path, 50, "你好");
        }
        assert_eq!(bench.owners(), [0, 1, 2, 3, 4].map(|at: u32| (at.to_string(), at)));
    }

    #[test]
    fn follows_the_folder_given_to_the_process() {
        let mut bench = Bench::new();
        let write = |path: &str| {
            let path = bench.place.write(path, "");
            bench.add(&path, 50, json!({ "type": "session", "id": path.file_stem().unwrap().to_str().unwrap(), "cwd": "/work" }));
        };
        write("data/sessions/--work--/a.jsonl");
        write("one/b.jsonl");
        write("two/c.jsonl");
        bench.process(10, "/work", 100);
        assert!(bench.scan().is_empty());
        bench.machine.set(10, "PI_CODING_AGENT_DIR", "~/data");
        assert_eq!(bench.owners(), [("a".into(), 10)]);
        bench.machine.set(10, "PI_CODING_AGENT_DIR", "");
        bench.machine.set(10, "PI_CODING_AGENT_SESSION_DIR", &bench.place.join("one").to_string_lossy());
        assert_eq!(bench.owners(), [("b".into(), 10)]);
        bench.machine.set(10, "PI_CODING_AGENT_SESSION_DIR", "");
        bench.place.write(".pi/agent/settings.json", r#"{ "sessionDir": "~/two" }"#);
        assert_eq!(bench.owners(), [("c".into(), 10)]);
        assert_eq!(bytes_read(|| assert_eq!(bench.scan().len(), 1)), 0);
        assert_eq!(["/", "/work/a b/", r"C:\Users\x"].map(|folder| encoded(Path::new(folder))), ["----", "--work-a b--", "--C--Users-x--"]);
    }
}
