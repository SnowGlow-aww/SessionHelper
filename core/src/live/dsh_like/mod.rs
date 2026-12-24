//! DSH 类格式：DeepSeek Harness 与由它发展而来的工具，记录会话的方式相同。这里是相同的部分，由各工具的读取器共用；
//! 不同的部分写在各自的 [`Dialect`] 中，见 `super::dsh` 与 `super::ftai`，它们互不引用。
//!
//! 界线：一行怎样读出、各项变化怎样汇总为状态，在这里；某一种记录是什么意思，由各工具自己解释。因此这里不得按工具判断。
//!
//! 每个会话一个文件夹：`<数据文件夹>/sessions/<项目>/<会话>`，记录在其中的 `session.v<版本>.jsonl.zstd`，只追加，每写一批即增加
//! 一个独立的 zstd 帧；关闭压缩时没有 `.zstd`。子代理也各有一份，在开头写明上级。
//!
//! 会话开着期间，执行它的进程以可写方式打开着其中的 `session.lock` 并加锁，由此得知哪些会话开着、属于哪个进程。绝不能加锁：
//! 对方会以为会话正由别处执行而报错。Windows 上改用内核对象，没有这个文件，因此由文件夹与时间推断，见 [`opened`]。

mod record;
#[cfg(test)]
pub(super) mod testing;

#[cfg(test)]
pub(super) use record::WINDOW;
pub(super) use record::{said, Event, Log, Record};

use super::transcript::{names, Stamp};
use super::{same_folder, Agent, Millis, Process, Session, State, View};
use crate::dsh_like_file::version;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 只看近期有改动的会话
const RECENT: Millis = 3 * 24 * 3600 * 1000;
/// 没有锁文件时，由执行各处会话的进程执行的，多久以内有改动的视为开着
const LATELY: Millis = 3600 * 1000;
/// 文件夹在此时长以内有改动的，再次列出：同一时刻可能又有新的文件，而修改时间不变
const FRESH: Millis = 3000;
pub(super) const LOCK: &str = "session.lock";

/// 一种工具自己的部分
pub(super) trait Dialect: Send + 'static {
    /// 工具的名称，用于日志
    const NAME: &'static str;
    /// 能够解读的格式版本。其他版本的含义不明，不推断状态，也不退而读取留在原处的旧文件
    const VERSIONS: RangeInclusive<u32>;

    /// 此工具的进程
    fn running<'a>(view: &'a View) -> Vec<&'a Process>;
    /// 进程的数据文件夹，其中的 `sessions` 存放会话
    fn home(view: &View, process: &Process) -> PathBuf;
    /// 进程是否执行各处的会话，而不只是它所在文件夹中的。只在没有锁文件时用到
    fn serves(view: &View, process: &Process) -> bool;
    /// 由一条记录更新状态。即使与其他工具相同，也各自写明：一方改变时，不影响另一方
    fn take(record: &mut Record, event: &Event);
}

/// 各文件夹中的名称；文件夹没有改动时不必再次列出
type Listed = HashMap<PathBuf, (Stamp, Arc<Vec<String>>)>;

pub(super) struct DshLike<D> {
    pub(super) folders: Listed,
    pub(super) logs: HashMap<PathBuf, Log>,
    /// 已提示过的、不能解读的版本
    unknown: HashSet<u32>,
    dialect: PhantomData<D>,
}

impl<D> Default for DshLike<D> {
    fn default() -> Self {
        DshLike { folders: HashMap::new(), logs: HashMap::new(), unknown: HashSet::new(), dialect: PhantomData }
    }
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

impl<D: Dialect> super::Reader for DshLike<D> {
    fn sessions(&mut self, view: &View) -> Vec<Session> {
        let running = D::running(view);
        if running.is_empty() {
            *self = Self::default();
            return vec![];
        }
        let mut roots: Vec<(PathBuf, Vec<&Process>)> = vec![];
        for process in running {
            let root = D::home(view, process).join("sessions");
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
                    self.logs.entry(file.path.clone()).or_default().update(&file.path, &file.stamp, D::take);
                    used.insert(file.path.clone());
                    owned.push((file, owner));
                }
            }
            sessions.extend(list(&opened::<D>(view, running, owned, &self.logs)));
        }
        self.logs.retain(|path, _| used.contains(path));
        sessions
    }
}

impl<D: Dialect> DshLike<D> {
    fn recent(&mut self, root: &Path, known: &mut Listed, now: Millis) -> Vec<File> {
        let mut files = vec![];
        for project in self.names(root, known, now).iter() {
            let project = root.join(project);
            for session in self.names(&project, known, now).iter() {
                let folder = project.join(session);
                let names = self.names(&folder, known, now);
                // 格式更新后，旧的文件仍留在原处
                let Some((version, name)) = names.iter().filter_map(|name| Some((version(name)?, name))).max() else { continue };
                let path = folder.join(name);
                let Some(stamp) = Stamp::of(&path).filter(|stamp| now - stamp.modified < RECENT) else { continue };
                if !D::VERSIONS.contains(&version) {
                    if self.unknown.insert(version) {
                        log::warn!("{} 的会话格式 v{version} 暂不支持，未列出这些会话", D::NAME);
                    }
                    continue;
                }
                files.push(File { path, stamp, locked: names.iter().any(|name| name == LOCK) });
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

// ───────────── 打开着的会话 ─────────────

/// 各会话由哪个进程执行。没有锁文件的，取最近一次写入之前启动的进程：与会话在同一文件夹中的优先，且每个进程只对应最近的一个会话；
/// 其次为执行各处会话的进程，见 [`Dialect::serves`]。正在执行的一律列出
fn opened<'a, D: Dialect>(view: &View, running: &[&'a Process], mut files: Vec<(File, Option<&'a Process>)>, logs: &'a HashMap<PathBuf, Log>) -> Vec<Open<'a>> {
    let unknown = files.iter().any(|(_, owner)| owner.is_none());
    let (servers, direct): (Vec<&Process>, Vec<&Process>) = running.iter().copied().filter(|_| unknown).partition(|process| D::serves(view, process));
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
        // 有的界面一打开就建立一个空白的会话，它自己也不列出
        if !record.begun && agents.is_empty() {
            continue;
        }
        // 前台执行的命令也记作任务
        let commands = if own.is_some() { 0 } else { record.jobs_since(main.process.started) };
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
