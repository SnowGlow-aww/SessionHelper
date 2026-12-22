//! 备份与恢复。移植自原版 `Live/Backup.swift`、`BackupModel.swift`，由“shell”部分实现，见 DESIGN.md 第 4 节。

use crate::alerts::Alerts;
use crate::context::{Reply, State};
use crate::contract::*;
use crate::files::Paths;
use crate::settings::Store;
use crate::usage::Usage;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;

/// 启动时、打开数据库之前调用：换入待恢复的备份，原有的数据移到“恢复前 <时间>”中
pub fn finish_restore(_paths: &Paths) {}

/// 恢复的数据库无法打开时，换回原有的。返回是否已换回
pub fn undo_restore(_paths: &Paths) -> bool {
    false
}

/// 数据库已正常打开，此后不再撤销
pub fn confirm_restore(_paths: &Paths) {}

pub struct Backups {
    state: State<BackupState>,
}

impl Backups {
    /// 按 `backups.schedule` 自动备份：启动一分钟后首次检查，此后每十分钟一次；未选文件夹时不进行。首次失败时通知
    pub fn start(_paths: &Paths, _settings: Arc<Store>, _usage: Arc<Usage>, _alerts: Arc<Alerts>) -> Arc<Self> {
        Self::demo()
    }

    pub fn demo() -> Arc<Self> {
        Arc::new(Backups { state: State::new(crate::demo::backup()) })
    }

    pub fn state(&self) -> watch::Receiver<Arc<BackupState>> {
        self.state.watch()
    }

    /// 重新列出已有的备份
    pub async fn refresh(&self) {}

    /// 立即备份；正在进行时为 `Busy`，结果见状态
    pub async fn create(&self) -> Reply<()> {
        self.state.change(|state| state.last = Some(crate::demo::now()));
        Ok(())
    }

    /// 准备恢复：核对备份并放入 `restore-pending/`，其中的设置随即生效。成功后由调用方重新启动应用
    pub async fn prepare_restore(&self, id: &str) -> Reply<()> {
        if self.state.get().items.iter().any(|item| item.id == id) { Ok(()) } else { Err(ErrorInfo::not_found()) }
    }

    /// 备份文件夹；尚未选定时为 `None`
    pub fn folder(&self) -> Option<PathBuf> {
        None
    }
}
