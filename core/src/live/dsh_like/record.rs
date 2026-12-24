//! 一份记录：怎样读出各行，以及各行的变化怎样汇总为状态。某一种记录引起哪种变化，由各工具决定，见 [`super::Dialect::take`]。

use super::super::transcript::{field, json, lines, read, text, Object, Stamp};
use super::super::{Millis, Process, Waiting, SETTLED};
use crate::dsh_like_file::{scan_zstd_frames, ZSTD_MAGIC};
use serde_json::Value;
use std::path::Path;

/// 每次读取的长度。记录可能有数百 MB，不能整体载入
pub(in crate::live) const WINDOW: u64 = 4 << 20;

// ───────────── 读取 ─────────────

/// 一行记录。类型与时刻在一行的开头；工具的参数与结果可能很长，用不到的不解析
pub(in crate::live) struct Event<'a> {
    pub kind: &'a str,
    pub time: Millis,
    line: &'a str,
}

impl<'a> Event<'a> {
    pub fn data(&self) -> Option<Object> {
        match json(self.line)?.remove("data")? {
            Value::Object(data) => Some(data),
            _ => None,
        }
    }

    pub fn text(&self, key: &str) -> Option<String> {
        self.data().and_then(|data| text(&data, key).map(str::to_string))
    }

    /// 第一个 `name`，即所调用工具的名称；不解析整行
    pub fn name(&self) -> Option<&'a str> {
        field(self.line, r#""name":""#)
    }
}

/// 一份记录读到何处
#[derive(Default)]
pub(in crate::live) struct Log {
    stamp: Option<Stamp>,
    /// 最后一个完整的帧或行之后
    pub(in crate::live) offset: u64,
    pub record: Record,
}

type Take = fn(&mut Record, &Event);

