//! 对话记录与 workflow 的 journal。

use crate::contract::{Agent, Millis};
use crate::sources::transcript::{is_true, json, stated, text, Follower, Object, Record, Stamp};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// 一份对话记录（jsonl）末尾的内容：最近一次请求使用的模型与 effort，以及是否已经停下
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tail {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// 最后一条回复已正常结束，之后没有新的请求
    pub ended: bool,
    /// 最后一条记录是“被用户中断”
    pub interrupted: bool,
    /// 最后一条记录是请求出错（多为达到用量上限）。出错后随即重试成功的，会有后续记录
    pub failed: bool,
    /// 末行标明的时刻
    pub last: Option<Millis>,
}

#[derive(Default)]
pub struct Transcript {
    follower: Follower,
    tail: Tail,
    /// 读到过写明 effort 的请求
    found: bool,
}

impl Transcript {
    pub fn update(&mut self, path: &Path, stamp: &Stamp) -> &Tail {
        let mut follower = std::mem::take(&mut self.follower);
        if follower.replaced(stamp) {
            self.tail = Tail::default();
        }
        follower.tail(path, stamp, self);
        self.follower = follower;
        &self.tail
    }
}

impl Record for Transcript {
    fn restart(&mut self) {
        self.found = false;
    }

    fn satisfied(&self) -> bool {
        self.found
    }

    fn take(&mut self, line: &str) {
        let tail = &mut self.tail;
        tail.last = stated(line).or(tail.last);
        if let Some(found) = request(line) {
            self.found |= found.effort.is_some();
            // 换用不记录 effort 的模型后，不沿用上一个模型的 effort
            if found.effort.is_some() || tail.model.as_ref() != Some(&found.model) {
                tail.effort = found.effort;
            }
            tail.model = Some(found.model);
            (tail.ended, tail.interrupted, tail.failed) = (found.finished, false, false);
        } else if line.contains("\"isApiErrorMessage\":true") && line.contains("\"type\":\"assistant\"") && json(line).is_some_and(|row| is_true(&row, "isApiErrorMessage")) {
            tail.failed = true;
        } else if line.contains("\"type\":\"user\"") {
            // 工具结果或新的提问表明对话仍在继续；中断的记录同样以用户的名义写入
            if line.contains(INTERRUPTED) {
                tail.interrupted = is_interruption(line);
            } else {
                (tail.ended, tail.interrupted) = (false, false);
            }
            tail.failed = false;
        }
    }
}

const INTERRUPTED: &str = "[Request interrupted by user";

struct Request {
    model: String,
    effort: Option<String>,
    finished: bool,
}

/// 从回复或请求的记录中取模型与 effort；其他记录为 `None`
fn request(line: &str) -> Option<Request> {
    let is = |row: &Object, kind: &str| row.get("type").and_then(Value::as_str) == Some(kind);
    if line.contains("\"type\":\"assistant\"") {
        if let Some(row) = json(line).filter(|row| is(row, "assistant")) {
            let message = row.get("message")?.as_object()?;
            let model = text(message, "model").filter(|model| *model != "<synthetic>")?;
            return Some(Request { model: model.into(), effort: text(&row, "effort").map(str::to_string), finished: text(message, "stop_reason") == Some("end_turn") });
        }
    }
    if line.contains("\"type\":\"api-request\"") {
        if let Some(row) = json(line).filter(|row| is(row, "api-request")) {
            let params = row.get("params")?.as_object()?;
            let effort = params.get("output_config").and_then(Value::as_object).and_then(|config| text(config, "effort"));
            return Some(Request { model: text(params, "model")?.into(), effort: effort.map(str::to_string), finished: false });
        }
    }
    None
}

/// 正文中引用了这句话的不算
fn is_interruption(line: &str) -> bool {
    let Some(row) = json(line).filter(|row| text(row, "type") == Some("user")) else { return false };
    let content = row.get("message").and_then(|message| message.get("content"));
    let first = match content {
        Some(Value::String(text)) => Some(text.as_str()),
        Some(Value::Array(parts)) => parts.iter().find_map(|part| part.get("text")?.as_str()),
        _ => None,
    };
    first.is_some_and(|text| text.starts_with(INTERRUPTED))
}

#[derive(Clone, Debug)]
pub struct Start {
    pub agent: String,
    pub key: String,
    /// 可能为空文字；`None` 为没有写明
    pub label: Option<String>,
    pub phase: Option<String>,
}

/// 一次 workflow 运行的 journal.jsonl
#[derive(Default)]
pub struct Journal {
    follower: Follower,
    pub starts: Vec<Start>,
    pub finished: HashSet<String>,
    pub failed: HashSet<String>,
    /// 已结束的代理。其记录不再改变，不必再读
    pub settled: HashMap<String, Agent>,
}

impl Journal {
    pub fn update(&mut self, path: &Path, stamp: &Stamp) {
        let mut follower = std::mem::take(&mut self.follower);
        if follower.replaced(stamp) {
            *self = Journal::default();
        }
        follower.forward(path, stamp, self);
        self.follower = follower;
    }
}

impl Record for Journal {
    fn take(&mut self, line: &str) {
        let Some(row) = json(line) else { return };
        let Some(agent) = text(&row, "agentId").map(str::to_string) else { return };
        let field = |key: &str| text(&row, key).map(str::to_string);
        match text(&row, "type") {
            Some("started") => self.starts.push(Start { key: field("key").unwrap_or_else(|| agent.clone()), label: row.get("label").and_then(Value::as_str).map(str::to_string), phase: field("phase"), agent }),
            Some("result") => drop(self.finished.insert(agent)),
            Some("failed") => drop(self.failed.insert(agent)),
            _ => (),
        }
    }
}
