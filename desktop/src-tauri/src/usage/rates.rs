//! 汇率：取自公开接口，两个来源均每天更新一次，主来源不可用时改用备用来源。移植自原版 `ExchangeRates.swift`，
//! 其来源为 cc-switch（MIT）的 src-tauri/src/services/exchange_rates.rs 与 src/hooks/useAutoExchangeRates.ts。

use super::web::Fetch;
use crate::contract::{Currency, Millis, RateSource, UsageSettings};
use crate::settings::APPLE_EPOCH;
use crate::t;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Rates {
    pub at: Millis,
    /// 实际取得数据的来源，用于界面署名
    pub provider: String,
    /// 1 美元折合各币种
    pub rates: BTreeMap<String, f64>,
}

type Parse = fn(&[u8]) -> Option<BTreeMap<String, f64>>;
const SOURCES: [(&str, &str, Parse); 2] = [("open.er-api.com", "https://open.er-api.com/v6/latest/USD", open_er_api), ("floatrates.com", "https://www.floatrates.com/daily/usd.json", float_rates)];

/// 仅认可的两个来源
pub fn is_known(provider: &str) -> bool {
    SOURCES.iter().any(|(name, ..)| *name == provider)
}

/// 依次尝试各来源，采用第一个能够解析的结果。会阻塞
pub fn fetch(get: &Fetch, now: impl Fn() -> Millis) -> Result<Rates, String> {
    let mut failures = vec![];
    for (name, url, parse) in SOURCES {
        match get(url).and_then(|data| parse(&data).ok_or_else(|| t!("返回的内容无法解析"))) {
            Ok(rates) => return Ok(Rates { at: now(), provider: name.into(), rates }),
            Err(reason) => failures.push(t!("{0}：{1}", name, reason)),
        }
    }
    Err(t!("获取汇率失败（{0}）", failures.join(&t!("；"))))
}

/// {"result":"success","rates":{"CNY":6.67,…}}
pub fn open_er_api(data: &[u8]) -> Option<BTreeMap<String, f64>> {
    let object: Value = serde_json::from_slice(data).ok()?;
    if object["result"] != "success" {
        return None;
    }
    usable(object["rates"].as_object()?.iter().filter_map(|(code, rate)| Some((code.as_str(), rate.as_f64()?))))
}

/// {"cny":{"rate":"6.67",…},…}，数值可能是文字
pub fn float_rates(data: &[u8]) -> Option<BTreeMap<String, f64>> {
    let object: Value = serde_json::from_slice(data).ok()?;
    let rate = |entry: &Value| entry["rate"].as_f64().or_else(|| entry["rate"].as_str()?.trim().parse().ok());
    usable(object.as_object()?.iter().filter_map(|(code, entry)| Some((code.as_str(), rate(entry)?))))
}

/// 仅保留界面提供的币种，并去掉无效的数值；没有剩下的为 None
fn usable<'a>(found: impl Iterator<Item = (&'a str, f64)>) -> Option<BTreeMap<String, f64>> {
    let rates: BTreeMap<String, f64> = found.map(|(code, rate)| (code.to_uppercase(), rate)).filter(|(code, rate)| is_usable(code, *rate)).collect();
    (!rates.is_empty()).then_some(rates)
}

pub fn is_usable(code: &str, rate: f64) -> bool {
    Currency::ALL.iter().any(|currency| *currency != Currency::Usd && currency.code() == code) && rate.is_finite() && rate > 0.0
}

/// 仅在用户选择自动获取、且以其他币种显示时才需要联网：从未取得，或已超过半天
pub fn is_due(settings: &UsageSettings, now: Millis) -> bool {
    settings.rate_source == RateSource::Auto && settings.currency != Currency::Usd && settings.rate_at().is_none_or(|at| now - at >= 12 * 3_600_000)
}

impl Rates {
    pub fn apply(&self, settings: &mut UsageSettings) {
        settings.auto_exchange_rates = self.rates.clone();
        settings.rate_fetched_at = Some(self.at as f64 / 1000.0 - APPLE_EPOCH);
        settings.rate_provider = Some(self.provider.clone());
    }
}

/// 汇率的完整写法，不丢失手动填写的位数：7、6.8、0.000123
pub fn text(rate: f64) -> String {
    if rate == rate.round() && rate.abs() < 1e15 { format!("{}", rate as i64) } else { format!("{rate}") }
}
