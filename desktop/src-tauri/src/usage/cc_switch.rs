//! CC Switch 中与用量统计有关的设置。其设置文件还包含账号等其他内容，这里只取以下几项，其余不保留、不记录。移植自原版 `CCSwitchSettings.swift`。

use super::rates;
use crate::contract::{Currency, Millis, RateSource, TodayItem, TrendChart, UsageSettings};
use crate::files::Paths;
use crate::settings::{clamp_usage, APPLE_EPOCH};
use crate::t;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub fn database(paths: &Paths) -> PathBuf {
    paths.home.join(".cc-switch/cc-switch.db")
}

fn file(paths: &Paths) -> PathBuf {
    paths.home.join(".cc-switch/settings.json")
}

/// 本机有 CC Switch 的数据
pub fn available(paths: &Paths) -> bool {
    database(paths).is_file()
}

/// 各项为 None 表示 CC Switch 中没有设置过，或无法识别
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub auto_sync: Option<bool>,
    pub refresh_interval: Option<i32>,
    pub currency: Option<Currency>,
    pub exchange_rates: Option<BTreeMap<String, f64>>,
    pub rate_source: Option<RateSource>,
    pub auto_exchange_rates: Option<BTreeMap<String, f64>>,
    pub rate_at: Option<Millis>,
    pub rate_provider: Option<String>,
    pub today_items: Option<Vec<TodayItem>>,
    pub trend_chart: Option<TrendChart>,
}

/// 固定的次序，也是保存时的次序
const TODAY: [TodayItem; 4] = [TodayItem::Cost, TodayItem::Tokens, TodayItem::Requests, TodayItem::HitRate];

impl Options {
    pub fn read(paths: &Paths) -> Option<Self> {
        Self::parse(&std::fs::read(file(paths)).ok()?)
    }

    /// 逐项读取：个别项的类型不符时忽略该项
    pub fn parse(data: &[u8]) -> Option<Self> {
        let Value::Object(file) = serde_json::from_slice(data).ok()? else { return None };
        fn take<T: DeserializeOwned>(map: &Map<String, Value>, key: &str) -> Option<T> {
            serde_json::from_value(map.get(key)?.clone()).ok()
        }
        let mut options = Options {
            auto_sync: take(&file, "sessionAutoSyncEnabled"),
            refresh_interval: take::<f64>(&file, "usageDashboardRefreshIntervalMs").map(|ms| ((ms / 1000.0) as i32).clamp(5, 3600)),
            ..Default::default()
        };
        let Some(display) = file.get("usageDisplay").and_then(Value::as_object) else { return Some(options) };
        let rates = |key: &str| take::<BTreeMap<String, f64>>(display, key).map(|rates| rates.into_iter().filter(|(code, rate)| rates::is_usable(code, *rate)).collect());
        options.currency = take(display, "currency");
        options.exchange_rates = rates("exchangeRates");
        options.rate_source = take(display, "rateSource");
        options.auto_exchange_rates = rates("autoExchangeRates");
        options.rate_at = take::<f64>(display, "rateFetchedAt").filter(|at| *at > 0.0).map(|at| at as Millis);
        // 仅认可两个已知来源，其余文字不带入
        options.rate_provider = take::<String>(display, "rateProvider").filter(|name| rates::is_known(name));
        options.today_items = take::<Vec<String>>(display, "sidebarTodayItems").map(|saved| {
            let known: Vec<TodayItem> = saved.iter().filter_map(|name| serde_json::from_value(Value::from(name.as_str())).ok()).collect();
            TODAY.into_iter().filter(|item| known.contains(item)).collect()
        });
        options.trend_chart = take(display, "trendChartType");
        Some(options)
    }

    /// 以 CC Switch 中设置过的各项覆盖当前设置，其余保持不变
    pub fn merged(&self, current: &UsageSettings) -> UsageSettings {
        let mut next = current.clone();
        next.auto_sync = self.auto_sync.unwrap_or(next.auto_sync);
        next.refresh_interval = self.refresh_interval.unwrap_or(next.refresh_interval);
        next.currency = self.currency.unwrap_or(next.currency);
        next.exchange_rates.extend(self.exchange_rates.clone().unwrap_or_default());
        next.rate_source = self.rate_source.unwrap_or(next.rate_source);
        // 本应用已取得更新的汇率时不回退
        if let (Some(rates), Some(at)) = (&self.auto_exchange_rates, self.rate_at) {
            if next.rate_at().is_none_or(|known| at > known) {
                next.auto_exchange_rates = rates.clone();
                next.rate_fetched_at = Some(at as f64 / 1000.0 - APPLE_EPOCH);
                next.rate_provider = self.rate_provider.clone();
            }
        }
        next.today_items = self.today_items.clone().unwrap_or(next.today_items);
        next.trend_chart = self.trend_chart.unwrap_or(next.trend_chart);
        clamp_usage(&mut next);
        next
    }

    /// 沿用后会发生变化的项目，供用户确认
    pub fn changes(&self, current: &UsageSettings) -> Vec<String> {
        let next = self.merged(current);
        let mut lines = vec![];
        if next.auto_sync != current.auto_sync {
            lines.push(if next.auto_sync { t!("自动扫描会话日志：开启") } else { t!("自动扫描会话日志：关闭") });
        }
        if next.refresh_interval != current.refresh_interval {
            lines.push(t!("扫描间隔：每 {0} 秒", next.refresh_interval));
        }
        if next.currency != current.currency {
            lines.push(t!("币种：{0}", format!("{} · {}", next.currency.code(), currency_name(next.currency))));
        }
        if next.rate_source != current.rate_source {
            lines.push(t!("汇率来源：{0}", if next.rate_source == RateSource::Auto { t!("自动获取") } else { t!("手动填写") }));
        }
        if next.currency != Currency::Usd && next.rate(next.currency) != current.rate(next.currency) {
            lines.push(t!("汇率：1 USD = {0} {1}", rates::text(next.rate(next.currency)), next.currency.code()));
        } else if next.exchange_rates != current.exchange_rates {
            lines.push(t!("手动填写的汇率"));
        }
        if next.today_items != current.today_items {
            let items: Vec<String> = next.today_items.iter().map(|item| today_name(*item)).collect();
            lines.push(t!("面板今日用量：{0}", if items.is_empty() { t!("不显示") } else { items.join(" + ") }));
        }
        if next.trend_chart != current.trend_chart {
            lines.push(t!("趋势图样式：{0}", if next.trend_chart == TrendChart::Bar { t!("柱形图") } else { t!("曲线面积图") }));
        }
        lines
    }
}

fn currency_name(currency: Currency) -> String {
    match currency {
        Currency::Usd => t!("美元"),
        Currency::Cny => t!("人民币"),
        Currency::Eur => t!("欧元"),
        Currency::Jpy => t!("日元"),
        Currency::Twd => t!("新台币"),
        Currency::Try => t!("土耳其里拉"),
        Currency::Krw => t!("韩元"),
        Currency::Thb => t!("泰铢"),
    }
}

fn today_name(item: TodayItem) -> String {
    match item {
        TodayItem::Cost => t!("金额"),
        TodayItem::Tokens => t!("Token"),
        TodayItem::Requests => t!("请求数"),
        TodayItem::HitRate => t!("缓存命中率"),
    }
}
