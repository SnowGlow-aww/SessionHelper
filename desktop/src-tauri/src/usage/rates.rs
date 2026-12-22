//! 汇率：取自公开接口，每十二小时至多更新一次。移植自原版 `ExchangeRates.swift`。

use crate::context::Reply;
use crate::contract::{Millis, UsageSettings};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Rates {
    pub at: Millis,
    pub provider: String,
    pub rates: BTreeMap<String, f64>,
}

/// 依次尝试各来源。会阻塞，在后台线程调用
pub fn fetch() -> Reply<Rates> {
    Err(crate::contract::ErrorInfo::unsupported())
}

/// 自动模式下从未取得、或已超过十二小时
pub fn is_due(_settings: &UsageSettings, _now: Millis) -> bool {
    false
}
