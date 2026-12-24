//! 各工具的测试共用的部分：虚构的会话与执行它们的进程。

use super::super::testing::{Machine, Place};
use super::super::{Millis, Session, State, Waiting};
use super::{Dialect, DshLike, LOCK};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;

pub struct Bench<D> {
    pub place: Place,
    pub machine: Machine,
    pub reader: DshLike<D>,
    pub now: Millis,
    /// 数据文件夹在家目录中的位置
    home: &'static str,
}

/// 与实际写入的一致：带校验和的一帧
pub fn frame(text: &str) -> Vec<u8> {
    let mut encoder = zstd::stream::Encoder::new(vec![], 3).unwrap();
    encoder.include_checksum(true).unwrap();
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

impl<D: Dialect> Bench<D> {
    pub fn new(home: &'static str) -> Self {
        Bench { place: Place::new(), machine: Machine::default(), reader: DshLike::default(), now: chrono::Utc::now().timestamp_millis(), home }
    }

    pub fn at(&self, ago: i64) -> Millis {
        self.now - ago * 1000
    }

    pub fn folder(&self, id: &str) -> PathBuf {
        self.place.join(self.home).join("sessions/--work--").join(id)
    }

    pub fn log(&self, id: &str) -> PathBuf {
        self.folder(id).join("session.v4.jsonl.zstd")
    }

    /// 建立会话；more 为开头另有的项。类型写在最前，与实际一致
    pub fn create(&self, id: &str, more: &str) {
        std::fs::create_dir_all(self.folder(id)).unwrap();
        std::fs::write(self.folder(id).join(LOCK), "").unwrap();
        let header = format!("{{\"type\":\"session\",\"version\":4,\"id\":\"{id}\",\"createdAt\":{},\"cwd\":\"/work\",\"isSeeded\":false,\"delegationDepth\":0{more}}}\n", self.at(300));
        std::fs::write(self.log(id), frame(&header)).unwrap();
    }

    /// 派出的子代理。开头重复的项以后写的为准
    pub fn child(&self, id: &str, parent: &str, preset: &str, label: &str, created: i64) {
        let created_at = self.at(created);
        self.create(id, &format!(",\"parentSession\":\"{parent}\",\"origin\":\"subagent\",\"delegationDepth\":1,\"agentPreset\":\"{preset}\",\"createdAt\":{created_at}"));
        self.append(id, &[("subagent/descriptor", created, json!({ "version": 3, "mode": "continuable", "label": label })), ("turn/start", created, json!({ "turn": 1 }))]);
    }

    pub fn lines(&self, events: &[(&str, i64, Value)]) -> String {
        events.iter().map(|(kind, ago, data)| format!("{{\"type\":\"{kind}\",\"seq\":1,\"time\":{},\"data\":{data}}}\n", self.at(*ago))).collect()
    }

    /// 写入一批记录；各项为类型、多少秒之前与内容
    pub fn append(&self, id: &str, events: &[(&str, i64, Value)]) -> u64 {
        let bytes = frame(&self.lines(events));
        std::fs::OpenOptions::new().append(true).open(self.log(id)).unwrap().write_all(&bytes).unwrap();
        bytes.len() as u64
    }

    /// 提问后的一轮
    pub fn turn(&self, id: &str, text: &str, ago: i64) {
        self.append(id, &[
            ("turn/start", ago, json!({ "turn": 1 })),
            ("user/message", ago, json!({ "content": [{ "type": "text", "text": "<system-reminder>" }], "source": { "kind": "runtime-context" } })),
            ("user/message", ago, json!({ "content": [{ "type": "text", "text": text }], "source": { "kind": "user" } })),
            ("request/header", ago, json!({ "header": { "config": { "provider": "x", "model": "m1", "reasoningEffort": "high" }, "tools": [{ "name": "ask_user_question" }] } })),
        ]);
    }

    pub fn end(&self, id: &str, ago: i64) {
        self.append(id, &[("turn/end", ago, json!({ "turn": 1, "reason": { "kind": "completed" } }))]);
    }

    /// ago 为多少秒之前启动；holds 为它执行的会话
    pub fn process(&mut self, pid: u32, arguments: &[&str], folder: &str, ago: i64, holds: &[&str]) {
        let files = holds.iter().map(|id| self.folder(id).join(LOCK)).collect();
        self.machine.add(pid, arguments, folder, self.at(ago), files);
    }

    pub fn scan(&mut self) -> Vec<Session> {
        let mut found = self.machine.scan(&mut self.reader, &self.place, self.now);
        found.sort_by(|a, b| a.id.cmp(&b.id));
        found
    }

    pub fn ids(&mut self) -> Vec<String> {
        self.scan().into_iter().map(|session| session.id).collect()
    }

    pub fn state(&mut self) -> (State, Option<Waiting>, Option<Millis>) {
        let found = self.scan();
        assert_eq!(found.len(), 1);
        (found[0].state, found[0].waiting, found[0].since)
    }
}
