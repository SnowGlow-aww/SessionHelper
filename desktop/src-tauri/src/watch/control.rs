//! 对进程执行干预：经由 [`crate::sys::Control`]，并处理其前后的次序——首次暂停之前先建立守护，请求退出 15 秒后仍未退出的强制结束。

use crate::contract::{InterventionKind, ProcessKey};
use crate::sys::{Control, Host, Paused, System};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 数据库一类的程序需要一些时间写回数据
const PATIENCE: Duration = Duration::from_secs(15);

pub struct Controller {
    control: Arc<dyn Control>,
    host: Arc<dyn Host>,
    paused: PathBuf,
    /// 已请求退出的进程，与届时强制结束的时间（以运行时间计）
    leaving: Mutex<Vec<(Duration, Vec<ProcessKey>)>>,
}

impl Controller {
    /// paused 为暂停清单的位置，交给守护
    pub fn new(system: &System, paused: PathBuf) -> Self {
        Controller { control: system.control.clone(), host: system.host.clone(), paused, leaving: Mutex::default() }
    }

    /// 能够暂停，且应用意外退出后仍能恢复
    pub fn can_pause(&self) -> bool {
        self.control.abilities().pause && self.control.guard(&self.paused)
    }

    /// 返回实际生效的进程；暂停时另有一并停下的上级 shell。不能暂停的系统上不作任何更改
    pub fn perform(&self, kind: InterventionKind, keys: &[ProcessKey]) -> Paused {
        if keys.is_empty() {
            return Paused::default();
        }
        let done = match kind {
            InterventionKind::Pause => return if self.can_pause() { self.control.pause(keys) } else { Paused::default() },
            InterventionKind::Resume => self.control.resume(keys),
            InterventionKind::LowerPriority => self.control.lower_priority(keys),
            InterventionKind::Terminate => self.control.terminate(keys),
        };
        if kind == InterventionKind::Terminate && !done.is_empty() {
            self.leaving.lock().unwrap().push((self.host.uptime() + PATIENCE, done.clone()));
        }
        Paused { keys: done, ..Paused::default() }
    }

    /// 满时限仍未退出的强制结束，用户其间选择继续运行的除外。返回距下一次还有多久
    pub fn finish(&self, spared: &HashSet<ProcessKey>) -> Option<Duration> {
        let now = self.host.uptime();
        let mut leaving = self.leaving.lock().unwrap();
        let due: Vec<ProcessKey> = leaving.iter().filter(|(at, _)| *at <= now).flat_map(|(_, keys)| keys).filter(|key| !spared.contains(key)).copied().collect();
        leaving.retain(|(at, _)| *at > now);
        let next = leaving.iter().map(|(at, _)| at.saturating_sub(now)).min();
        drop(leaving);
        if !due.is_empty() {
            self.control.force_quit(&due);
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::demo::{FakeProcess, Machine};

    fn key(pid: u32) -> ProcessKey {
        ProcessKey { pid, started: u64::from(pid) }
    }

    #[test]
    fn stubborn_processes_are_forced_out_later() {
        let machine = Machine::new();
        machine.processes.lock().unwrap().extend((10..14).map(|pid| FakeProcess::new(pid, None, "node")));
        machine.processes.lock().unwrap().iter_mut().take(2).for_each(|process| process.stubborn = true);
        let control = Controller::new(&machine.clone().system(), PathBuf::new());
        assert_eq!(control.perform(InterventionKind::Terminate, &[key(10), key(11), key(12), key(99)]).keys, [key(10), key(11), key(12)]);
        let spared = HashSet::from([key(11)]);
        *machine.uptime.lock().unwrap() += Duration::from_secs(14);
        assert_eq!(control.finish(&spared), Some(Duration::from_secs(1)));
        assert!(machine.exists(key(10)) && !machine.exists(key(12)), "请求退出之后仍给出时间");
        *machine.uptime.lock().unwrap() += Duration::from_secs(1);
        assert_eq!(control.finish(&spared), None);
        assert!(!machine.exists(key(10)) && machine.exists(key(11)) && machine.exists(key(13)), "不退出的强制结束；用户选择继续运行的不结束");
    }

    #[test]
    fn nothing_is_paused_without_a_guard() {
        let machine = Machine::new();
        machine.processes.lock().unwrap().push(FakeProcess::new(10, None, "node"));
        machine.abilities.lock().unwrap().pause = false;
        let control = Controller::new(&machine.clone().system(), PathBuf::new());
        assert_eq!(control.perform(InterventionKind::Pause, &[key(10)]), Paused::default());
        assert!(!machine.is_paused(key(10)));
    }
}
