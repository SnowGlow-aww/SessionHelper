//! 图表的分段：一天以内按小时，两个月以内按天，一年以内按周，更长按月。没有用量的时段同样列出。移植自原版 `UsageBuckets` 与 `UsageDates`。

use crate::contract::{BarUnit, Millis};

/// 起止为秒
pub fn unit(start: i64, end: i64) -> BarUnit {
    match (end - start) as f64 / 86_400.0 {
        days if days <= 1.0 => BarUnit::Hour,
        days if days <= 62.0 => BarUnit::Day,
        days if days <= 370.0 => BarUnit::Week,
        _ => BarUnit::Month,
    }
}

/// 一段的标签与提示中的标题
pub fn label(_at: Millis, _unit: BarUnit, _today: Millis) -> (String, String) {
    (String::new(), String::new())
}
