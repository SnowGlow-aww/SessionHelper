//! 价格目录（models.dev 与 modelinfo.dev）：载入、筛选、勾选与同步。移植自原版 `ModelCatalog.swift`、`CatalogSync.swift`。

use crate::context::Reply;
use crate::contract::{CatalogEntry, CatalogSource};

/// 会阻塞，在后台线程调用。15 秒没有进展即放弃，总计 60 秒，至多 32 MB
pub fn fetch(_source: CatalogSource) -> Reply<Vec<CatalogEntry>> {
    Err(crate::contract::ErrorInfo::unsupported())
}
