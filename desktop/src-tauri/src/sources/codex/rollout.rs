//! 一份 rollout 记录：开头的会话信息，以及末尾最近一轮的状态、模型与 effort。
//! 记录可达数百 MB，因此只读开头与末尾，之后只读新增部分。

use crate::contract::{Activity, Millis};
use crate::sources::transcript::{field, iso, json, lines, read, text, Follower, Object, Record, Stamp};
use crate::sources::{last_component, title, DRIFT};
use crate::t;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub parent: Option<String>,
    pub folder: Option<String>,
    pub created: Option<Millis>,
    /// 由其他会话或程序内部启动，没有自己的界面
    pub is_subagent: bool,
    pub agent_title: Option<String>,
    /// 内部任务的种类，没有名称时据以显示
    pub agent_kind: Option<String>,
}

pub struct Rollout {
    path: PathBuf,
    /// 所属的会话，取自文件名
    thread: Option<String>,
    pub meta: Option<Meta>,
    pub first_message: Option<String>,
    pub modified: Option<Millis>,
    pub model: Option<String>,
    pub effort: Option<String>,

    /// 最近若干轮；最后一项未结束时，会话正在回复
    turns: Vec<Turn>,
    /// 最后一轮的编号
    turn: Option<String>,
    /// 记录中含有明确的开始与结束事件。早期版本没有，只能由内容推断
    explicit: bool,
    pending: HashMap<String, Call>,
    /// 执行超过数秒的脚本先返回编号，之后以 wait 继续等待；键为该编号
    suspended: HashMap<String, Call>,
    /// 早期版本会把审批请求写入记录
    requested: Option<(String, Option<Millis>)>,
    policy: String,
    /// 由程序自动审批
    automatic: bool,
    last: Option<Millis>,
    follower: Follower,
    head: u64,
}

#[derive(Clone, Copy, Default)]
struct Turn {
    started: Option<Millis>,
    ended: Option<Millis>,
}

#[derive(Clone)]
struct Call {
    name: String,
    at: Option<Millis>,
    escalated: bool,
}

/// 会话此刻的状态
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub state: Activity,
    pub since: Option<Millis>,
    pub waiting_for: Option<String>,
}

const CALLS: [&str; 5] = ["function_call", "custom_tool_call", "local_shell_call", "tool_search_call", "web_search_call"];
const APPROVALS: [&str; 5] = ["exec_approval_request", "apply_patch_approval_request", "request_permissions", "request_user_input", "elicitation_request"];

/// rollout-2026-07-18T15-27-58-<会话>.jsonl；回退过的会话在其后另有 _<记录编号>。
pub fn thread_in(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("rollout-")?.strip_suffix(".jsonl")?.get(20..)?;
    let id = rest.split('_').next()?;
    is_uuid(id).then_some(id)
}

pub fn is_uuid(id: &str) -> bool {
    id.len() == 36 && uuid::Uuid::parse_str(id).is_ok()
}

impl Rollout {
    pub fn new(path: PathBuf) -> Self {
        let thread = path.file_name().and_then(|name| thread_in(name.to_str()?)).map(str::to_string);
        Rollout {
            path,
            thread,
            meta: None,
            first_message: None,
            modified: None,
            model: None,
            effort: None,
            turns: vec![],
            turn: None,
            explicit: false,
            pending: HashMap::new(),
            suspended: HashMap::new(),
            requested: None,
            policy: String::new(),
            automatic: false,
            last: None,
            follower: Follower::default(),
            head: 0,
        }
    }

    pub fn update(&mut self) {
        let Some(stamp) = Stamp::of(&self.path) else { return };
        self.modified = Some(stamp.modified);
        let mut follower = std::mem::take(&mut self.follower);
        if follower.replaced(&stamp) {
            (self.meta, self.first_message, self.model, self.effort, self.head) = (None, None, None, None, 0);
            self.restart();
        }
        if self.meta.as_ref().is_none_or(|meta| self.first_message.is_none() && !meta.is_subagent) {
            self.read_head(stamp.size);
        }
        let path = std::mem::take(&mut self.path);
        follower.tail(&path, &stamp, self);
        (self.path, self.follower) = (path, follower);
        self.modified = Some(stamp.modified.max(self.last.unwrap_or_default()));
    }

