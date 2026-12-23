//! 对进程执行干预。每次先以 pidfd 固定该进程，再核对启动时间与所有者，然后在同一句柄上发出信号，因此不会误及重用了进程号的其他进程。

use super::guard::Guard;
use super::proc::Proc;
use crate::contract::ProcessKey;
use crate::sys::{Control, ControlAbilities, Paused, VERIFIED};
use rustix::fd::OwnedFd;
use rustix::process::{pidfd_open, pidfd_send_signal, Pid, PidfdFlags, Signal};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const SHELLS: [&str; 9] = ["bash", "sh", "zsh", "dash", "ash", "ksh", "fish", "tcsh", "csh"];

pub struct Controls {
    proc: Arc<Proc>,
    /// 守护所用的程序与参数，其后再加清单的路径；测试时替换
    guard: (PathBuf, Vec<OsString>),
    running: Mutex<Option<Guard>>,
    abilities: ControlAbilities,
}

impl Controls {
    pub fn new(proc: Arc<Proc>) -> Self {
        let program = std::env::current_exe().unwrap_or_default();
        Self::with_guard(proc, program, vec!["--guard".into()])
    }

    pub fn with_guard(proc: Arc<Proc>, program: PathBuf, arguments: Vec<OsString>) -> Self {
        // 5.3 之前的内核，以及禁止这一调用的容器中没有 pidfd，此时不能可靠地核对，一律不操作
        let own = std::process::id();
        let fixed = pid(own).is_some_and(|own| pidfd_open(own, PidfdFlags::empty()).is_ok());
        // 能读到自己的环境变量，即 /proc 完整可用；识别命令要靠它
        let known = std::fs::metadata("/proc/self/environ").is_ok() && std::fs::read("/proc/self/stat").is_ok();
        let pause = VERIFIED && fixed && known;
        let abilities = ControlAbilities { pause, intervene: pause, graceful: true };
        Controls { proc, guard: (program, arguments), running: Mutex::default(), abilities }
    }

    /// 固定该进程；启动时间或所有者不符时为 `None`
    fn open(&self, key: ProcessKey) -> Option<OwnedFd> {
        let handle = pidfd_open(pid(key.pid)?, PidfdFlags::empty()).ok()?;
        self.proc.matches(key).then_some(handle)
    }

    fn send(&self, keys: &[ProcessKey], signals: &[Signal]) -> Vec<ProcessKey> {
        let one = |key: &&ProcessKey| {
            let Some(handle) = self.open(**key) else { return false };
            let done = pidfd_send_signal(&handle, signals[0]).is_ok();
            signals[1..].iter().filter(|_| done).for_each(|signal| _ = pidfd_send_signal(&handle, *signal));
            done
        };
        keys.iter().filter(one).copied().collect()
    }
}

fn pid(pid: u32) -> Option<Pid> {
    Pid::from_raw(i32::try_from(pid).ok()?)
}

impl Control for Controls {
    fn exists(&self, key: ProcessKey) -> bool {
        self.proc.matches(key)
    }

    fn is_paused(&self, key: ProcessKey) -> bool {
        self.proc.find(key.pid).is_some_and(|stat| stat.started == key.started && stat.state == b'T')
    }

    /// 暂停进程，并先停下正在等待它的各级 shell：zsh 的子 shell 发现子进程停住时，会立即使其继续运行；
    /// 交互式的 bash 则会当作命令已经结束，接着执行下一步。恢复时次序相反：先恢复进程，再恢复 shell。
    fn pause(&self, keys: &[ProcessKey]) -> Paused {
        if !self.abilities.pause {
            return Paused::default();
        }
        // 上级先于下级启动，按启动时间依次停下
        let mut targets: Vec<(ProcessKey, OwnedFd)> = keys.iter().filter_map(|key| Some((*key, self.open(*key)?))).collect();
        targets.sort_by_key(|(key, _)| (key.started, key.pid));
        targets.dedup_by_key(|(key, _)| *key);
        let wanted: HashSet<ProcessKey> = targets.iter().map(|(key, _)| *key).collect();
        // 一并停下的 shell，以及其中原本就已停住的
        let (mut stopped, mut already) = (Vec::<(ProcessKey, OwnedFd)>::new(), HashSet::new());
        let mut holders = HashMap::new();
        for (target, _) in &targets {
            let (mut chain, mut current) = (Vec::new(), self.proc.find(target.pid).map_or(0, |stat| stat.parent));
            while chain.len() < 32 && current > 1 {
                let Some(stat) = self.proc.find(current).filter(|stat| SHELLS.contains(&stat.name.as_str())) else { break };
                let key = ProcessKey { pid: current, started: stat.started };
                if wanted.contains(&key) {
                    break;
                }
                chain.push(key);
                current = stat.parent;
            }
            for key in chain.iter().rev() {
                if stopped.iter().any(|(known, _)| known == key) {
                    continue;
                }
                let Some(handle) = self.open(*key) else { continue };
                if self.is_paused(*key) {
                    already.insert(*key);
                }
                if pidfd_send_signal(&handle, Signal::STOP).is_ok() {
                    stopped.push((*key, handle));
                }
            }
            chain.retain(|key| stopped.iter().any(|(known, _)| known == key));
            holders.insert(*target, chain);
        }
        let paused: Vec<ProcessKey> = targets.iter().filter(|(key, handle)| self.proc.matches(*key) && pidfd_send_signal(handle, Signal::STOP).is_ok()).map(|(key, _)| *key).collect();
        // 进程恰好在此时退出的，不能让等待它的 shell 一直停着
        holders.retain(|key, _| paused.contains(key));
        let needed: HashSet<ProcessKey> = holders.values().flatten().copied().collect();
        for (_, handle) in stopped.iter().filter(|(key, _)| !needed.contains(key) && !already.contains(key)) {
            let _ = pidfd_send_signal(handle, Signal::CONT);
        }
        Paused { keys: paused, holders }
    }

    fn resume(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        self.send(keys, &[Signal::CONT])
    }

    /// 已暂停的进程须先恢复，才能响应退出请求
    fn terminate(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        self.send(keys, &[Signal::TERM, Signal::CONT])
    }

    fn force_quit(&self, keys: &[ProcessKey]) {
        self.send(keys, &[Signal::KILL]);
    }

    /// 守护已在运行时立即返回；首次约需数十毫秒
    fn guard(&self, list: &Path) -> bool {
        if !self.abilities.pause {
            return false;
        }
        let mut running = self.running.lock().unwrap();
        if running.as_mut().is_some_and(|guard| guard.watches(list)) {
            return true;
        }
        *running = Guard::start(&self.guard.0, &self.guard.1, list);
        running.is_some()
    }

    fn abilities(&self) -> ControlAbilities {
        self.abilities
    }
}
