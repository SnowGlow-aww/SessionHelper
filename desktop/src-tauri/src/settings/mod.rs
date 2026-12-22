//! 设置：默认值、读写、合并与限制，以及界面记住的选择。规则见 DESIGN.md 第 4 节。
//!
//! [`Store`] 是唯一可以更改设置的入口：保存前限制取值，写入为原子替换，更改后通知全部订阅者。

mod defaults;
mod merge;
mod store;
mod ui;

pub use defaults::{defaults, usage_defaults, FONTS};
pub use merge::{clamp, clamp_usage, merge, merge_usage, TODAY_LIMIT};
pub use store::Store;
pub use ui::UiStore;

use crate::contract::{Alerts, Currency, Millis, RateSource, Response, UsageSettings, Watch};
use chrono::{Local, TimeZone, Timelike};

/// 名称是否包含其中任一文字：不分大小写，略去两端的空白；空的一项不计
pub fn matches(name: &str, patterns: &[String]) -> bool {
    let name = name.to_lowercase();
    patterns.iter().map(|pattern| pattern.trim()).any(|pattern| !pattern.is_empty() && name.contains(&pattern.to_lowercase()))
}

/// 是否处于免打扰时段；起止时间可以跨越零点，以本地时间计
pub fn in_quiet_hours(alerts: &Alerts, at: Millis) -> bool {
    if !alerts.quiet_hours || alerts.quiet_from == alerts.quiet_to {
        return false;
    }
    let Some(time) = Local.timestamp_millis_opt(at).single() else { return false };
    let minute = (time.hour() * 60 + time.minute()) as i32;
    if alerts.quiet_from < alerts.quiet_to { (alerts.quiet_from..alerts.quiet_to).contains(&minute) } else { minute >= alerts.quiet_from || minute < alerts.quiet_to }
}

/// 干预程度的快捷设置；各项另行修改后为“自定义”，即 [`preset`] 返回 `None`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Notify,
    Pause,
    Full,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Notify, Preset::Pause, Preset::Full];

    /// 设置清单 `watch.preset` 的取值
    pub fn key(self) -> &'static str {
        ["notify", "pause", "full"][self as usize]
    }

    pub fn apply(self, watch: &mut Watch) {
        use Response::*;
        (watch.leak, watch.leftover, watch.session_limit, watch.shortage, watch.cpu) = match self {
            Preset::Notify => (Notify, Notify, Notify, Notify, Notify),
            Preset::Pause => (Pause, Notify, Pause, Pause, LowerPriority),
            Preset::Full => (Pause, Terminate, Pause, Terminate, LowerPriority),
        };
    }
}

pub fn preset(watch: &Watch) -> Option<Preset> {
    Preset::ALL.into_iter().find(|preset| {
        let mut copy = watch.clone();
        preset.apply(&mut copy);
        copy == *watch
    })
}

impl Response {
    /// 会改变进程，而不只是提醒
    pub fn intervenes(self) -> bool {
        matches!(self, Response::LowerPriority | Response::Pause | Response::Terminate)
    }
}

impl Currency {
    pub const ALL: [Currency; 8] = [Currency::Usd, Currency::Cny, Currency::Eur, Currency::Jpy, Currency::Twd, Currency::Try, Currency::Krw, Currency::Thb];

    /// 如 USD
    pub fn code(self) -> &'static str {
        ["USD", "CNY", "EUR", "JPY", "TWD", "TRY", "KRW", "THB"][self as usize]
    }

    pub fn symbol(self) -> &'static str {
        ["$", "¥", "€", "¥", "NT$", "₺", "₩", "฿"][self as usize]
    }

    /// 未填写汇率、也尚未自动取到时的初始值
    pub fn default_rate(self) -> f64 {
        [1.0, 6.8, 0.87, 158.0, 32.0, 48.0, 1325.0, 33.5][self as usize]
    }

    /// 面额大的币种少显示两位小数
    pub fn fewer_digits(self) -> u32 {
        if matches!(self, Currency::Jpy | Currency::Krw) { 2 } else { 0 }
    }
}

impl UsageSettings {
    /// 1 美元折合多少：自动模式优先采用自动取得的值，其次为手动填写的值
    pub fn rate(&self, currency: Currency) -> f64 {
        if currency == Currency::Usd {
            return 1.0;
        }
        let manual = self.exchange_rates.get(currency.code());
        let automatic = self.auto_exchange_rates.get(currency.code()).filter(|_| self.rate_source == RateSource::Auto);
        [automatic, manual].into_iter().flatten().copied().find(|rate| rate.is_finite() && *rate > 0.0).unwrap_or(currency.default_rate())
    }

    /// 上次取得汇率的时刻，由文件中自 2001 年起的秒数换算
    pub fn rate_at(&self) -> Option<Millis> {
        self.rate_fetched_at.map(|seconds| ((seconds + APPLE_EPOCH) * 1000.0).round() as Millis)
    }
}

/// 2001-01-01 与 1970-01-01（UTC）相差的秒数。Swift 以前者为时刻的起点
pub const APPLE_EPOCH: f64 = 978_307_200.0;

#[cfg(test)]
mod tests;
