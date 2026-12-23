//! 读取设置：以默认值为底逐项覆盖，一项无法识别时只丢弃该项，因此可以安全地读入旧版本、另一系统或手工修改过的文件。
//! 与 macOS 版的 `AppSettings.merge`、`UsageSettings.init(from:)` 相同。

use super::{defaults, usage_defaults, FONTS};
use crate::contract::*;
use crate::themes::{colors, standard};
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};
use std::hash::Hash;
use std::ops::RangeInclusive;

/// 顶层不是对象时为 `None`
pub fn merge(given: &Value) -> Option<AppSettings> {
    let mut given = plain(given.clone());
    let sections = given.as_object_mut()?;
    // 早先的版本以“文字大小”统一缩放，面板默认宽度也较窄
    if let Some(panel) = sections.get_mut("panel").and_then(Value::as_object_mut).filter(|panel| !panel.contains_key("fonts")) {
        let size = panel.get("textSize").and_then(Value::as_str).and_then(|size| FONTS.iter().find(|(name, _)| *name == size));
        if let Some((_, fonts)) = size {
            panel.insert("fonts".into(), json!(fonts));
            if panel.get("width") == Some(&json!(480)) {
                panel.insert("width".into(), json!(defaults().panel.width));
            }
        }
    }
    let mut current = serde_json::to_value(defaults()).ok()?;
    let mut result = defaults();
    for (section, entries) in sections.iter() {
        let Some(entries) = entries.as_object().filter(|_| current[section].is_object()) else { continue };
        for (key, value) in entries {
            // 列表逐个元素读取：一个元素无法识别时，其余的仍然保留
            let value = match (section.as_str(), key.as_str()) {
                ("appearance", "themes") => themes(value),
                ("menuBar", "items") => known::<MenuItem>(value),
                ("panel", "pages") => known::<PanelPage>(value),
                ("appearance", "icons") | ("menuBar", "symbols") => texts(value),
                // 降低优先级已取消，改为仅提醒
                ("watch", _) if value == "lowerPriority" => json!("notify"),
                _ => value.clone(),
            };
            let before = current[section].get(key).cloned();
            current[section][key] = value;
            match serde_json::from_value(current.clone()) {
                Ok(next) => result = next,
                Err(_) => match before {
                    Some(before) => current[section][key] = before,
                    None => { current[section].as_object_mut()?.shift_remove(key); }
                },
            }
        }
    }
    clamp(&mut result);
    Some(result)
}

/// 用量的设置各项互不影响，类型不符的采用默认值
pub fn merge_usage(given: &Value) -> Option<UsageSettings> {
    let given = plain(given.clone());
    let given = given.as_object()?;
    fn read<T: DeserializeOwned>(given: &Map<String, Value>, key: &str, value: &mut T) {
        if let Some(next) = given.get(key).and_then(|value| serde_json::from_value(value.clone()).ok()) {
            *value = next;
        }
    }
    let mut result = usage_defaults();
    read(given, "autoSync", &mut result.auto_sync);
    read(given, "refreshInterval", &mut result.refresh_interval);
    read(given, "backgroundMinutes", &mut result.background_minutes);
    read(given, "retainDays", &mut result.retain_days);
    read(given, "currency", &mut result.currency);
    read(given, "exchangeRates", &mut result.exchange_rates);
    read(given, "rateSource", &mut result.rate_source);
    read(given, "autoExchangeRates", &mut result.auto_exchange_rates);
    read(given, "rateFetchedAt", &mut result.rate_fetched_at);
    read(given, "rateProvider", &mut result.rate_provider);
    read(given, "todayItems", &mut result.today_items);
    read(given, "trendChart", &mut result.trend_chart);
    clamp_usage(&mut result);
    Some(result)
}

