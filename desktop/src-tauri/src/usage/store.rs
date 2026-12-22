//! 用量数据的入口：打开数据库、定期扫描会话日志。界面以 `UsageStatus::revision` 为依据重新取数。

use crate::context::{Reply, State};
use crate::contract::*;
use crate::files::Paths;
use crate::settings::Store;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;

/// 今日用量，供托盘使用；文字由 `format` 写成。费用为美元
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Today {
    pub cost: f64,
    pub tokens: u64,
    pub requests: u64,
    pub hit_rate: Option<f64>,
}

pub struct Usage {
    status: State<UsageStatus>,
    catalog: State<CatalogState>,
}

impl Usage {
    /// 打开 `usage.db`，并建立低优先级的扫描线程（扫描、维护、导入与重建依次进行）。
    /// 恢复的数据库无法打开时换回原有的（[`crate::backup::undo_restore`]）；仍打不开时 `UsageStatus::available` 为假并附原因。
    pub fn start(_paths: &Paths, settings: Arc<Store>) -> Arc<Self> {
        Self::demo(settings)
    }

    /// 演示：不打开数据库，也不联网
    pub fn demo(_settings: Arc<Store>) -> Arc<Self> {
        Arc::new(Usage { status: State::new(crate::demo::usage_status()), catalog: State::new(crate::demo::catalog_state()) })
    }

    pub fn status(&self) -> watch::Receiver<Arc<UsageStatus>> {
        self.status.watch()
    }

    /// 今日用量；没有数据时为 `None`。随 `status` 的 revision 与日期改变
    pub fn today(&self) -> Option<Today> {
        Some(Today { cost: 12.3, tokens: 4_560_000, requests: 78, hit_rate: Some(0.9) })
    }

    /// 用量页是否可见（每个窗口各计一次），决定扫描间隔
    pub fn set_viewer(&self, _window: &str, _visible: bool) {}

    // ───────────── 查询 ─────────────

    pub async fn report(&self, query: UsageQuery) -> Reply<UsageReport> {
        Ok(crate::demo::report(&query))
    }

    pub async fn requests(&self, _query: UsageQuery, page: u32, page_size: u32) -> Reply<RequestPage> {
        Ok(crate::demo::requests(page, page_size))
    }

    // ───────────── 操作：同类操作正在进行时为 `Busy` ─────────────

    /// 立即扫描
    pub async fn sync(&self) -> Reply<SyncReport> {
        Ok(SyncReport { imported: 12, skipped: 0, files: 86, duplicates: 0, deferred: 0, errors: vec![] })
    }

    /// 备份数据库后重建 Codex 用量
    pub async fn rebuild_codex(&self) -> Reply<SyncReport> {
        self.sync().await
    }

    /// 从 `~/.cc-switch/cc-switch.db` 导入
    pub async fn import_cc_switch(&self) -> Reply<CcSwitchResult> {
        Ok(CcSwitchResult { requests: 1200, days: 90, pricing: 40, files: 300, offer: vec![] })
    }

    /// 沿用上一次导入时所列的显示设置
    pub async fn adopt_cc_switch(&self) -> Reply<()> {
        Ok(())
    }

    /// 立即更新汇率
    pub async fn refresh_rates(&self) -> Reply<()> {
        Ok(())
    }

    /// 在扫描、维护与导入之外的时间执行，供备份使用
    pub async fn exclusive<T: Send>(&self, work: impl FnOnce() -> T + Send) -> T {
        work()
    }

    // ───────────── 定价 ─────────────

    pub async fn pricing(&self) -> Reply<PricingTable> {
        Ok(crate::demo::pricing())
    }

    /// 新增或覆盖一行。单价须为普通的非负小数，否则为 `Invalid`
    pub async fn save_pricing(&self, _row: PricingRow) -> Reply<()> {
        Ok(())
    }

    pub async fn delete_pricing(&self, _id: &str) -> Reply<()> {
        Ok(())
    }

    /// 重新读入 `model-pricing.json`
    pub async fn reload_pricing(&self) -> Reply<()> {
        Ok(())
    }

    /// `model-pricing.json` 的位置
    pub fn pricing_file(&self) -> PathBuf {
        PathBuf::from("model-pricing.json")
    }

    // ───────────── 价格目录 ─────────────

    pub fn catalog(&self) -> watch::Receiver<Arc<CatalogState>> {
        self.catalog.watch()
    }

    /// 联网载入目录；force 为假时一小时内不重复
    pub async fn load_catalog(&self, _force: bool) -> Reply<()> {
        Ok(())
    }

    /// 没有条件时列 50 条（选择时 80），有条件时至多 200 条（选择时 300）
    pub async fn search_catalog(&self, _query: CatalogQuery) -> Reply<CatalogPage> {
        Ok(crate::demo::catalog_page())
    }

    /// 在选择对话框中勾选，返回新的勾选；不保存
    pub async fn pick_catalog(&self, draft: CatalogConfig, pick: CatalogPick) -> Reply<CatalogConfig> {
        Ok(catalog_pick(draft, pick))
    }

    /// 写入所选模型的价格，返回条数
    pub async fn import_catalog(&self, keys: Vec<String>) -> Reply<u32> {
        Ok(keys.len() as u32)
    }

    /// 保存来源、自动同步与所选的模型。更换来源或开启自动同步后，随即同步一次
    pub async fn configure_catalog(&self, config: CatalogConfig) -> Reply<CatalogState> {
        self.catalog.change(|state| state.config = config);
        Ok((*self.catalog.get()).clone())
    }

    pub async fn sync_catalog(&self) -> Reply<CatalogSyncResult> {
        Ok(CatalogSyncResult { checked: 42, changed: 3 })
    }
}

/// 空实现：只处理单个模型
fn catalog_pick(mut draft: CatalogConfig, pick: CatalogPick) -> CatalogConfig {
    if let CatalogPick::Toggle { key } = pick {
        if draft.selected.contains(&key) { draft.selected.retain(|item| *item != key) } else { draft.selected.push(key) }
    }
    draft
}
