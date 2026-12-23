//! 走势图的刻度。移植自原版 `UsageAxis`，其取法来自 cc-switch（MIT）的 src/components/usage/UsageTrendChart.tsx。

use super::format;
use crate::contract::{Money, Tick, UsageMetric};
use crate::tc;

/// 三条刻度线：0、中间值与不小于最大值的整数刻度。命中率通常在 90% 以上，从最低值之下开始。费用的 values 已换算为显示币种
pub fn ticks(metric: UsageMetric, values: &[Option<f64>], money: &Money) -> Vec<Tick> {
    places(metric, values).into_iter().map(|value| Tick { value, label: label(value, metric, money) }).collect()
}

fn places(metric: UsageMetric, values: &[Option<f64>]) -> Vec<f64> {
    let found = || values.iter().flatten().copied();
    if metric == UsageMetric::HitRate {
        let Some(lowest) = found().reduce(f64::min) else { return vec![0.0, 0.5, 1.0] };
        let low = ((lowest - ((1.0 - lowest) / 2.0).max(0.02)) * 20.0 + 1e-9).floor() / 20.0;
        let floor = if low < 0.5 { 0.0 } else { low };
        return vec![floor, (floor + 1.0) / 2.0, 1.0];
    }
    let largest = found().fold(0.0, f64::max);
    if largest <= 0.0 {
        return vec![0.0];
    }
    let half = largest / 2.0;
    let unit = 10f64.powf(half.log10().floor());
    let mut step = [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0].into_iter().find(|step| step * unit >= half * (1.0 - 1e-9)).unwrap_or(10.0) * unit;
    if matches!(metric, UsageMetric::Tokens | UsageMetric::Requests) {
        step = step.ceil().max(1.0);
    }
    vec![0.0, step, step * 2.0]
}

/// 单位与指标处的写法一致：300M、1.5B
fn label(value: f64, metric: UsageMetric, money: &Money) -> String {
    let quantity = |value: f64| match [(1e9, "B"), (1e6, "M"), (1e3, "K")].into_iter().find(|(unit, _)| value >= *unit) {
        Some((unit, name)) => format::trimmed(value / unit, 2) + name,
        None => format::trimmed(value, 1),
    };
    match metric {
        UsageMetric::Cost if value >= 10_000.0 => money.symbol.clone() + &quantity(value),
        UsageMetric::Cost => money.symbol.clone() + &format::grouped(&format::trimmed(value, 6)),
        UsageMetric::HitRate => format::trimmed(value * 100.0, 1) + "%",
        UsageMetric::Tokens | UsageMetric::Requests | UsageMetric::Speed => quantity(value),
        UsageMetric::FirstToken | UsageMetric::Duration if value >= 60.0 => tc!("{0} 分", "用时", format::trimmed(value / 60.0, 1)),
        UsageMetric::FirstToken | UsageMetric::Duration => tc!("{0} 秒", "用时", format::trimmed(value, 1)),
    }
}
