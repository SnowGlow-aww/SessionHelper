//! 一段对话的数据库。只在文件变化时重新读取，并保留读到的事实；忙闲状态另需结合进程启动时间判断。
//! 字段编号与状态码取自程序内嵌的 protobuf 定义，部分参照 cc-switch（MIT）的 session_usage_agy。

use super::Summary;
use crate::contract::{Activity, Millis};
use crate::sources::protobuf::{varint, Message};
use crate::sources::sqlite::{Reader, Stamps};
use crate::sources::{last_component, DRIFT};
use rusqlite::types::Value;
use std::path::PathBuf;

/// 模型的编号与名称
pub type Model = (i64, String);

#[derive(Default)]
pub struct Conversation {
    pub path: PathBuf,
    pub model: Option<i64>,
    pub named: Option<Model>,
    pub created: Option<Millis>,
    pub parent: Option<String>,
    pub agent_type: Option<String>,
    pub agent_role: Option<String>,
    pub folder: Option<String>,
    /// 在旁边另开的提问一类，不算独立的对话
    pub hidden: bool,
    pub modified: Option<Millis>,

    stamps: Option<Stamps>,
    described: bool,
    /// 最近一轮执行所涵盖的最后一步；从未完成过一轮时为 -1
    covered: i64,
    last: Option<Step>,
    /// 最近一轮执行记录之后的第一步，即当前这一轮的开头
    first_uncovered: Option<Step>,
    last_request: Option<Step>,
    unfinished: Vec<Step>,
}

#[derive(Clone, Copy)]
struct Step {
    index: i64,
    kind: i64,
    status: i64,
    created: Option<Millis>,
    ended: Option<Millis>,
    task_moved: bool,
}

// CortexStepType 与 CortexStepStatus 中用到的值
const USER_INPUT: i64 = 14;
const PLANNER_RESPONSE: i64 = 15;
const ERROR_MESSAGE: i64 = 17;
const QUESTION: i64 = 138;
const WAITING: i64 = 9;
/// 未完成的各种状态：待执行、执行中、生成中、等待用户、排队
const UNFINISHED: &str = "1, 2, 8, 9, 11";
/// CortexTrajectoryType：在旁边另开的提问
const SIDE_QUESTION: i64 = 22;

pub struct Condition {
    pub state: Activity,
    pub since: Option<Millis>,
    pub commands: u32,
    pub waiting_for: Option<&'static str>,
}

impl Conversation {
    pub fn new(path: PathBuf) -> Self {
        Conversation { path, covered: -1, ..Self::default() }
    }

    /// 数据库已删除时为假；暂时无法读取时保留上次结果
    pub fn update(&mut self) -> bool {
        let Some(stamps) = Stamps::of(&self.path) else { return false };
        if self.stamps == Some(stamps) {
            return true;
        }
        self.modified = Some(stamps.modified());
        if let Some(reader) = Reader::open(&self.path) {
            if reader.snapshot(|| self.read(&reader)).is_some() {
                self.stamps = Some(stamps);
            }
        }
        true
    }

    fn read(&mut self, reader: &Reader) -> Option<()> {
        if !self.described {
            self.describe(reader);
        }
        self.last = steps(reader, "ORDER BY idx DESC LIMIT 1")?.pop();
        self.unfinished = steps(reader, &format!("WHERE status IN ({UNFINISHED}) ORDER BY idx DESC LIMIT 64")).unwrap_or_default();

        let rows = reader.rows(EXECUTION, &[]).unwrap_or_default();
        let execution = rows.first().and_then(|row| row.bytes(0)).map(Message);
        // 编号为 0 时 protobuf 省略该字段
        self.covered = execution.map_or(-1, |record| record.integer(&[3]).unwrap_or(0));
        self.named = execution.and_then(planned).or(self.named.take());
        self.first_uncovered = steps(reader, &format!("WHERE idx > {} ORDER BY idx LIMIT 1", self.covered)).and_then(|mut steps| steps.pop());
        self.read_model(reader);
        Some(())
    }

    /// 对话创建后不再变化的内容
    fn describe(&mut self, reader: &Reader) {
        let rows = reader.rows("SELECT data FROM trajectory_metadata_blob LIMIT 1", &[]).unwrap_or_default();
        let Some(record) = rows.first().and_then(|row| row.bytes(0)).map(Message) else { return };
        let own = |path: &[u64]| record.string(path).map(str::to_string);
        self.created = record.time(&[2]);
        self.parent = own(&[5]);
        self.agent_type = own(&[8, 1]);
        self.agent_role = own(&[8, 2]);
        self.folder = record.string(&[7]).or_else(|| record.string(&[1, 1])).and_then(folder_name);
        let kind = reader.rows("SELECT trajectory_type FROM trajectory_meta LIMIT 1", &[]).and_then(|rows| rows.first()?.integer(0));
        self.hidden = kind == Some(SIDE_QUESTION) || record.integer(&[12, 3]) == Some(1);
        self.model = record.integer(&[8, 7]).or_else(|| record.integer(&[10, 11, 1, 1]));
        self.described = true;
    }

    /// 以最近一次生成使用的模型为准；用户其后又发出新的请求时，改用该请求指定的模型。
    fn read_model(&mut self, reader: &Reader) {
        let answers = reader.rows(&format!("SELECT idx, metadata FROM steps WHERE step_type = {PLANNER_RESPONSE} ORDER BY idx DESC LIMIT 1"), &[]).unwrap_or_default();
        let answer = answers.first();
        self.last_request = steps(reader, &format!("WHERE step_type = {USER_INPUT} ORDER BY idx DESC LIMIT 1")).and_then(|mut steps| steps.pop());
        let requested = self.last_request.map(|step| step.index).filter(|index| *index > answer.and_then(|row| row.integer(0)).unwrap_or(-1)).and_then(|index| {
            let rows = reader.rows("SELECT step_payload FROM steps WHERE idx = ?", &[Value::Integer(index)])?;
            Message(rows.first()?.bytes(0)?).integer(&[19, 12, 1, 1])
        });
        let answered = || Message(answer?.bytes(1)?).integer(&[11]);
        self.model = requested.or_else(answered).or(self.model);
        if self.named.as_ref().is_some_and(|(number, _)| self.model.is_none_or(|model| model == *number)) {
            return;
        }
        self.named = generated_model(reader).or(self.named.take());
    }

