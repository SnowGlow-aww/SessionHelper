//! 由本应用暂停的进程。暂停后若无人处理，进程会一直停住，因此单独记录并存于 `paused.json`：
//! 与会话是否仍然打开无关，应用意外退出后再次启动时也能接着处理。移植自原版 `Live/PauseList.swift`。
//!
//! 文件为数组，每项有 `keys`（进程）与 `holders`（`[进程, [为它停下的 shell…]]` 的数组）。Linux 的守护只看这两项，因此不可改名；
//! 没有暂停的进程时不留文件。

use super::watchdog::{Cause, Condition};
use crate::contract::{Millis, ProcessKey};
use crate::files;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub at: Millis,
    pub keys: Vec<ProcessKey>,
    /// 为各进程一并停下的上级 shell，在该进程之后恢复
    pub holders: Vec<(ProcessKey, Vec<ProcessKey>)>,
    /// 所属的会话进程，以及据以处理的设置
    pub root: Option<ProcessKey>,
    pub cause: Option<Cause>,
    /// 会话名称与原因均为中文原文
    pub session: String,
    pub process: String,
    pub memory: u64,
    pub reason: String,
    pub automatic: bool,
    /// 预定结束的时间，以开机后的运行时间计，休眠期间不计入；`None` 为不结束
    pub deadline: Option<Duration>,
    pub condition: Condition,
    /// 期满时正在监听端口的不结束
    pub spares_listeners: bool,
    /// 内存恢复正常后自动继续运行
    pub resumes_when_calm: bool,
    /// 列入之前就已由本应用暂停，因此不自动继续运行
    pub was_paused: bool,
    pub reminded_at: Millis,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Terminate(Item),
    /// 等待期满而不应结束，保持暂停
    Keep(Item),
    Resume(Item),
    Remind(Item),
    /// 进程已退出或已在别处恢复，不再列出；须恢复一并停下的 shell
    Release(Vec<ProcessKey>),
    /// 刚暂停就又运行起来，暂停对它无效
    Slipped(Item),
}

/// 一次采样得出的内存状况，见 [`super::watchdog::Outcome`]
#[derive(Clone, Copy, Debug, Default)]
pub struct Situation {
    pub tight: bool,
    pub critical: bool,
    pub calm: bool,
}

const REMINDER_INTERVAL: Millis = 3_600_000;

pub struct PauseList {
    items: Vec<Item>,
    path: Option<PathBuf>,
}