impl Log {
    /// 只读新增的部分；末尾写到一半的留待下次。读不到时沿用上次的结果
    pub fn update(&mut self, path: &Path, stamp: &Stamp, take: Take) {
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
            let used = if compressed { self.record.frames(&bytes, take) } else { self.record.lines(&bytes, take) };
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

// ───────────── 状态 ─────────────

#[derive(Default)]
pub(in crate::live) struct Record {
    /// 开头写明的编号，下级以此指明上级
    pub id: String,
    pub parent: Option<String>,
    /// 子代理，或附带的对话；都归于上级，不单独列出
    pub nested: bool,
    pub preset: Option<String>,
    pub created: Millis,
    pub folder: Option<String>,
    title: Option<String>,
    /// 首条消息，用于没有标题时
    message: Option<String>,
    /// 派出子代理时的说明
    pub label: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// 本轮与压缩开始的时刻，结束后没有
    turn: Option<Millis>,
    compacting: Option<Millis>,
    /// 最近一次结束的时刻
    pub ended: Option<Millis>,
    /// 是否有过任何一轮
    pub begun: bool,
    /// 尚未答复的授权请求与提问，尚未结束的任务，以及各自开始的时刻
    requests: Vec<(String, Waiting, Millis)>,
    jobs: Vec<(String, Millis)>,
    /// 最近一条记录的时刻
    pub active: Millis,
}

/// 各工具由记录得出的变化。编号或内容缺失的，视同没有这一条
impl Record {
    pub fn turn_started(&mut self, time: Millis) {
        (self.turn, self.begun) = (Some(time), true);
        self.requests.clear();
    }

    /// 中止一轮时，其中的请求可能没有答复
    pub fn turn_ended(&mut self, time: Millis) {
        (self.turn, self.ended, self.begun) = (None, Some(time), true);
        self.requests.clear();
    }

    pub fn compaction_started(&mut self, time: Millis) {
        self.compacting = Some(time);
    }

    pub fn compaction_ended(&mut self, time: Millis) {
        (self.compacting, self.ended) = (None, Some(time));
    }

    /// 请求授权或提问，等待用户答复
    pub fn asked(&mut self, id: Option<String>, reason: Waiting, time: Millis) {
        self.requests.extend(id.map(|id| (id, reason, time)));
    }

    pub fn answered(&mut self, id: Option<String>) {
        self.requests.retain(|(known, ..)| Some(known) != id.as_ref());
    }

    /// 有尚未答复的请求。没有时，不必解析可能很长的结果
    pub fn is_asking(&self) -> bool {
        !self.requests.is_empty()
    }

    pub fn job_started(&mut self, id: Option<String>, time: Millis) {
        self.jobs.extend(id.map(|id| (id, time)));
    }

    pub fn job_ended(&mut self, id: Option<String>) {
        self.jobs.retain(|(known, _)| Some(known) != id.as_ref());
    }

    /// 其中的 `model` 与 `reasoningEffort`
    pub fn chose(&mut self, config: &Object) {
        if let Some(model) = text(config, "model") {
            (self.model, self.effort) = (Some(model.into()), text(config, "reasoningEffort").map(str::to_string));
        }
    }

    pub fn titled(&mut self, title: Option<String>) {
        self.title = title.or(self.title.take());
    }

    pub fn labelled(&mut self, label: Option<String>) {
        self.label = label.or(self.label.take());
    }

    pub fn moved(&mut self, folder: Option<String>) {
        self.folder = folder.or(self.folder.take());
    }

    /// 用户发出的文字。只取第一条，message 只在需要时执行
    pub fn heard(&mut self, message: impl FnOnce() -> Option<String>) {
        if self.message.is_none() {
            self.message = message();
        }
    }
}

impl Record {
    /// 完整的各帧占用的字节数。内容损坏的帧略去
    fn frames(&mut self, bytes: &[u8], take: Take) -> u64 {
        let (frames, _) = scan_zstd_frames(bytes);
        for (start, end) in &frames {
            if let Ok(text) = zstd::stream::decode_all(&bytes[*start..*end]) {
                self.lines(&text, take);
            }
        }
        frames.last().map_or(0, |(_, end)| *end as u64)
    }

    fn lines(&mut self, bytes: &[u8], take: Take) -> u64 {
        let (lines, used) = lines(bytes, false);
        lines.into_iter().for_each(|line| self.line(line, take));
        used
    }

    fn line(&mut self, line: &str, take: Take) {
        let Some(kind) = line.strip_prefix(r#"{"type":""#).and_then(|rest| rest.split('"').next()) else { return };
        if kind == "session" {
            return json(line).iter().for_each(|header| self.head(header));
        }
        let Some(time) = field(line, r#""time":"#).and_then(|time| time.parse::<Millis>().ok()) else { return };
        self.active = time;
        take(self, &Event { kind, time, line });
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

    /// 正在执行时，开始的时刻。进程意外退出后，记录停在一轮之中，因此进程启动之前开始的不算在内
    pub fn running(&self, process: &Process) -> Option<Millis> {
        self.turn.or(self.compacting).filter(|since| *since >= process.started - SETTLED)
    }

    /// 授权先于提问
    pub fn waiting(&self) -> Option<(Waiting, Millis)> {
        let first = |wanted: Waiting| self.requests.iter().find(|(_, reason, _)| *reason == wanted).map(|(_, reason, since)| (*reason, *since));
        first(Waiting::Permission).or_else(|| first(Waiting::Question))
    }

    /// 此时以后开始、尚未结束的任务数
    pub fn jobs_since(&self, time: Millis) -> u32 {
        self.jobs.iter().filter(|(_, since)| *since >= time).count() as u32
    }

    pub fn title(&self) -> Option<String> {
        self.title.clone().or_else(|| self.message.clone())
    }
}

/// 一条消息中第一段文字的开头
pub(in crate::live) fn said(message: &Object) -> Option<String> {
    let text = message.get("content")?.as_array()?.iter().find_map(|part| part["text"].as_str().map(str::trim).filter(|text| !text.is_empty()))?;
    Some(text.chars().take(200).collect())
}