/// 将数值限制在合理范围内，并去除重复的项目
pub fn clamp(s: &mut AppSettings) {
    fn limit(value: &mut i32, range: RangeInclusive<i32>) {
        *value = (*value).clamp(*range.start(), *range.end());
    }
    limit(&mut s.appearance.tint, 0..=100);
    limit(&mut s.phone.port, 1024..=65534);
    limit(&mut s.phone.login_days, 1..=365);
    limit(&mut s.panel.width, 420..=1200);
    limit(&mut s.panel.maximum_height, 240..=1600);
    limit(&mut s.panel.fonts.body, 11..=26);
    limit(&mut s.panel.fonts.note, 10..=24);
    limit(&mut s.panel.fonts.figure, 13..=40);
    limit(&mut s.panel.refresh_seconds, 1..=60);
    limit(&mut s.sessions.quiet_minutes, 0..=1440);
    limit(&mut s.alerts.waiting_delay, 0..=600);
    limit(&mut s.alerts.repeat_minutes, 0..=1440);
    limit(&mut s.alerts.minimum_run_minutes, 0..=1440);
    limit(&mut s.alerts.quiet_from, 0..=1439);
    limit(&mut s.alerts.quiet_to, 0..=1439);
    limit(&mut s.watch.sample_seconds, 1..=300);
    limit(&mut s.watch.open_sample_seconds, 1..=60);
    limit(&mut s.watch.leak_growth_mb, 64..=1_048_576);
    limit(&mut s.watch.leak_growth_percent, 0..=1000);
    limit(&mut s.watch.leak_minutes, 1..=240);
    limit(&mut s.watch.leak_exhaust_minutes, 1..=1440);
    limit(&mut s.watch.leftover_minutes, 1..=1440);
    limit(&mut s.watch.leftover_mb, 16..=1_048_576);
    limit(&mut s.watch.total_limit_gb, 0..=2048);
    limit(&mut s.watch.session_limit_gb, 0..=2048);
    limit(&mut s.watch.critical_minimum_mb, 64..=1_048_576);
    limit(&mut s.watch.cpu_percent, 10..=100);
    limit(&mut s.watch.cpu_minutes, 1..=240);
    limit(&mut s.watch.gpu_percent, 10..=100);
    limit(&mut s.watch.gpu_minutes, 1..=240);
    limit(&mut s.watch.grace_seconds, 0..=300);
    limit(&mut s.watch.maximum_pauses, 0..=100);
    limit(&mut s.watch.maximum_terminations, 0..=100);
    limit(&mut s.watch.log_count, 10..=10_000);
    limit(&mut s.backups.keep, 1..=365);
    unique(&mut s.menu_bar.items);
    unique(&mut s.panel.pages);
    if s.panel.pages.is_empty() {
        s.panel.pages = vec![PanelPage::Sessions];
    }
}

/// 面板标题旁至多显示的今日用量
pub const TODAY_LIMIT: usize = 2;

pub fn clamp_usage(s: &mut UsageSettings) {
    s.refresh_interval = s.refresh_interval.clamp(5, 3600);
    s.background_minutes = s.background_minutes.clamp(1, 1440);
    s.retain_days = s.retain_days.clamp(1, 3650);
    s.today_items.truncate(TODAY_LIMIT);
}

/// 去除重复，保留先出现的
fn unique<T: Eq + Hash + Copy>(list: &mut Vec<T>) {
    let mut seen = std::collections::HashSet::new();
    list.retain(|item| seen.insert(*item));
}

/// 没有小数部分的数一律作为整数，超出 i32 的取其边界，此后再限制范围
fn plain(value: Value) -> Value {
    match value {
        Value::Number(number) => match number.as_f64() {
            Some(real) if real.fract() == 0.0 && real.abs() < 1e15 => json!(if real.abs() > f64::from(i32::MAX) { real.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i64 } else { real as i64 }),
            _ => Value::Number(number),
        },
        Value::Array(list) => Value::Array(list.into_iter().map(plain).collect()),
        Value::Object(map) => Value::Object(map.into_iter().map(|(key, value)| (key, plain(value))).collect()),
        other => other,
    }
}

/// 略去不认识的元素
fn known<T: DeserializeOwned>(given: &Value) -> Value {
    match given {
        Value::Array(list) => list.iter().filter(|item| serde_json::from_value::<T>((*item).clone()).is_ok()).cloned().collect(),
        other => other.clone(),
    }
}

/// 略去不是文字的值
fn texts(given: &Value) -> Value {
    match given {
        Value::Object(map) => Value::Object(map.iter().filter(|(_, value)| value.is_string()).map(|(key, value)| (key.clone(), value.clone())).collect()),
        other => other.clone(),
    }
}

/// 缺少或无法识别的颜色取自默认主题，没有编号或名称的略去
fn themes(given: &Value) -> Value {
    let Some(list) = given.as_array() else { return given.clone() };
    let base = json!(standard());
    let whole = |theme: &Value| {
        let theme = theme.as_object()?;
        let (id, name) = (theme.get("id")?.as_str()?, theme.get("name")?.as_str()?);
        let side = |side: &str| {
            let mut colors = base[side].clone();
            for (slot, color) in theme.get(side).and_then(Value::as_object).into_iter().flatten() {
                if color.as_str().is_some_and(|color| colors::components(color).is_some()) {
                    colors[slot] = color.clone();
                }
            }
            colors
        };
        let corner = theme.get("corner").filter(|corner| corner.is_i64()).unwrap_or(&base["corner"]);
        Some(json!({ "id": id, "name": name, "light": side("light"), "dark": side("dark"), "corner": corner }))
    };
    list.iter().filter_map(whole).collect()
}
