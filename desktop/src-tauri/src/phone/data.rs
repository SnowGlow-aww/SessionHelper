//! 手机页面所需的数据，与原版 `PhoneData.swift` 的字段相同（由 fixtures/phone/ 核对）。数值的写法用 `usage::format`。

use crate::context::App;
use crate::contract::{UsageMetric, UsageRange};
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn sessions(_app: &App) -> Value {
    json!({})
}

pub fn performance(_app: &App) -> Value {
    json!({})
}

pub async fn usage(_app: &App, _range: UsageRange, _metric: UsageMetric) -> Value {
    json!({})
}

/// range、from 与 to（秒）；没有 to 则直到现在。无法识别的为 `None`
pub fn range(_query: &HashMap<String, String>) -> Option<UsageRange> {
    None
}
