//! 演示数据：取自 `fixtures/demo/`，与 macOS 版的演示内容相同，两端共用。各模块的空实现与 `--demo` 都由此取得内容。
//!
//! 文件以生成时的时刻为准，读取时平移到现在；用量中的时段按整天平移，使钟点不变。语言为英文时，其中的文字按 `fixtures/demo/en.json` 替换。

use crate::contract::*;
use crate::i18n;
use chrono::{Local, TimeZone};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

const DAY: i64 = 86_400_000;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Clock {
    /// 生成的时刻
    now: Millis,
    /// 生成时所用的时区与 UTC 相差的毫秒数
    offset: i64,
    /// 内容为时刻的字段
    fields: Vec<String>,
}

static CLOCK: LazyLock<Clock> = LazyLock::new(|| serde_json::from_str(include_str!("../../fixtures/demo/clock.json")).expect("clock.json"));
static ENGLISH: LazyLock<HashMap<String, String>> = LazyLock::new(|| serde_json::from_str(include_str!("../../fixtures/demo/en.json")).expect("en.json"));

/// 添加手机时的两个二维码
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PhoneCodes {
    pub pairing: Pairing,
    pub certificate: QrCode,
}

pub fn now() -> Millis {
    chrono::Utc::now().timestamp_millis()
}

/// 平移的毫秒数：exact 为平移到现在；否则为整天，再补上时区之差
fn shift(exact: bool) -> i64 {
    let now = now();
    if exact {
        return now - CLOCK.now;
    }
    let offset = |at: Millis| Local.timestamp_millis_opt(at).single().map_or(0, |time| i64::from(time.offset().local_minus_utc()) * 1000);
    let days = (now + offset(now)).div_euclid(DAY) - (CLOCK.now + CLOCK.offset).div_euclid(DAY);
    days * DAY + CLOCK.offset - offset(now)
}

fn adjust(value: Value, by: i64, english: bool) -> Value {
    match value {
        Value::Object(map) => map
            .into_iter()
            .map(|(key, value)| {
                let moved = value.as_i64().filter(|at| *at > 0 && CLOCK.fields.contains(&key)).map(|at| Value::from(at + by));
                let value = moved.unwrap_or_else(|| adjust(value, by, english));
                (key, value)
            })
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(list) => list.into_iter().map(|value| adjust(value, by, english)).collect(),
        Value::String(text) if english => ENGLISH.get(&text).cloned().unwrap_or(text).into(),
        other => other,
    }
}

fn load<T: DeserializeOwned>(text: &str, exact: bool) -> T {
    let value = serde_json::from_str(text).expect("演示数据不是有效的 JSON"); // 不译
    serde_json::from_value(adjust(value, shift(exact), i18n::current() == Language::English)).expect("演示数据与类型不符") // 不译
}

macro_rules! fixture {
    ($($(#[$m:meta])* $name:ident: $type:ty = $file:literal;)*) => { $($(#[$m])* pub fn $name() -> $type { load(include_str!(concat!("../../fixtures/demo/", $file)), true) })* };
}

fixture! {
    settings: SettingsState = "settings.json";
    /// 桌面的全部设置清单；取一节时以 id 筛选
    form: Form = "form.json";
    theme_editor: ThemeEditor = "theme-editor.json";
    icons: Vec<ToolIcon> = "icons.json";
    performance: PerformanceState = "performance.json";
    usage_status: UsageStatus = "usage-status.json";
    pricing: PricingTable = "pricing.json";
    catalog_state: CatalogState = "catalog-state.json";
    catalog_page: CatalogPage = "catalog-page.json";
    phone: PhoneState = "phone.json";
    phone_codes: PhoneCodes = "phone-codes.json";
    backup: BackupState = "backup.json";
    updates: UpdateState = "updates.json";
    notify: NotifyState = "notify.json";
}

/// 版本为应用自己的，不随演示数据固定
pub fn app_info() -> AppInfo {
    AppInfo { version: env!("CARGO_PKG_VERSION").into(), ..load(include_str!("../../fixtures/demo/app.json"), true) }
}

pub fn sessions() -> SessionsState {
    let mut state: SessionsState = load(include_str!("../../fixtures/demo/sessions.json"), true);
    state.sessions.iter_mut().for_each(|session| session.raw_name = session.name.clone());
    state
}

static REPORTS: LazyLock<Vec<Value>> = LazyLock::new(|| serde_json::from_str(include_str!("../../fixtures/demo/reports.json")).expect("reports.json"));
static REQUESTS: LazyLock<Vec<Value>> = LazyLock::new(|| serde_json::from_str(include_str!("../../fixtures/demo/requests.json")).expect("requests.json"));

/// 没有完全相符的，依次放宽范围、工具与会话；指标总是相符
pub fn report(query: &UsageQuery) -> UsageReport {
    let wanted = serde_json::to_value(query).unwrap_or_default();
    let score = |report: &&Value| {
        let given = &report["query"];
        ["metric", "session", "app", "range"].iter().zip([8, 4, 2, 1]).filter(|(key, _)| given[**key] == wanted[**key]).map(|(_, weight)| weight).sum::<u32>()
    };
    let found = REPORTS.iter().max_by_key(score).cloned().unwrap_or_default();
    let mut report: UsageReport = serde_json::from_value(adjust(found, shift(false), i18n::current() == Language::English)).expect("演示数据与类型不符"); // 不译
    report.query = query.clone();
    report
}

pub fn requests(page: u32, page_size: u32) -> RequestPage {
    let rows = REQUESTS.iter().skip(page as usize * page_size as usize).take(page_size as usize).cloned().collect::<Vec<_>>();
    let rows = serde_json::from_value(adjust(Value::Array(rows), shift(true), i18n::current() == Language::English)).expect("演示数据与类型不符"); // 不译
    RequestPage { rows, total: REQUESTS.len() as u64, page, page_size }
}

#[cfg(test)]
mod tests;