    // ───────────── 开头 ─────────────

    /// 第一行是会话信息，其中含有完整的系统提示，可达数百 KB；首条消息在其后不远处。
    fn read_head(&mut self, size: u64) {
        const LIMIT: u64 = 1 << 20;
        if self.head >= LIMIT || size <= self.head {
            return;
        }
        for window in [64 << 10, LIMIT] {
            let Some(bytes) = read(&self.path, 0, size.min(window)) else { return };
            self.head = size.min(window);
            let lines = lines(&bytes, false).0;
            if self.meta.is_none() {
                self.meta = lines.first().and_then(|line| meta(line));
            }
            self.first_message = lines.iter().filter(|line| ["\"user_message\"", "\"UserMessage\""].iter().any(|kind| head(line).contains(kind))).find_map(|line| title(&message(json(line)?.get("payload")?)?));
            if self.meta.is_some() && (self.first_message.is_some() || size <= window) {
                return;
            }
        }
    }

    // ───────────── 末尾 ─────────────

    fn event(&mut self, line: &str, head: &str, at: Option<Millis>) {
        let Some(kind) = payload_type(head) else { return };
        match kind {
            "task_started" | "turn_started" => {
                if !self.explicit {
                    self.turns.clear();
                }
                self.explicit = true;
                let started = || payload(line)?.get("started_at")?.as_f64().map(|seconds| (seconds * 1000.0) as Millis);
                self.begin(turn_id(line), at.or_else(started));
            }
            "task_complete" | "turn_complete" | "turn_aborted" => {
                if kind != "turn_aborted" {
                    self.explicit = true;
                }
                // 被新一轮取代的旧一轮，其结束记录可能晚于新一轮的开始
                if let (Some(id), Some(current)) = (turn_id(line), &self.turn) {
                    if id != *current {
                        return;
                    }
                }
                self.end(at);
            }
            "thread_settings_applied" => {
                let Some(payload) = payload(line) else { return };
                let Some(settings) = payload.get("thread_settings").and_then(Value::as_object) else { return };
                let Some(model) = text(settings, "model") else { return };
                // 复制自其他会话的设置带有原会话的编号
                if text(&payload, "thread_id").zip(self.thread.as_deref()).is_some_and(|(owner, own)| owner != own) {
                    return;
                }
                (self.model, self.effort) = (Some(model.into()), text(settings, "reasoning_effort").map(str::to_string));
            }
            "user_message" => {
                self.requested = None;
                if !self.explicit {
                    self.begin(None, at);
                }
            }
            "agent_message" if self.explicit => (),
            "agent_message" => self.end(at),
            "token_count" => (),
            _ if APPROVALS.contains(&kind) => self.requested = Some((kind.into(), at)),
            _ => self.requested = None,
        }
    }

    fn item(&mut self, line: &str, head: &str, at: Option<Millis>) {
        let Some(kind) = payload_type(head) else { return };
        self.requested = None;
        match kind {
            "message" => {
                if !self.explicit && head.contains("\"role\":\"assistant\"") {
                    self.end(at);
                }
                return;
            }
            "compaction" => return,
            _ => self.resume(),
        }
        if kind.ends_with("_output") {
            let Some(call) = field(head, "\"call_id\":\"").and_then(|id| self.pending.remove(id)).filter(|call| call.escalated) else { return };
            let cell: String = field(head, "running with cell ID ").unwrap_or_default().chars().take_while(char::is_ascii_digit).collect();
            if !cell.is_empty() {
                self.suspended.insert(cell, call);
            }
        } else if CALLS.contains(&kind) {
            let Some(payload) = payload(line) else { return };
            let Some(id) = text(&payload, "call_id") else { return };
            let name = text(&payload, "name").unwrap_or(kind);
            let input = ["arguments", "input"].iter().find_map(|key| payload.get(*key)?.as_str()).unwrap_or_default();
            let resumed = if name == "wait" { json(input).and_then(|input| self.suspended.get(text(&input, "cell_id")?).cloned()) } else { None };
            let call = resumed.unwrap_or_else(|| Call { name: name.into(), at, escalated: asks_escalation(input, payload.get("action")) });
            self.pending.insert(id.into(), call);
        }
    }

