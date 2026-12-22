//! 走势图的刻度。移植自原版 `UsageAxis`。

use crate::contract::{Money, Tick, UsageMetric};

/// 三条刻度线：0、中间值与不小于最大值的整数刻度。命中率通常在 90% 以上，从最低值之下开始。费用的 values 已换算为显示币种
pub fn ticks(_metric: UsageMetric, _values: &[Option<f64>], _money: &Money) -> Vec<Tick> {
    vec![]
}
