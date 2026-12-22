//! 定期采样，交由 [`super::watchdog`] 判断，发出预警并按设置干预。间隔见原版 `PerformanceModel.step`。

use super::Sample;
use crate::alerts::Alerts;
use crate::context::{Reply, State};
use crate::contract::*;
use crate::files::Paths;
use crate::settings::Store;
use crate::sources::Snapshot;
use crate::sys::{Load, System};
use std::sync::Arc;
use tokio::sync::watch;

pub struct Monitor {
    state: State<PerformanceState>,
    sample: State<Sample>,
}

impl Monitor {
    /// 读入暂停清单并恢复上次遗留的进程，再建立采样线程。首次 [`Monitor::receive`] 之前不采样
    pub fn start(_system: &System, _settings: Arc<Store>, _alerts: Arc<Alerts>, _paths: &Paths) -> Arc<Self> {
        Self::demo()
    }

    /// 固定内容，不采样
    pub fn demo() -> Arc<Self> {
        let state = crate::demo::performance();
        let load = Load { memory: state.memory, available: state.memory / 2, swap: state.swap, percent: state.pressure.percent, level: state.pressure.level };
        let sample = Sample { measured: state.measured, load, cores: state.cores, rows: state.rows.clone() };
        Arc::new(Monitor { state: State::new(state), sample: State::new(sample) })
    }

    /// 性能页的状态。暂停清单与干预记录随时更新；各行只在性能页可见时更新
    pub fn state(&self) -> watch::Receiver<Arc<PerformanceState>> {
        self.state.watch()
    }

    /// 最近一次采样，不论性能页是否可见
    pub fn sample(&self) -> watch::Receiver<Arc<Sample>> {
        self.sample.watch()
    }

    /// 每次扫描会话后调用，不阻塞
    pub fn receive(&self, _snapshot: Arc<Snapshot>) {}

    /// 面板的性能页是否可见，决定采样间隔
    pub fn set_visible(&self, _visible: bool) {}

    /// 手机取数时调用：此后 12 秒内视同性能页可见
    pub fn watch_remotely(&self) {}

    /// 用户从页面操作。只接受最近一次采样中属于命令的进程，或暂停清单中的项；其他为 `NotFound`
    pub fn control(&self, action: ProcessAction, target: ProcessTarget) -> Reply<ControlResult> {
        let state = self.state.get();
        let found = match &target {
            ProcessTarget::Process { key } => state.rows.iter().flat_map(|row| &row.processes).any(|process| process.key == *key && process.is_command),
            ProcessTarget::Paused { id } => state.paused.iter().any(|item| item.id == *id),
        };
        if !found {
            return Err(ErrorInfo::not_found());
        }
        // 空实现：只在演示的状态中标明暂停与继续
        self.state.change(|state| {
            for process in state.rows.iter_mut().flat_map(|row| &mut row.processes).filter(|process| matches!(&target, ProcessTarget::Process { key } if process.key == *key)) {
                process.paused = action == ProcessAction::Pause;
            }
        });
        Ok(ControlResult { done: 1, total: 1, message: None })
    }

    /// 用户在通知中的选择。进程可能已不在最近一次采样中，因此以进程标识指定；会话名为中文原文
    pub fn act(&self, _action: ProcessAction, _keys: &[ProcessKey], _session: &str, _process: &str) {}

    /// 恢复全部由本应用暂停的进程并停止采样，返回后才可退出
    pub fn shutdown(&self) {}
}