    /// 早期版本的回复以助手消息结束；其后又出现调用、结果或思考，说明仍在继续。
    fn resume(&mut self) {
        if self.explicit {
            return;
        }
        match self.turns.last_mut() {
            Some(turn) => turn.ended = None,
            None => self.begin(None, None),
        }
    }

    fn begin(&mut self, id: Option<String>, started: Option<Millis>) {
        // 助手消息之后又有新的提问，才是新的一轮；进行中追加的提问仍属于本轮
        if !self.explicit && self.turns.last().is_some_and(|turn| turn.ended.is_none()) {
            return;
        }
        self.turn = id;
        self.turns.push(Turn { started, ended: None });
        if self.turns.len() > 64 {
            self.turns.remove(0);
        }
        self.settle();
    }

    fn end(&mut self, at: Option<Millis>) {
        let ended = at.or(self.last).or(self.modified);
        if self.turns.is_empty() {
            self.turns.push(Turn::default());
        }
        if let Some(turn) = self.turns.last_mut() {
            turn.ended = ended;
        }
        self.settle();
    }

    fn settle(&mut self) {
        self.pending.clear();
        self.suspended.clear();
        self.requested = None;
    }

    // ───────────── 状态 ─────────────

    /// 进程异常退出后，记录停留在当时的状态，因此只采信本进程启动之后开始的一轮。started_after 判断某一时刻之后是否启动过命令
    pub fn condition(&self, process_start: Millis, now: Millis, started_after: impl Fn(Millis) -> bool) -> Condition {
        let start = process_start - 1000 - DRIFT;
        let last = self.turns.last();
        let Some(turn) = last.filter(|turn| turn.ended.is_none() && turn.started.or(self.last).is_some_and(|at| at >= start)) else {
            let since = last.and_then(|turn| turn.ended).or(self.last).or_else(|| self.meta.as_ref()?.created).or(self.modified);
            return Condition { state: Activity::Idle, since, waiting_for: None };
        };
        if let Some((kind, at)) = &self.requested {
            return Condition { state: Activity::Waiting, since: *at, waiting_for: Some(kind.clone()) };
        }
        // 有几项时取最近的
        let waiting = self.pending.iter().filter(|(_, call)| self.awaits_approval(call, now, &started_after)).max_by_key(|(id, call)| (call.at, *id));
        match waiting {
            Some((_, call)) => {
                let what = if call.name == "request_user_input" { "request_user_input" } else { "approval" };
                Condition { state: Activity::Waiting, since: call.at, waiting_for: Some(what.into()) }
            }
            None => Condition { state: Activity::Busy, since: turn.started, waiting_for: None },
        }
    }

    /// 现行版本不记录审批请求，由尚无结果的调用推断：需要用户批准、已过片刻，而命令仍未启动。
    fn awaits_approval(&self, call: &Call, now: Millis, started_after: impl Fn(Millis) -> bool) -> bool {
        if call.name == "request_user_input" {
            return true;
        }
        let Some(at) = call.at.filter(|at| now - at > 2000 && self.policy != "never" && !self.automatic) else { return false };
        match call.name.as_str() {
            "request_permissions" => true,
            // 应用补丁即刻完成，久无结果只能是在等待批准
            "apply_patch" => now - at > 5000,
            "exec" | "exec_command" | "shell" | "shell_command" | "local_shell_call" | "container.exec" => {
                let asks = call.escalated || call.name != "exec" && ["untrusted", "unless-trusted"].contains(&self.policy.as_str());
                asks && !started_after(at - 500 - DRIFT)
            }
            _ => false,
        }
    }

    /// 指定时刻正在进行的一轮的开始时间
    pub fn turn_at(&self, at: Millis) -> Option<Millis> {
        self.turns.iter().rev().find(|turn| turn.started.is_some_and(|started| at >= started - 1000 - DRIFT) && turn.ended.is_none_or(|ended| at <= ended))?.started
    }
}

impl Record for Rollout {
    fn restart(&mut self) {
        self.turns.clear();
        self.settle();
        (self.turn, self.explicit, self.last) = (None, false, None);
    }