    /// 步骤记录即时写入，但进程异常退出后会停留在当时的状态，因此只采信本进程启动之后的步骤。
    pub fn condition(&self, summary: Option<&Summary>, process_start: Millis) -> Condition {
        let start = process_start - 1000 - DRIFT;
        let is_current = |step: &Step| step.created.is_some_and(|at| at >= start);
        // 摘要已写到最后一步，且显示本轮已结束
        let settled = summary.is_some_and(|summary| !summary.running && summary.steps == self.last.map_or(0, |last| last.index + 1));
        let live: Vec<&Step> = self.unfinished.iter().filter(|step| is_current(step)).collect();
        let idle_since = self.last.and_then(|last| last.ended).or(self.created).or(self.modified);

        // 按编号倒序列出，取最早的一项
        if let Some(step) = live.iter().rev().find(|step| step.status == WAITING) {
            return Condition { state: Activity::Waiting, since: step.created, commands: 0, waiting_for: Some(if step.kind == QUESTION { "question" } else { "permission" }) };
        }
        if let Some(last) = self.last.filter(|last| last.index > self.covered && is_current(last)) {
            // 以错误结束的一轮，执行记录不含最后的错误步骤
            if !settled && (last.kind != ERROR_MESSAGE || last.index != self.covered + 1) {
                let since = [self.first_uncovered, self.last_request, Some(last)].into_iter().flatten().find(is_current).and_then(|step| step.created);
                return Condition { state: Activity::Busy, since, commands: 0, waiting_for: None };
            }
        }
        // 后台任务的种类很多，步骤中未必都有记录，因此同时参照摘要
        let unsettled = summary.filter(|summary| settled && summary.unsettled && summary.modified.is_some_and(|at| at >= start));
        let moved = live.iter().filter(|step| step.index <= self.covered || step.task_moved).count() as u32;
        let commands = moved.max(unsettled.map_or(0, |summary| summary.background_tasks));
        Condition { state: if commands > 0 || unsettled.is_some() { Activity::Background } else { Activity::Idle }, since: idle_since, commands, waiting_for: None }
    }
}

const EXECUTION: &str = "SELECT data FROM executor_metadata ORDER BY idx DESC LIMIT 1";

fn steps(reader: &Reader, rest: &str) -> Option<Vec<Step>> {
    let rows = reader.rows(&format!("SELECT idx, step_type, status, metadata, task_details FROM steps {rest}"), &[])?;
    let step = |row: &crate::sources::sqlite::Row| {
        let metadata = row.bytes(3).map(Message);
        let created = metadata.and_then(|metadata| metadata.time(&[1]));
        Step {
            index: row.integer(0).unwrap_or_default(),
            kind: row.integer(1).unwrap_or_default(),
            status: row.integer(2).unwrap_or_default(),
            created,
            ended: metadata.and_then(|metadata| metadata.time(&[8])).or(created),
            task_moved: row.bytes(4).is_some_and(|task| Message(task).message(&[8]).is_some()),
        }
    };
    Some(rows.iter().map(step).collect())
}

fn model(planner: Message) -> Option<Model> {
    let name = planner.string(&[28])?;
    Some((planner.integer(&[1]).or_else(|| planner.integer(&[15, 1]))?, name.into()))
}

/// 执行记录中写明的模型
fn planned(execution: Message) -> Option<Model> {
    model(execution.message(&[10, 1])?)
}

/// 最近一轮执行所用的模型
pub fn executed_model(reader: &Reader) -> Option<Model> {
    planned(Message(reader.rows(EXECUTION, &[])?.first()?.bytes(0)?))
}

/// 生成记录含有全部上下文，可达上百 MB，因此逐个字段跳读，只载入其中的配置。
fn generated_model(reader: &Reader) -> Option<Model> {
    let row = reader.rows("SELECT max(idx) FROM gen_metadata", &[])?.first()?.integer(0)?;
    reader.blob("gen_metadata", "data", row, |size, read| {
        let mut at = 0;
        for _ in 0..64 {
            if at >= size {
                break;
            }
            let head = read(at..size.min(at + 20))?;
            let mut rest = head.as_slice();
            let (key, value) = (varint(&mut rest)?, varint(&mut rest)?);
            at += head.len() - rest.len();
            match key & 7 {
                0 => continue,
                2 => (),
                _ => return None,
            }
            let length = usize::try_from(value).ok().filter(|length| *length <= size - at)?;
            if key >> 3 == 3 {
                return model(Message(&read(at..at + length)?));
            }
            at += length;
        }
        None
    })
}

/// 地址或路径的末段；根目录没有名称
pub fn folder_name(uri: &str) -> Option<String> {
    let Some(path) = uri.strip_prefix("file:") else { return last_component(uri) };
    let mut bytes = vec![];
    let mut rest = path.as_bytes();
    while let Some((byte, left)) = rest.split_first() {
        let code = (*byte == b'%').then(|| left.get(..2).and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok())).flatten();
        bytes.push(code.unwrap_or(*byte));
        rest = if code.is_some() { &left[2..] } else { left };
    }
    last_component(&String::from_utf8_lossy(&bytes))
}