impl PauseList {
    /// path 为 `None` 时只存于内存
    pub fn open(path: Option<PathBuf>) -> Self {
        let items = path.as_ref().and_then(|path| std::fs::read(path).ok()).map(|data| parse(&data)).unwrap_or_default();
        PauseList { items, path }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// 用户手动暂停的进程，不再由看护逻辑处理
    pub fn held(&self) -> HashSet<ProcessKey> {
        self.items.iter().filter(|item| !item.automatic).flat_map(|item| item.keys.iter().copied()).collect()
    }

    /// 暂停之前先写入，使应用恰在此时意外退出时，已停住的也能恢复。随后须以 [`PauseList::add`] 或 [`PauseList::save`] 改为实际的结果。
    /// 写不进去的，不得暂停。
    pub fn announce(&self, item: &Item) -> std::io::Result<()> {
        let mut items = self.items.clone();
        items.push(item.clone());
        self.write(&items)
    }

    pub fn add(&mut self, mut item: Item) {
        for old in &mut self.items {
            if !old.keys.iter().any(|key| item.keys.contains(key)) {
                continue;
            }
            // 暂停时另有打算、并非临时停住的
            item.was_paused = item.was_paused || old.was_paused || (old.deadline.is_none() && !old.resumes_when_calm);
            // 此时上级 shell 已经停住，新的记录中仍须保留；留在原处会被当作仍然需要
            let (moved, kept) = std::mem::take(&mut old.holders).into_iter().partition(|(key, _)| item.keys.contains(key));
            old.holders = kept;
            for (key, shells) in Vec::<(ProcessKey, Vec<ProcessKey>)>::from_iter(moved) {
                match item.holders.iter_mut().find(|(known, _)| *known == key) {
                    Some((_, known)) => known.extend(shells.into_iter().filter(|shell| !known.contains(shell)).collect::<Vec<_>>()),
                    None => item.holders.push((key, shells)),
                }
            }
            old.keys.retain(|key| !item.keys.contains(key));
        }
        self.items.retain(|item| !item.keys.is_empty());
        self.items.push(item);
        self.save();
    }

    /// 已恢复、已结束或另行处理的进程不再列出。返回因此应当恢复的 shell
    pub fn remove(&mut self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        self.drop(|key| keys.contains(&key))
    }

    /// 上次运行时留下的：正在等待结束的恢复运行，因为等待已经中断；其余保持暂停，重新提醒
    pub fn recover(&mut self, now: Millis, is_paused: impl Fn(ProcessKey) -> bool) -> Vec<Decision> {
        let released = self.drop(|key| !is_paused(key));
        let mut decisions = if released.is_empty() { vec![] } else { vec![Decision::Release(released)] };
        decisions.extend(self.items.iter().cloned().map(|item| if item.deadline.is_none() { Decision::Remind(item) } else { Decision::Resume(item) }));
        self.items.iter_mut().for_each(|item| item.reminded_at = now);
        self.save();
        decisions
    }

    /// 每次采样后调用，uptime 为开机后的运行时间；may_terminate 核对期满的进程此刻是否仍应结束
    pub fn step(&mut self, uptime: Duration, situation: Situation, now: Millis, is_paused: impl Fn(ProcessKey) -> bool, exists: impl Fn(ProcessKey) -> bool, may_terminate: impl Fn(&Item) -> bool) -> Vec<Decision> {
        if self.items.is_empty() {
            return vec![];
        }
        let before = self.items.clone();
        let (mut decisions, mut gone) = (vec![], HashSet::new());
        for saved in &mut self.items {
            gone.extend(saved.keys.iter().copied().filter(|key| !exists(*key)));
            let mut item = saved.clone();
            item.keys.retain(|key| !gone.contains(key));
            if item.keys.is_empty() {
                continue;
            }
            if let Some(deadline) = item.deadline {
                // 等待期间即使已不再停住，期满仍须有结论
                if uptime < deadline {
                    continue;
                }
                saved.deadline = None;
                let holds = match item.condition {
                    Condition::Always => true,
                    Condition::Tight => situation.tight || situation.critical,
                    Condition::Critical => situation.critical,
                };
                if holds && may_terminate(&item) {
                    decisions.push(Decision::Terminate(item));
                    continue;
                }
                (saved.resumes_when_calm, saved.reminded_at) = (!item.was_paused, now);
                (item.resumes_when_calm, item.reminded_at) = (saved.resumes_when_calm, now);
                decisions.push(Decision::Keep(item));
            } else if !item.keys.iter().any(|key| is_paused(*key)) {
                gone.extend(&item.keys);
                if item.automatic && now - item.at < 60_000 {
                    decisions.push(Decision::Slipped(item));
                }
            } else if item.resumes_when_calm && situation.calm {
                decisions.push(Decision::Resume(item));
            } else if item.automatic && now - item.reminded_at >= REMINDER_INTERVAL {
                saved.reminded_at = now;
                decisions.push(Decision::Remind(item));
            }
        }
        if !gone.is_empty() {
            let released = self.drop(|key| gone.contains(&key));
            if !released.is_empty() {
                decisions.push(Decision::Release(released));
            }
        } else if self.items != before {
            self.save();
        }
        decisions
    }

    /// 到最近一次预定结束还有多久
    pub fn remaining(&self, uptime: Duration) -> Option<Duration> {
        self.items.iter().filter_map(|item| item.deadline).min().map(|deadline| deadline.saturating_sub(uptime))
    }

    /// 移除符合条件的进程，返回因此应当恢复的 shell。仍有其他暂停的进程需要它停着，或它自身也在列表中的除外
    fn drop(&mut self, condition: impl Fn(ProcessKey) -> bool) -> Vec<ProcessKey> {
        let (mut released, mut changed) = (vec![], false);
        for item in &mut self.items {
            let leaving: Vec<ProcessKey> = item.keys.iter().copied().filter(|key| condition(*key)).collect();
            if leaving.is_empty() {
                continue;
            }
            changed = true;
            item.keys.retain(|key| !leaving.contains(key));
            item.holders.retain(|(key, shells)| {
                let stays = !leaving.contains(key);
                if !stays {
                    released.extend(shells);
                }
                stays
            });
        }
        if !changed {
            return vec![];
        }
        self.items.retain(|item| !item.keys.is_empty());
        self.save();
        let needed: HashSet<ProcessKey> = self.items.iter().flat_map(|item| item.keys.iter().chain(item.holders.iter().flat_map(|(_, shells)| shells))).copied().collect();
        let mut seen = HashSet::new();
        released.retain(|key| !needed.contains(key) && seen.insert(*key));
        released
    }

    /// 写入失败时仍照常处理，只是应用意外退出后无从得知
    pub fn save(&self) {
        if let Err(error) = self.write(&self.items) {
            log::warn!("paused.json: {error}");
        }
    }

    fn write(&self, items: &[Item]) -> std::io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        if items.is_empty() {
            return match std::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        files::replace(path, Value::from_iter(items.iter().map(encode)).to_string().as_bytes())
    }
}

/// 清单中的进程与为其停下的 shell，即守护所见
#[cfg(test)]
pub fn saved(data: &[u8]) -> (Vec<ProcessKey>, Vec<ProcessKey>) {
    let items = parse(data);
    let keys: Vec<ProcessKey> = items.iter().flat_map(|item| item.keys.iter().copied()).collect();
    let mut shells: Vec<ProcessKey> = vec![];
    for shell in items.iter().flat_map(|item| item.holders.iter().flat_map(|(_, shells)| shells)) {
        if !keys.contains(shell) && !shells.contains(shell) {
            shells.push(*shell);
        }
    }
    (keys, shells)
}

fn encode(item: &Item) -> Value {
    json!({
        "id": item.id, "at": item.at, "keys": item.keys, "holders": item.holders, "root": item.root, "cause": item.cause, "session": item.session, "process": item.process, "memory": item.memory,
        "reason": item.reason, "automatic": item.automatic, "deadline": item.deadline.map(|deadline| deadline.as_millis() as u64), "condition": item.condition, "sparesListeners": item.spares_listeners,
        "resumesWhenCalm": item.resumes_when_calm, "wasPaused": item.was_paused, "remindedAt": item.reminded_at,
    })
}

/// 逐项读取：一项无法识别时，其余的仍须处理，否则那些进程会一直停住
fn parse(data: &[u8]) -> Vec<Item> {
    serde_json::from_slice::<Vec<Value>>(data).unwrap_or_default().iter().filter_map(decode).collect()
}

/// 只要求处理时必需的几项，其余缺少时取默认值，因此也能读取其他版本保存的内容
fn decode(value: &Value) -> Option<Item> {
    fn read<T: DeserializeOwned>(value: &Value, name: &str) -> Option<T> {
        T::deserialize(value.get(name)?).ok()
    }
    let keys: Vec<ProcessKey> = value.get("keys")?.as_array()?.iter().filter_map(key).collect();
    if keys.is_empty() {
        return None;
    }
    let list = value.get("holders").and_then(Value::as_array).cloned().unwrap_or_default();
    // 也可能只有一份名单，视为各进程共用
    let shared: Vec<ProcessKey> = list.iter().filter_map(key).collect();
    let holders = if shared.is_empty() {
        list.iter().filter_map(|pair| Some((key(pair.get(0)?)?, pair.get(1)?.as_array()?.iter().filter_map(key).collect()))).collect()
    } else {
        keys.iter().map(|key| (*key, shared.clone())).collect()
    };
    let at = read(value, "at").unwrap_or_else(crate::demo::now);
    Some(Item {
        id: read(value, "id").unwrap_or_else(new_id),
        at,
        keys,
        holders,
        root: value.get("root").and_then(key),
        cause: read(value, "cause"),
        session: read(value, "session").unwrap_or_default(),
        process: read(value, "process").unwrap_or_else(|| crate::t!("进程")),
        memory: read(value, "memory").unwrap_or_default(),
        reason: read(value, "reason").unwrap_or_default(),
        automatic: read(value, "automatic").unwrap_or(true),
        deadline: read(value, "deadline").map(Duration::from_millis),
        condition: read(value, "condition").unwrap_or_default(),
        spares_listeners: read(value, "sparesListeners").unwrap_or(true),
        resumes_when_calm: read(value, "resumesWhenCalm").unwrap_or(false),
        was_paused: read(value, "wasPaused").unwrap_or(false),
        reminded_at: read(value, "remindedAt").unwrap_or(at),
    })
}

/// started 写作文字，也接受数字
fn key(value: &Value) -> Option<ProcessKey> {
    let started = value.get("started")?;
    Some(ProcessKey { pid: value.get("pid")?.as_u64()?.try_into().ok()?, started: started.as_u64().or_else(|| started.as_str()?.parse().ok())? })
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests;
