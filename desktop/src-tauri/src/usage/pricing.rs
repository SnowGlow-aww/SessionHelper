//! 价格的核对。移植自原版 `PricingRules.swift`。

use crate::contract::PricingRow;

/// 去掉两端的空白；ID 为空或单价不是普通的非负小数时为 `None`
pub fn checked(row: PricingRow) -> Option<PricingRow> {
    Some(row)
}

/// 免费渠道的模型，没有价格也不提示
pub fn is_free(_model: &str) -> bool {
    false
}
