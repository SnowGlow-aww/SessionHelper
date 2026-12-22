//! 内存压力的判定，见 DESIGN.md 第 8.3 节。Linux 不像 macOS 那样给出等级，因此自行换算；阈值都在这里，为初值，尚待以实际负载校准。

use super::parse::{Memory, Stall};
use crate::contract::PressureLevel;

/// 达到其中任一项即为该等级；可用内存与交换空间须同时不足。单位均为百分比
struct Limits {
    /// 部分任务因等待内存而停顿；告急时看全部任务
    stalled: f64,
    available: f64,
    swap: f64,
}

/// 须早于 systemd-oomd（默认停顿 60% 持续 30 秒）与 earlyoom（可用内存与交换空间都低于 10%）动作：它们会结束整个控制组，可能连同终端与会话
const CRITICAL: Limits = Limits { stalled: 10.0, available: 5.0, swap: 10.0 };
const WARNING: Limits = Limits { stalled: 10.0, available: 10.0, swap: 50.0 };
/// 降级须比阈值宽裕这么多，以免来回变动
const MARGIN: f64 = 5.0;

/// 返回百分比与等级。没有停顿的数据时（内核未开启 PSI）只看可用内存；没有交换空间时视其余下为零
pub fn assess(memory: &Memory, stall: Option<Stall>, before: PressureLevel) -> (u32, PressureLevel) {
    let share = |part: u64, whole: u64| if whole == 0 { 0.0 } else { part as f64 / whole as f64 * 100.0 };
    let (available, swap) = (share(memory.available, memory.total), share(memory.swap_free, memory.swap));
    let stall = stall.unwrap_or_default();
    let reached = |limits: &Limits, stalled: f64, held: bool| {
        let margin = if held { MARGIN } else { 0.0 };
        stalled >= limits.stalled - margin || memory.total > 0 && available < limits.available + margin && swap < limits.swap + margin
    };
    let level = if reached(&CRITICAL, stall.full, before == PressureLevel::Critical) {
        PressureLevel::Critical
    } else if reached(&WARNING, stall.some, before != PressureLevel::Normal) {
        PressureLevel::Warning
    } else {
        PressureLevel::Normal
    };
    let used = if memory.total == 0 { 0.0 } else { 100.0 - available };
    let stalled = if stall.some > 0.0 { (60.0 + 2.0 * stall.some + 2.0 * stall.full).min(100.0) } else { 0.0 };
    (used.max(stalled).round().clamp(0.0, 100.0) as u32, level)
}