    fn satisfied(&self) -> bool {
        self.explicit && self.model.is_some()
    }

    fn take(&mut self, line: &str) {
        // 类型都在行首附近；正文可达数 MB，确认需要后才解析
        let head = head(line);
        let at = field(head, "\"timestamp\":\"").and_then(iso);
        self.last = at.or(self.last);
        if head.contains("\"type\":\"response_item\"") {
            self.item(line, head, at);
        } else if head.contains("\"type\":\"event_msg\"") {
            self.event(line, head, at);
        } else if head.contains("\"type\":\"turn_context\"") {
            let Some(payload) = payload(line) else { return };
            if let Some(model) = text(&payload, "model") {
                (self.model, self.effort) = (Some(model.into()), text(&payload, "effort").map(str::to_string));
            }
            self.policy = text(&payload, "approval_policy").unwrap_or_default().into();
            self.automatic = payload.get("approvals_reviewer").is_some_and(|reviewer| !reviewer.is_null() && reviewer != "user");
        }
    }
}

// ───────────── 各行的内容 ─────────────

fn head(line: &str) -> &str {
    &line[..line.floor_char_boundary(400)]
}

fn payload_type(head: &str) -> Option<&str> {
    field(head, "\"payload\":{\"type\":\"")
}

fn payload(line: &str) -> Option<Object> {
    match json(line)?.remove("payload")? {
        Value::Object(payload) => Some(payload),
        _ => None,
    }
}

fn turn_id(line: &str) -> Option<String> {
    text(&payload(line)?, "turn_id").map(str::to_string)
}

fn message(payload: &Value) -> Option<String> {
    if let Some(text) = payload.get("message").and_then(Value::as_str) {
        return Some(text.into());
    }
    payload.get("item")?.get("content")?.as_array()?.iter().find_map(|part| part.get("text")?.as_str()).map(str::to_string)
}

/// 请求在沙盒之外执行。早期版本以布尔值表示，新版本写作 require_escalated，也可能出现在脚本正文中。
fn asks_escalation(input: &str, action: Option<&Value>) -> bool {
    const KEY: &str = "with_escalated_permissions";
    let written = |rest: &str| rest.trim_start().strip_prefix(':').is_some_and(|rest| rest.trim_start().starts_with("true"));
    input.contains("require_escalated") || action.and_then(|action| action.get(KEY)?.as_bool()) == Some(true) || input.split(&format!("\"{KEY}\"")).skip(1).any(written)
}

fn meta(line: &str) -> Option<Meta> {
    let row = json(line).filter(|row| text(row, "type") == Some("session_meta"))?;
    let payload = row.get("payload")?.as_object()?;
    let own = |key: &str| text(payload, key).map(str::to_string);
    let mut meta = Meta { parent: own("parent_thread_id"), folder: own("cwd"), created: text(payload, "timestamp").and_then(iso), ..Meta::default() };
    let Some(source) = payload.get("source").and_then(Value::as_object) else { return Some(meta) };
    meta.is_subagent = true;
    let kind = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_string);
    let subagent = source.get("subagent");
    meta.agent_kind = kind(source.get("internal")).or_else(|| kind(subagent)).or_else(|| kind(subagent?.get("other")));
    if let Some(spawn) = subagent.and_then(|detail| detail.get("thread_spawn")?.as_object()) {
        let field = |key: &str| own(key).or_else(|| text(spawn, key).map(str::to_string));
        meta.parent = meta.parent.or_else(|| text(spawn, "parent_thread_id").map(str::to_string));
        // 新版本以任务名为路径（/root/任务名），早期版本只有随机分配的昵称
        meta.agent_title = field("agent_path").and_then(|path| last_component(&path)).or_else(|| field("agent_nickname")).or_else(|| field("agent_role")).or_else(|| field("agent_type"));
    }
    Some(meta)
}

/// 内部任务的名称
pub fn kind_title(kind: &str) -> String {
    match kind {
        "review" => t!("代码审查"),
        "compact" => t!("压缩上下文"),
        "guardian" => t!("审批复核"),
        "memory_consolidation" => t!("整理记忆"),
        _ => kind.into(),
    }
}
