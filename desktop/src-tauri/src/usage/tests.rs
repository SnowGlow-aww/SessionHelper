//! 移植自原版的 `tests/buckets.swift` 与 `tests/usage/main.swift`（后者的用例取自 cc-switch 的 tests/ 与 exchange_rates.rs），另以演示数据与原版逐项核对。
//! 操作与定时的测试在 `store/tests.rs`。

use super::buckets::{self, Bar, Calendar};
use super::catalog::{self, Model, Selection};
use super::cc_switch::Options;
use super::client::{Client, ModelStats, Price, Slice, SyncConfig, Timings};
use super::demo::Demo;
use super::*;
use crate::contract::*;
use crate::i18n;
use crate::settings::usage_defaults;
use chrono::{FixedOffset, TimeZone, Weekday};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

fn bytes(value: Value) -> Vec<u8> {
    value.to_string().into_bytes()
}

fn dollars() -> Money {
    format::money(&usage_defaults())
}

/// 逐处比较，把不同之处加入 found。数值至多相差两个最低位：serde_json 读入小数时不保证最末一位
pub fn differences(at: &str, a: &Value, b: &Value, found: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            keys.into_iter().for_each(|key| differences(&format!("{at}.{key}"), a.get(key).unwrap_or(&Value::Null), b.get(key).unwrap_or(&Value::Null), found));
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a.iter().zip(b).enumerate().for_each(|(index, (a, b))| differences(&format!("{at}[{index}]"), a, b, found)),
        (Value::Number(a), Value::Number(b)) if { let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap()); (a - b).abs() <= a.abs() * 4e-16 } => {}
        _ if a == b => {}
        _ => found.push(format!("{at}: {a} ≠ {b}")),
    }
}

// ───────────── 与原版的演示数据核对 ─────────────

/// 原版以同样的虚构数据得出的全部报告：16 种范围、工具与会话，各 7 种指标，中英文各一遍
#[test]
fn reports_equal_the_original() {
    let clock: Value = serde_json::from_str(include_str!("../../../fixtures/demo/clock.json")).unwrap();
    let words: Map<String, Value> = serde_json::from_str(include_str!("../../../fixtures/demo/en.json")).unwrap();
    let reports: Vec<Value> = serde_json::from_str(include_str!("../../../fixtures/demo/reports.json")).unwrap();
    let offset = clock["offset"].as_i64().unwrap() / 1000;
    let calendar = Calendar { zone: FixedOffset::east_opt(offset as i32).unwrap(), first_weekday: Weekday::Mon };
    fn translate(value: &Value, words: &Map<String, Value>) -> Value {
        match value {
            Value::Object(map) => map.iter().map(|(key, value)| (key.clone(), translate(value, words))).collect::<Map<_, _>>().into(),
            Value::Array(list) => list.iter().map(|value| translate(value, words)).collect(),
            Value::String(text) => words.get(text).unwrap_or(value).clone(),
            other => other.clone(),
        }
    }
    assert_eq!(reports.len(), 16 * 7);
    for language in [Language::Chinese, Language::English] {
        i18n::with(language, || {
            let mut known: Option<(UsageQuery, model::Data)> = None;
            for expected in &reports {
                let query: UsageQuery = serde_json::from_value(expected["query"].clone()).unwrap();
                // 更换指标时不再查询
                let scope = UsageQuery { metric: UsageMetric::Tokens, ..query.clone() };
                if known.as_ref().is_none_or(|(last, _)| *last != scope) {
                    let now = expected["end"].as_i64().unwrap();
                    let client = Client(Arc::new(Demo::new(calendar, now, offset)));
                    known = Some((scope, model::load(&client, &query, now, &calendar, |_| demo::names()).unwrap()));
                }
                let data = &known.as_ref().unwrap().1;
                let report = serde_json::to_value(model::report(data, &query, &dollars(), 1, &calendar)).unwrap();
                assert_eq!(report["logged"], report["totals"]["requests"], "请求明细的条数与请求数一致");
                let expected = if language == Language::English { translate(expected, &words) } else { expected.clone() };
                let mut found = vec![];
                differences("", &report, &expected, &mut found);
                // 按周合并的等待时间由各天的中位数加权得出，原版合并的次序不固定，因此可能相差数毫秒
                if report["unit"] == "week" && matches!(query.metric, UsageMetric::FirstToken | UsageMetric::Duration) {
                    let close = |bar: usize| (report["bars"][bar]["ratio"].as_f64().unwrap() - expected["bars"][bar]["ratio"].as_f64().unwrap()).abs() < 0.007;
                    found.retain(|line| !(line.starts_with(".bars[") && line.contains("].ratio:") && line[6..].split(']').next().and_then(|bar| bar.parse().ok()).is_some_and(close)));
                }
                assert!(found.is_empty(), "{query:?}: {} 处不同\n{}", found.len(), found.iter().take(20).cloned().collect::<Vec<_>>().join("\n"));
            }
        });
    }
}

// ───────────── 图表的分段与刻度 ─────────────

fn singapore() -> Calendar<FixedOffset> {
    Calendar { zone: FixedOffset::east_opt(8 * 3600).unwrap(), first_weekday: Weekday::Mon }
}

fn at(year: i32, month: u32, day: u32, hour: u32) -> i64 {
    singapore().zone.with_ymd_and_hms(year, month, day, hour, 0, 0).unwrap().timestamp()
}

fn slice(bucket: &str, model: &str, cost: f64) -> Slice {
    Slice {
        bucket: bucket.into(),
        app_type: "claude".into(),
        model: model.into(),
        reasoning_effort: None,
        request_count: 1,
        total_tokens: 10,
        fresh_input_tokens: 1,
        output_tokens: 1,
        cache_read_tokens: 8,
        cache_creation_tokens: 0,
        total_cost: cost,
    }
}

fn bars(slices: &[Slice], start: i64, end: i64) -> Vec<Bar> {
    buckets::make(&singapore(), slices, &["a".into(), "其他".into()], UsageMetric::Cost, (start, end), []).0
}

#[test]
fn buckets_follow_the_calendar() {
    let day = bars(&[slice("2026-12-22T09", "a", 2.0), slice("2026-12-22T09", "b", 1.0)], at(2026, 12, 22, 0), at(2026, 12, 22, 12));
    assert_eq!((day.len(), &day[9].values, day[8].total()), (13, &vec![2.0, 1.0], 0.0), "一天以内按小时，空的小时同样列出；未单独着色的模型合为其他");
    assert_eq!((day[9].ratio(UsageMetric::HitRate), day[8].ratio(UsageMetric::HitRate), day[9].label.as_str()), (Some(16.0 / 18.0), None, "09:00"), "命中率由该时段合计得出；没有输入的时段为空");
    let week = bars(&[slice("2026-12-16", "a", 1.0), slice("2026-12-22", "a", 3.0)], at(2026, 12, 16, 0), at(2026, 12, 22, 12));
    assert_eq!((week.len(), week[0].total(), week[6].total(), week[6].label.as_str()), (7, 1.0, 3.0, "今天"), "一周按天");
    let half = bars(&[slice("2026-06-01", "a", 1.0), slice("2026-12-22", "a", 3.0)], 0, at(2026, 12, 22, 12));
    assert_eq!((half.len(), half[0].total(), half[29].total()), (30, 1.0, 3.0), "全部从最早的记录算起，半年按周");
    let years = bars(&[slice("2024-01-15", "a", 1.0), slice("2026-12-22", "a", 3.0)], 0, at(2026, 12, 22, 12));
    assert_eq!((years.len(), years[0].title.as_str()), (36, "2024 年 1 月"), "更长按月");
    assert!(bars(&[], 0, 10).is_empty(), "没有用量时没有柱");
    assert_eq!(singapore().label(at(2026, 12, 22, 0), BarUnit::Day, 0).1, "12 月 22 日 周二");
    i18n::with(Language::English, || {
        let one = |slices: &[Slice], start| bars(slices, start, at(2026, 12, 22, 12));
        let (week, hours) = (one(&[slice("2026-12-16", "a", 1.0)], at(2026, 12, 16, 0)), one(&[slice("2026-12-22T09", "a", 2.0)], at(2026, 12, 22, 0)));
        let (half, years) = (one(&[slice("2026-06-01", "a", 1.0)], 0), one(&[slice("2024-01-15", "a", 1.0)], 0));
        let titles = [&week[0].title, &week[6].label, &hours[9].title, &half[0].title, &years[0].label, &years[0].title];
        assert_eq!(titles, ["Wed, Dec 16", "Today", "Dec 22, 09:00", "Week of Jun 1", "Jan", "Jan 2024"]);
    });
}

/// 范围极长或段数过多时不至于没有止境
#[test]
fn buckets_are_limited() {
    let ages = bars(&[slice("1900-01-01", "a", 1.0)], 1, at(2199, 1, 1, 0));
    assert_eq!(ages.len(), 1000);
    assert!(bars(&[slice("2026-12-22", "a", 1.0)], at(2026, 12, 23, 0), at(2026, 12, 22, 0)).is_empty(), "起止颠倒");
    assert!(bars(&[slice("not a date", "a", 1.0), slice("2026-13-40", "a", 1.0)], 0, 10).is_empty());
}

/// 夏令时：开始的一天只有 23 小时，结束的一天有 25 小时；零点可能不存在
#[test]
fn buckets_cross_daylight_saving() {
    /// 一年中只调整一次的时区：`at` 之前与之后各为一个时差
    #[derive(Clone, Copy, Debug)]
    struct Zone { at: i64, before: i32, after: i32 }
    impl TimeZone for Zone {
        type Offset = FixedOffset;
        fn from_offset(_: &FixedOffset) -> Self { unreachable!() }
        fn offset_from_local_date(&self, date: &chrono::NaiveDate) -> chrono::MappedLocalTime<FixedOffset> { self.offset_from_local_datetime(&date.and_time(Default::default())) }
        fn offset_from_local_datetime(&self, local: &chrono::NaiveDateTime) -> chrono::MappedLocalTime<FixedOffset> {
            let offset = |seconds: i32| FixedOffset::east_opt(seconds).unwrap();
            let time = |seconds: i32| local.and_utc().timestamp() - i64::from(seconds);
            match (time(self.before) < self.at, time(self.after) >= self.at) {
                (true, true) => chrono::MappedLocalTime::Ambiguous(offset(self.before), offset(self.after)),
                (true, false) => chrono::MappedLocalTime::Single(offset(self.before)),
                (false, true) => chrono::MappedLocalTime::Single(offset(self.after)),
                (false, false) => chrono::MappedLocalTime::None,
            }
        }
        fn offset_from_utc_date(&self, date: &chrono::NaiveDate) -> FixedOffset { self.offset_from_utc_datetime(&date.and_time(Default::default())) }
        fn offset_from_utc_datetime(&self, utc: &chrono::NaiveDateTime) -> FixedOffset { FixedOffset::east_opt(if utc.and_utc().timestamp() < self.at { self.before } else { self.after }).unwrap() }
    }
    let make = |zone: Zone, slices: &[Slice], start, end| buckets::make(&Calendar { zone, first_weekday: Weekday::Sun }, slices, &["a".into()], UsageMetric::Cost, (start, end), []).0;
    let utc = |text: &str| chrono::DateTime::parse_from_rfc3339(text).unwrap().timestamp();

    // 纽约 2026-03-08 02:00 拨快一小时：没有两点
    let spring = Zone { at: utc("2026-03-08T07:00:00Z"), before: -5 * 3600, after: -4 * 3600 };
    let hours = make(spring, &[slice("2026-03-08T01", "a", 1.0), slice("2026-03-08T03", "a", 2.0)], utc("2026-03-08T05:00:00Z"), utc("2026-03-09T03:00:00Z"));
    assert_eq!((hours.len(), hours[1].total(), hours[2].total(), hours[2].label.as_str()), (23, 1.0, 2.0, "03:00"));
    let days = make(spring, &[slice("2026-03-07", "a", 1.0), slice("2026-03-08", "a", 2.0), slice("2026-03-09", "a", 3.0)], utc("2026-03-07T05:00:00Z"), utc("2026-03-10T05:00:00Z"));
    assert_eq!(days.iter().map(Bar::total).collect::<Vec<_>>(), [1.0, 2.0, 3.0, 0.0]);
    // 2026-11-01 02:00 拨回：一点出现两次，其用量记在前一个
    let autumn = Zone { at: utc("2026-11-01T06:00:00Z"), before: -4 * 3600, after: -5 * 3600 };
    let hours = make(autumn, &[slice("2026-11-01T01", "a", 1.0), slice("2026-11-01T02", "a", 2.0)], utc("2026-11-01T04:00:00Z"), utc("2026-11-02T04:00:00Z"));
    assert_eq!((hours.len(), hours[1].total(), hours[2].total(), hours[3].total()), (25, 1.0, 0.0, 2.0));
    assert_eq!((hours[1].label.as_str(), hours[2].label.as_str()), ("01:00", "01:00"));
    // 零点拨快的地方，当天从一点开始
    let midnight = Zone { at: utc("2026-10-04T03:00:00Z"), before: -3 * 3600, after: -2 * 3600 };
    let calendar = Calendar { zone: midnight, first_weekday: Weekday::Sun };
    assert_eq!(calendar.midnight(utc("2026-10-04T12:00:00Z"), 0), utc("2026-10-04T03:00:00Z"));
    assert_eq!(calendar.midnight(utc("2026-10-05T12:00:00Z"), 1), utc("2026-10-04T03:00:00Z"));
}

#[test]
fn ticks_and_texts() {
    let values = |metric, given: &[Option<f64>]| axis::ticks(metric, given, &dollars()).into_iter().map(|tick| tick.value).collect::<Vec<_>>();
    assert_eq!(values(UsageMetric::Tokens, &[Some(374_137_612.0), Some(520_000_000.0)]), [0.0, 300_000_000.0, 600_000_000.0], "刻度取整数");
    assert_eq!(values(UsageMetric::HitRate, &[Some(0.955), None, Some(0.98)]), [0.9, 0.95, 1.0], "命中率从最低值之下开始");
    assert_eq!(values(UsageMetric::Cost, &[None, Some(0.0)]), [0.0], "没有数据时只有零");
    let labels = |metric, given: &[f64]| axis::ticks(metric, &given.iter().map(|value| Some(*value)).collect::<Vec<_>>(), &dollars()).into_iter().map(|tick| tick.label).collect::<Vec<_>>();
    assert_eq!(labels(UsageMetric::Tokens, &[600_000_000.0]), ["0", "300M", "600M"]);
    assert_eq!(labels(UsageMetric::Tokens, &[3e9]), ["0", "1.5B", "3B"]);
    assert_eq!(labels(UsageMetric::Requests, &[20_000.0]), ["0", "10K", "20K"]);
    assert_eq!(labels(UsageMetric::Cost, &[30_000.0]), ["$0", "$15K", "$30K"]);
    assert_eq!(labels(UsageMetric::Duration, &[120.0]), ["0 秒", "1 分", "2 分"]);
    assert_eq!(i18n::with(Language::English, || labels(UsageMetric::Duration, &[120.0])), ["0 s", "1 min", "2 min"]);
    let text = |metric, value| format::metric(metric, value, &dollars());
    assert_eq!([text(UsageMetric::Speed, 62.4), text(UsageMetric::FirstToken, 1.94), text(UsageMetric::Duration, 125.0)], ["62 tok/s", "1.9 秒", "2 分 5 秒"]);
    assert_eq!(i18n::with(Language::English, || [text(UsageMetric::FirstToken, 1.94), text(UsageMetric::Duration, 125.0)]), ["1.9 s", "2 min 5 s"]);
}

#[test]
fn merged_waits_are_weighted() {
    let timing = |day: &str, output, ms, first: Option<u64>, samples| Timings {
        level: "bucket".into(),
        key: vec![day.into()],
        speed_output_tokens: output,
        speed_duration_ms: ms,
        first_token_ms: first,
        first_token_samples: first.map_or(0, |_| samples),
        duration_ms: Some(10_000),
        duration_samples: samples,
        estimated: true,
    };
    let all = [timing("2026-10-05", 1000, 20_000, Some(1000), 1), timing("2026-10-07", 3000, 20_000, Some(3000), 3)];
    let slices = [slice("2026-10-05", "a", 1.0), slice("2026-12-22", "a", 1.0)];
    let (bars, unit) = buckets::make(&singapore(), &slices, &["a".into()], UsageMetric::Speed, (at(2026, 10, 5, 0), at(2026, 12, 22, 12)), &all);
    assert_eq!(unit, BarUnit::Week);
    assert_eq!([UsageMetric::Speed, UsageMetric::FirstToken, UsageMetric::Duration].map(|metric| bars[0].ratio(metric)), [Some(100.0), Some(2.5), Some(10.0)], "速度由总量得出，等待时间按次数加权");
    assert_eq!(bars[1].ratio(UsageMetric::Speed), None);
}

#[test]
fn ranges() {
    let (calendar, now) = (singapore(), at(2026, 12, 22, 12));
    let resolve = |range: &UsageRange| model::resolve(range, now * 1000 + 999, &calendar);
    let (start, end) = resolve(&UsageRange::Week);
    assert_eq!((start, end), (at(2026, 12, 16, 0), now));
    assert_eq!(model::previous(&UsageRange::Week, start, end), Some((at(2026, 12, 9, 0), at(2026, 12, 15, 12))), "与上一个 7 天的同一时刻相比");
    assert_eq!(resolve(&UsageRange::Today), (at(2026, 12, 22, 0), now));
    assert_eq!(resolve(&UsageRange::Day), (now - 86_400, now));
    assert_eq!((resolve(&UsageRange::TwoWeeks).0, resolve(&UsageRange::Month).0, resolve(&UsageRange::All).0), (at(2026, 12, 9, 0), at(2026, 11, 23, 0), 0));
    let custom = UsageRange::Custom { from: at(2026, 12, 1, 0) * 1000, to: Some(at(2026, 12, 3, 0) * 1000) };
    assert_eq!(resolve(&custom), (at(2026, 12, 1, 0), at(2026, 12, 3, 0)));
    assert_eq!(model::previous(&custom, at(2026, 12, 1, 0), at(2026, 12, 3, 0)), Some((at(2026, 11, 29, 0), at(2026, 12, 1, 0) - 1)));
    assert_eq!(resolve(&UsageRange::Custom { from: 5000, to: None }), (5, now), "没有结束时间的截至现在");
    assert_eq!(model::previous(&UsageRange::All, 0, 1), None);
}

// ───────────── 汇率 ─────────────

fn rate_map(pairs: &[(&str, f64)]) -> BTreeMap<String, f64> {
    pairs.iter().map(|(code, rate)| (code.to_string(), *rate)).collect()
}

#[test]
fn rates_are_parsed() {
    let found = rates::open_er_api(br#"{"result":"success","rates":{"USD":1,"CNY":6.67,"EUR":0.89,"JPY":158.1,"TWD":32.4,"TRY":49.6,"KRW":1398.5,"THB":33.5,"GBP":0.74}}"#).unwrap();
    assert_eq!((found.len(), found["THB"], found["CNY"], found.get("GBP"), found.get("USD")), (7, 33.5, 6.67, None, None), "仅保留界面提供的币种");
    for bad in [r#"{"result":"error","rates":{"CNY":6.67}}"#, r#"{"result":"success","rates":{"GBP":0.74}}"#, r#"{"result":"success","rates":{"CNY":true}}"#, "not json"] {
        assert_eq!(rates::open_er_api(bad.as_bytes()), None, "{bad}");
    }
    let found = rates::float_rates(br#"{"cny":{"code":"CNY","rate":"6.67"},"twd":{"rate":"32.5"},"jpy":{"rate":158.1},"krw":{"rate":"1398.5"},"try":{"rate":"0"},"eur":{"rate":"oops"}}"#);
    assert_eq!(found, Some(rate_map(&[("CNY", 6.67), ("TWD", 32.5), ("JPY", 158.1), ("KRW", 1398.5)])));
    assert_eq!(rates::float_rates(b"[]"), None);
}

#[test]
fn rates_fall_back_to_the_other_source() {
    let get: web::Fetch = Arc::new(|url| if url.contains("open.er-api.com") { Err("HTTP 503".into()) } else { Ok(br#"{"cny":{"rate":"6.9"}}"#.to_vec()) });
    assert_eq!(rates::fetch(&get, || 5000), Ok(rates::Rates { at: 5000, provider: "floatrates.com".into(), rates: rate_map(&[("CNY", 6.9)]) }));
    let none: web::Fetch = Arc::new(|_| Ok(b"x".to_vec()));
    assert_eq!(rates::fetch(&none, || 0), Err("获取汇率失败（open.er-api.com：返回的内容无法解析；floatrates.com：返回的内容无法解析）".into()));
}

#[test]
fn rates_are_due_only_when_used() {
    let (now, mut settings) = (1_790_000_000_000, usage_defaults());
    settings.rate_source = RateSource::Auto;
    assert!(!rates::is_due(&settings, now), "按美元显示时不联网");
    settings.currency = Currency::Cny;
    assert!(rates::is_due(&settings, now), "从未获取");
    let found = rates::Rates { at: now, provider: "open.er-api.com".into(), rates: rate_map(&[("CNY", 6.6)]) };
    found.apply(&mut settings);
    assert_eq!((settings.rate_at(), settings.rate(Currency::Cny), settings.rate_provider.as_deref()), (Some(now), 6.6, Some("open.er-api.com")));
    assert!(!rates::is_due(&settings, now + 11 * 3_600_000) && rates::is_due(&settings, now + 12 * 3_600_000), "超过半天");
    settings.rate_source = RateSource::Manual;
    assert!(!rates::is_due(&settings, now + 86_400_000), "手动模式");
    assert_eq!([6.8, 158.0, 0.000123, 1325.0].map(rates::text), ["6.8", "158", "0.000123", "1325"]);
}

// ───────────── 目录 ─────────────

fn dev(value: Value) -> Vec<Model> {
    catalog::models_dev(&bytes(value)).unwrap()
}

fn info(models: Value, vendors: Value) -> Vec<Model> {
    catalog::model_info(&bytes(json!({ "data": models })), Some(&bytes(json!({ "data": vendors })))).unwrap()
}

fn sync_config(selected: &[&str], excluded: &[&str]) -> SyncConfig {
    let texts = |list: &[&str]| list.iter().map(|text| text.to_string()).collect();
    SyncConfig {
        source: CatalogSource::ModelsDev,
        auto_sync_enabled: true,
        include_common_models: true,
        selected_model_keys: texts(selected),
        excluded_common_model_keys: texts(excluded),
        last_sync_at: None,
        last_sync_error: None,
    }
}

fn keys(models: &[Model]) -> Vec<&str> {
    models.iter().map(|model| model.key.as_str()).collect()
}

fn chosen<'a>(models: &'a [Model], selected: &[&str], excluded: &[&str], source: CatalogSource) -> Vec<&'a str> {
    catalog::chosen(models, &sync_config(selected, excluded), source).into_iter().map(|model| model.key.as_str()).collect()
}

fn common(models: &[Model], source: CatalogSource) -> BTreeSet<&str> {
    catalog::common(models, source).into_iter().map(|model| model.key.as_str()).collect()
}

use CatalogSource::{ModelInfoDev, ModelsDev};

#[test]
fn ids_and_prices_are_normalized() {
    for (raw, want) in [
        ("claude-opus-4-5", "claude-opus-4-5"), ("z-ai/glm-4.7", "glm-4.7"), ("clarifai/main/models/mm-poly-8b", "mm-poly-8b"), ("MiniMaxAI/MiniMax-M2.1", "minimax-m2.1"),
        ("claude-sonnet-4-thinking:8192", "claude-sonnet-4-thinking"), ("claude-sonnet-4@20250514", "claude-sonnet-4-20250514"), ("claude-sonnet-4-5[1m]", "claude-sonnet-4-5"),
        ("Vendor/Claude-Sonnet-4@2025:free", "claude-sonnet-4-2025"), ("", ""), ("a/", ""), (":x", ""),
    ] {
        assert_eq!(catalog::normalized(raw), want, "{raw}");
    }
    for (value, want) in [
        (5.0, "5"), (25.0, "25"), (0.5, "0.5"), (6.25, "6.25"), (1.0395, "1.0395"), (0.000001, "0.000001"), (0.0000004, "0"), (0.0, "0"), (-1.0, "0"), (f64::NAN, "0"), (f64::INFINITY, "0"),
        (1e-8, "0"), (1e21, "0"), (0.000123, "0.000123"), (123456.789, "123456.789"),
    ] {
        assert_eq!(catalog::price(value), want, "{value}");
    }
}

/// 次序由原版在同样的名称上得出
#[test]
fn names_are_ordered_as_in_the_original() {
    let order = [
        "", " a", "_x", "-x", ",x", ";x", ":x", "!x", "?x", ".x", "'x", "\"x", "(x", "[x", "{x", "@x", "*x", "/x", "\\x", "&x", "#x", "%x", "`x", "^x", "+x", "<x", "=x", ">x", "|x", "~x", "$x", "10x", "1x", "302.AI", "9x",
        "a", "A", "ab", "aB", "Ab", "AB", "b", "B", "Claude 3 Haiku", "Claude 3.5 Sonnet", "Claude Opus 4", "Claude Opus 4.5", "claude-opus-4-5", "deepseek", "DeepSeek", "DeepSeek V3", "DeepSeek: V3", "GLM-4.6", "GLM-4.6 Air",
        "GLM-4.6V", "GPT 5", "gpt-5", "GPT-5", "GPT-5 mini", "GPT-5-mini", "GPT-5.1", "Kimi K2", "Kimi K2 Thinking", "Llama 3.1 70B", "Llama 3.1 8B", "Llama-3.1", "MiniMax M2", "O1", "o3", "Open-AI", "openai", "OpenAI",
        "qwen3", "Qwen3", "Qwen3 (30B)", "Qwen3 30B", "Qwen3_30B", "Qwen3/30B", "Qwen3+", "relay", "v0", "V0", "Vercel", "xAI", "Z.AI", "ZAI", "Zhipu AI", "モデル", "通义",
    ];
    let mut sorted = order.to_vec();
    sorted.reverse();
    sorted.sort_by(|a, b| catalog::by_name(a, b));
    let wrong: Vec<_> = sorted.iter().zip(order).filter(|(a, b)| **a != *b).collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn unpublished_prices_are_kept() {
    let qwen = |read: Value| info(json!([{ "id": "qwen4-max", "owned_by": "alibaba", "prices": [{ "currency": "USD", "unit": "1M_tokens", "input": 1.413, "output": 4.24, "cache_read": read, "cache_write": null }] }]), json!([]));
    let current = [price("qwen4-max", "Qwen4 Max", ["1.50", "4.50", "0.075", "1.875"])];
    assert_eq!(catalog::prices(&qwen(Value::Null), &current), [price("qwen4-max", "qwen4-max", ["1.413", "4.24", "0.075", "1.875"])], "沿用已有的缓存价格");
    assert_eq!(catalog::prices(&qwen(0.into()), &current)[0].cache_read_cost_per_million, "0", "目录写明免费");
    assert_eq!(catalog::prices(&qwen(Value::Null), &[])[0].cache_read_cost_per_million, "0", "没有已有价格");
}

fn price(id: &str, name: &str, [input, output, read, write]: [&str; 4]) -> Price {
    Price { model_id: id.into(), display_name: name.into(), input_cost_per_million: input.into(), output_cost_per_million: output.into(), cache_read_cost_per_million: read.into(), cache_creation_cost_per_million: write.into() }
}

#[test]
fn models_dev_is_parsed() {
    let flat = dev(json!({
        "acme": { "name": "Acme AI", "models": {
            "old-model": { "name": "Old Model", "release_date": "2024-01-01", "cost": { "input": 1, "output": 2 } },
            "new-model": { "name": "New Model", "release_date": "2025-06-01", "cost": { "input": 3, "output": 6, "cache_read": 0.3, "cache_write": 3.75 } },
            "free-model": { "name": "No Cost Model" },
        } },
        "bare": { "models": { "Vendor/Some-Model:free": { "release_date": "2025-01", "cost": { "input": 0.1 } } } },
        "odd": 3,
    }));
    assert_eq!(keys(&flat), ["acme/new-model", "bare/Vendor/Some-Model:free", "acme/old-model"], "按发布日期排列");
    assert_eq!((flat[0].cache_read, flat[0].cache_write), (Some(0.3), Some(3.75)));
    assert_eq!((flat[1].provider_name.as_str(), flat[1].normalized.as_str(), flat[1].output, flat[1].cache_read), ("bare", "some-model", 0.0, Some(0.0)), "缺少的价格补 0");
    let cost = json!({ "input": 1, "output": 2 });
    let textual = dev(json!({ "acme": { "models": {
        "multimodal-chat": { "name": "Multimodal Chat", "modalities": { "input": ["text", "image", "audio", "video"], "output": ["text"] }, "cost": cost },
        "legacy-chat": { "status": "deprecated", "modalities": { "output": ["text"] }, "cost": cost },
        "speech-model": { "modalities": { "output": ["audio"] }, "cost": cost },
        "mixed-output-model": { "modalities": { "output": ["text", "audio"] }, "cost": cost },
        "movie-generator": { "modalities": { "output": ["video"] }, "cost": cost },
        "fallback-video-model": { "cost": cost },
    } } }));
    assert_eq!(keys(&textual), ["acme/multimodal-chat"], "去掉已弃用与非文本输出的模型");
    assert_eq!(catalog::models_dev(b"<html>"), None);
}

#[test]
fn model_info_is_parsed() {
    let usd = json!({ "currency": "USD", "unit": "1M_tokens", "input": 1, "output": 2 });
    let found = info(json!([
        { "id": "gpt-5", "owned_by": "openai", "name": "GPT-5", "api": { "types": ["chat", "responses"] }, "modalities": { "output": ["text"] }, "info": { "status": "active", "release_date": "2026-08-01" },
          "prices": [{ "currency": "USD", "unit": "1M_tokens", "input": 1.25, "output": 10, "cache_read": 0.125, "cache_write": null }] },
        { "id": "glm-5", "owned_by": "zhipu", "name": "GLM-5", "api": { "types": ["chat"] }, "info": { "status": "active", "release_date": "2026-02-12" },
          "prices": [{ "currency": "CNY", "unit": "1M_tokens", "input": 4, "output": 18 }, { "currency": "USD", "unit": "1M_tokens", "input": 1, "output": 3.2, "cache_read": 0.2 }] },
        { "id": "cny-only-model", "owned_by": "zhipu", "prices": [{ "currency": "CNY", "unit": "1M_tokens", "input": 2, "output": 6 }] },
        { "id": "retired-model", "owned_by": "openai", "info": { "status": "retired" }, "prices": [usd] },
        { "id": "glm-ocr", "owned_by": "zhipu", "api": { "types": ["ocr"] }, "prices": [usd] },
        { "id": "per-request-model", "owned_by": "google", "prices": [{ "currency": "USD", "unit": "request", "input": 0.1 }] },
        { "id": "score-output-model", "owned_by": "google", "modalities": { "output": ["text", "score"] }, "prices": [usd] },
        "odd",
    ]), json!([{ "id": "openai", "name": "OpenAI" }, { "id": "zhipu", "name": "Zhipu AI" }]));
    assert_eq!(keys(&found), ["modelinfo:openai/gpt-5", "modelinfo:zhipu/glm-5"]);
    assert_eq!((found[0].provider_name.as_str(), found[0].cache_read, found[0].cache_write), ("OpenAI", Some(0.125), None), "未公布的为空");
    assert_eq!((found[1].provider_name.as_str(), found[1].output), ("Zhipu AI", 3.2));
    let vendors: Vec<Value> = [("longcat-2.0", "meituan"), ("kimi-k3", "moonshot"), ("minimax-m4", "minimax"), ("glm-5.4", "zhipu")].iter().map(|(id, owner)| json!({ "id": id, "owned_by": owner, "prices": [usd] })).collect();
    let vendors = info(vendors.into(), json!([]));
    assert_eq!(common(&vendors, ModelInfoDev), BTreeSet::from(["modelinfo:meituan/longcat-2.0", "modelinfo:moonshot/kimi-k3", "modelinfo:minimax/minimax-m4", "modelinfo:zhipu/glm-5.4"]));
    assert!(common(&vendors, ModelsDev).is_empty(), "两个目录的供应商编号不混用");
    assert_eq!(catalog::model_info(br#"{"error":"x"}"#, None), None, "缺少 data 数组");
}

#[test]
fn common_models() {
    let cost = json!({ "input": 1, "output": 2 });
    let mut openai = Map::from_iter([("gpt-image-1".to_string(), json!({ "release_date": "2026-01-01", "cost": cost }))]);
    for v in 1..=7 {
        openai.insert(format!("gpt-{v}"), json!({ "name": format!("GPT {v}"), "release_date": format!("2025-0{v}-01"), "cost": { "input": v, "output": v * 2 } }));
    }
    let families = dev(json!({
        "openai": { "models": openai }, "aggregator": { "models": { "gpt-7": { "release_date": "2026-02-01", "cost": cost } } }, "anthropic": { "models": { "claude-sonnet-5": { "cost": cost } } },
        "deepseek": { "models": { "deepseek-chat": { "cost": cost } } }, "xiaomi": { "models": { "mimo-v2.5": { "cost": cost }, "mimo-v2.5-tts": { "cost": cost } } }, "longcat": { "models": { "LongCat-2.0": { "cost": cost } } },
    }));
    let expected = ["openai/gpt-7", "openai/gpt-6", "openai/gpt-5", "openai/gpt-4", "openai/gpt-3", "openai/gpt-2", "anthropic/claude-sonnet-5", "deepseek/deepseek-chat", "xiaomi/mimo-v2.5", "longcat/LongCat-2.0"];
    assert_eq!(common(&families, ModelsDev), BTreeSet::from(expected));

    let mut editions = Map::from_iter([("gpt-6".to_string(), json!({ "release_date": "2026-11-17", "cost": cost }))]);
    for v in 1..=6 {
        editions.insert(format!("gpt-{v}-healthcare"), json!({ "release_date": "2026-12-11", "cost": cost }));
    }
    let industry = dev(json!({ "openai": { "models": editions }, "zai": { "models": { "glm-5-legal": { "release_date": "2026-11-02", "cost": cost }, "glm-5": { "release_date": "2026-08-14", "cost": cost } } } }));
    assert_eq!(common(&industry, ModelsDev), BTreeSet::from(["openai/gpt-6", "zai/glm-5"]), "行业版不占名额");
    assert!(chosen(&industry, &["openai/gpt-1-healthcare"], &[], ModelsDev).contains(&"openai/gpt-1-healthcare"), "行业版可手动选择");
}

#[test]
fn exclusions_apply_to_both_catalogs() {
    let first = dev(json!({ "deepseek": { "models": { "deepseek-v4-pro": { "cost": { "input": 0.66, "output": 1.98 } } } } }));
    let second = info(json!([{ "id": "deepseek-v4-pro", "owned_by": "deepseek", "prices": [{ "currency": "USD", "unit": "1M_tokens", "input": 1.32, "output": 3.96 }] }]), json!([]));
    for key in ["deepseek/deepseek-v4-pro", "modelinfo:deepseek/deepseek-v4-pro"] {
        assert!(chosen(&first, &[], &[key], ModelsDev).is_empty() && chosen(&second, &[], &[key], ModelInfoDev).is_empty(), "{key}");
    }
    assert_eq!(chosen(&second, &["modelinfo:deepseek/deepseek-v4-pro"], &["deepseek/deepseek-v4-pro"], ModelInfoDev).len(), 1, "明确选择的仍会同步");
    let mixed = dev(json!({
        "openai": { "models": { "gpt-5": { "name": "GPT-5 Official", "release_date": "2025-08-01", "cost": { "input": 1, "output": 2 } } } },
        "relay": { "models": { "vendor/GPT-5": { "name": "GPT-5 Relay", "release_date": "2025-07-01", "cost": { "input": 9, "output": 18 } }, "custom-model": { "name": "Custom", "release_date": "2025-06-01", "cost": { "input": 0.5, "output": 1 } } } },
    }));
    assert_eq!(chosen(&mixed, &["relay/vendor/GPT-5", "relay/custom-model"], &["openai/gpt-5"], ModelsDev), ["relay/vendor/GPT-5", "relay/custom-model"]);
    let merged = catalog::prices(mixed.iter().filter(|model| model.normalized == "gpt-5"), &[]);
    assert_eq!(merged, [price("gpt-5", "GPT-5 Official", ["1", "2", "0", "0"])], "同一编号只取第一个");
}

// ───────────── 选择对话框 ─────────────

fn entries() -> Vec<Model> {
    dev(json!({
        "openai": { "name": "OpenAI", "models": { "gpt-5": { "name": "GPT-5", "release_date": "2025-08-01", "cost": { "input": 1, "output": 2 } } } },
        "deepseek": { "name": "DeepSeek", "models": { "deepseek-chat": { "name": "DeepSeek Chat", "release_date": "2025-12-01", "cost": { "input": 0.3, "output": 1.2 } } } },
        "relay": { "models": { "custom": { "cost": { "input": 1 } } } },
    }))
}

fn set(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|key| key.to_string()).collect()
}

fn search(text: &str, provider: Option<&str>, purpose: CatalogPurpose, draft: Option<CatalogConfig>) -> CatalogQuery {
    CatalogQuery { text: text.into(), provider: provider.map(String::from), purpose, draft }
}

#[test]
fn selections() {
    let (entries, mut config) = (entries(), CatalogConfig::from(&sync_config(&[], &[])));
    let (openai, deepseek, custom) = ("openai/gpt-5", "deepseek/deepseek-chat", "relay/custom");
    let mut s = Selection::new(&config, &entries);
    assert_eq!(s.effective(), set(&[openai, deepseek]), "默认包含常用模型");
    s.toggle(deepseek);
    assert_eq!((s.effective(), &s.excluded), (set(&[openai]), &set(&[deepseek])), "取消常用模型，记入排除");
    s.toggle(custom);
    s.clone().apply(&mut config);
    assert_eq!((&config.selected[..], &config.excluded[..]), (&[custom.to_string()][..], &[deepseek.to_string()][..]));
    s.toggle(deepseek);
    assert!(s.effective().contains(deepseek) && s.excluded.is_empty(), "重新选择后移出排除");
    s.deselect(keys(&entries));
    assert_eq!((s.effective(), &s.excluded), (set(&[]), &set(&[openai, deepseek])), "清空时常用模型记入排除");
    s.select(keys(&entries));
    assert_eq!((s.effective().len(), s.excluded.len()), (3, 0), "全选");

    let mut other = CatalogConfig { source: ModelInfoDev, include_common: false, ..CatalogConfig::from(&sync_config(&["openai/gpt-5", "modelinfo:zhipu/glm-5"], &["openai/gpt-4o"])) };
    let s = Selection::new(&other, &[]);
    assert_eq!(s.effective(), set(&["modelinfo:zhipu/glm-5"]), "只显示当前目录的选择");
    s.apply(&mut other);
    assert_eq!((other.selected, other.excluded), (vec!["modelinfo:zhipu/glm-5".to_string(), "openai/gpt-5".into()], vec!["openai/gpt-4o".to_string()]), "保留另一目录的选择与排除");

    let mut cross = CatalogConfig::from(&sync_config(&[], &["modelinfo:deepseek/deepseek-chat"]));
    let mut s = Selection::new(&cross, &entries);
    assert!(!s.effective().contains(deepseek), "另一目录中的排除同样有效");
    s.toggle(deepseek);
    assert!(s.effective().contains(deepseek));
    s.apply(&mut cross);
    assert_eq!((cross.selected, cross.excluded), (vec![deepseek.to_string()], vec!["modelinfo:deepseek/deepseek-chat".to_string()]), "仅作用于当前目录");
}

#[test]
fn searches_and_picks() {
    let (entries, saved) = (entries(), CatalogConfig::from(&sync_config(&["relay/custom"], &[])));
    let find = |text: &str, provider: Option<&str>| catalog::page(&entries, &search(text, provider, CatalogPurpose::Import, None), &saved);
    let page = find(" DEEP ", None);
    assert_eq!((page.total, page.entries.len(), page.entries[0].key.as_str(), page.selected, page.common), (1, 1, "deepseek/deepseek-chat", 3, 2), "搜索不区分大小写；合计不受筛选影响");
    assert_eq!((page.entries[0].input.as_str(), page.entries[0].common, page.entries[0].synced), ("0.3", true, true));
    assert_eq!(find("", Some("relay")).entries[0].id, "custom");
    assert_eq!(page.providers.iter().map(|item| item.title.as_str()).collect::<Vec<_>>(), ["DeepSeek", "OpenAI", "relay"], "供应商按名称排列");

    let many = dev(json!({ "relay": { "models": (0..400).map(|index| (format!("model-{index}"), json!({ "cost": { "input": 1 } }))).collect::<Map<_, _>>() } }));
    for (purpose, text, count) in [(CatalogPurpose::Import, "", 50), (CatalogPurpose::Import, "model", 200), (CatalogPurpose::Select, " ", 80), (CatalogPurpose::Select, "model", 300)] {
        let page = catalog::page(&many, &search(text, None, purpose, None), &saved);
        assert_eq!((page.total, page.entries.len()), (400, count), "{purpose:?} {text}");
    }
    // 全选与清空作用于全部符合条件的，不限于已列出的；尚未保存的勾选随 draft 传入
    let query = search("model", None, CatalogPurpose::Select, None);
    let all = catalog::pick(&many, saved.clone(), &CatalogPick::All { query: query.clone() });
    assert_eq!((all.selected.len(), catalog::page(&many, &search("model-1", None, CatalogPurpose::Select, Some(all.clone())), &saved).selected), (401, 401));
    assert_eq!(catalog::pick(&many, all, &CatalogPick::None { query }).selected, ["relay/custom"]);
    let toggled = catalog::pick(&entries, saved.clone(), &CatalogPick::Toggle { key: "openai/gpt-5".into() });
    assert_eq!((toggled.selected, toggled.excluded), (vec!["relay/custom".to_string()], vec!["openai/gpt-5".to_string()]));
}

// ───────────── 价格表 ─────────────

#[test]
fn prices_are_checked() {
    let row = |id: &str, name: &str, output: &str| PricingRow { id: id.into(), name: name.into(), input: " 3 ".into(), output: output.into(), cache_read: "0.1".into(), cache_write: "1.25".into() };
    for good in ["0", "1.25", " 3 ", "0.0001"] {
        assert!(pricing::is_price(good), "{good}");
    }
    for bad in ["", "-1", "+1", "1e3", ".5", "1.", "1,2", "x", "Infinity", "１", "1.2.3"] {
        assert!(!pricing::is_price(bad), "{bad}");
    }
    let problem = |row| pricing::checked(row).map_err(|error| (error.code, error.message)).unwrap_err();
    assert_eq!(problem(row("  ", "x", "2")), (ErrorCode::Invalid, "请填写模型 ID".into()));
    assert_eq!(problem(row("x", " ", "2")), (ErrorCode::Invalid, "请填写显示名称".into()));
    assert_eq!(problem(row("x", "y", "-1")), (ErrorCode::Invalid, "价格必须为非负数".into()));
    assert_eq!(pricing::checked(row(" x ", " y ", " 2")), Ok(price("x", "y", ["3", "2", "0.1", "1.25"])));
    assert!(pricing::is_free("glm-5.3-flash-free") && pricing::is_free("opencode/Mimo-V2.5-Free") && !pricing::is_free("freeform-1"), "免费渠道不算没有价格");
}

#[test]
fn models_without_a_price() {
    let stats = |model: &str, tokens, cost| ModelStats { model: model.into(), total_tokens: tokens, total_cost: cost };
    let all = vec![stats("a", 5, 0.0), stats("b", 9, 0.0), stats("priced", 100, 1.2), stats("empty", 0, 0.0), stats("unknown", 9, 0.0), stats("Vendor/GPT-5", 9, 0.0), stats("x-free", 9, 0.0)];
    let found = pricing::unpriced(all, &[price("gpt-5", "GPT-5", ["1", "2", "0.1", "1.25"])]);
    assert_eq!(found.iter().map(|item| item.model.as_str()).collect::<Vec<_>>(), ["b", "a"]);
}

// ───────────── CC Switch ─────────────

#[test]
fn cc_switch_options() {
    let file = json!({
        "sessionAutoSyncEnabled": false, "usageDashboardRefreshIntervalMs": 30000, "secretToken": "do-not-keep",
        "usageDisplay": {
            "currency": "CNY", "exchangeRates": { "CNY": 7.1, "GBP": 0.7, "EUR": -1 }, "sidebarTodayItems": ["hitRate", "cost", "x"], "requestLogColumns": { "hitRate": false }, "trendChartType": "area",
            "rateSource": "auto", "autoExchangeRates": { "CNY": 6.9 }, "rateFetchedAt": 1_790_000_000_000_i64, "rateProvider": "open.er-api.com",
        },
    });
    let options = Options::parse(&bytes(file)).unwrap();
    let expected = Options {
        auto_sync: Some(false),
        refresh_interval: Some(30),
        currency: Some(Currency::Cny),
        exchange_rates: Some(rate_map(&[("CNY", 7.1)])),
        rate_source: Some(RateSource::Auto),
        auto_exchange_rates: Some(rate_map(&[("CNY", 6.9)])),
        rate_at: Some(1_790_000_000_000),
        rate_provider: Some("open.er-api.com".into()),
        today_items: Some(vec![TodayItem::Cost, TodayItem::HitRate]),
        trend_chart: Some(TrendChart::Area),
    };
    assert_eq!(options, expected);
    let current = UsageSettings { exchange_rates: rate_map(&[("EUR", 0.9)]), ..usage_defaults() };
    let merged = options.merged(&current);
    assert_eq!((&merged.exchange_rates, merged.rate(Currency::Cny), merged.rate_at()), (&rate_map(&[("EUR", 0.9), ("CNY", 7.1)]), 6.9, Some(1_790_000_000_000)));
    let changes = ["自动扫描会话日志：关闭", "扫描间隔：每 30 秒", "币种：CNY · 人民币", "汇率来源：自动获取", "汇率：1 USD = 6.9 CNY", "面板今日用量：金额 + 缓存命中率", "趋势图样式：曲线面积图"];
    assert_eq!(options.changes(&current), changes);
    assert!(options.changes(&merged).is_empty(), "沿用后没有变化");
    // 本应用已取得更新的汇率时不回退
    let newer = rates::Rates { at: 1_790_000_000_001, provider: "floatrates.com".into(), rates: rate_map(&[("CNY", 6.5)]) };
    let mut own = current.clone();
    newer.apply(&mut own);
    assert_eq!(options.merged(&own).auto_exchange_rates, rate_map(&[("CNY", 6.5)]));

    assert!(Options::parse(&bytes(json!({ "theme": "dark" }))).unwrap().changes(&current).is_empty(), "没有用量设置");
    assert!(Options::parse(b"x").is_none() && Options::parse(b"[]").is_none());
    let odd = Options::parse(&bytes(json!({ "usageDashboardRefreshIntervalMs": 7000, "usageDisplay": { "currency": "XXX", "sidebarTodayItems": [], "trendChartType": 3, "rateProvider": "evil" } }))).unwrap();
    assert_eq!(odd, Options { refresh_interval: Some(7), today_items: Some(vec![]), ..Default::default() }, "无法识别的各自略去；空列表表示不显示");
}

// ───────────── 请求明细 ─────────────

#[test]
fn requests_equal_the_original() {
    let expected: Vec<Value> = serde_json::from_str(include_str!("../../../fixtures/demo/requests.json")).unwrap();
    let client = Client(Arc::new(Demo::new(singapore(), 0, 0)));
    let (week, size) = (client::Scope { start: 1_797_948_000 - 7 * 86_400, end: 1_797_948_000, app: None }, expected.len() as u32);
    let logs = client.logs(week, None, 0, size).unwrap();
    // 条数与同一范围的统计一致；最后一页取到最后一条为止，此后为空
    assert_eq!(logs.total, client.summary(week).unwrap().total_requests);
    let last = (logs.total / u64::from(size)) as u32;
    assert_eq!([last, last + 1].map(|page| client.logs(week, None, page, size).unwrap().data.len() as u64), [logs.total % u64::from(size), 0]);
    let latest = expected[0]["at"].as_i64().unwrap() - logs.data[0].created_at * 1000;
    let mut found = vec![];
    for (log, expected) in logs.data.into_iter().zip(&expected) {
        let mut row = serde_json::to_value(model::request(log)).unwrap();
        row["at"] = (row["at"].as_i64().unwrap() + latest).into();
        differences("", &row, expected, &mut found);
    }
    // 生成时逐行取现在的时刻，前后可能跨过一秒
    found.retain(|line| !line.starts_with(".at"));
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn request_details() {
    let log = |change: Value| {
        let mut log = json!({
            "requestId": "r", "appType": "codex", "model": "gpt-5-codex", "costMultiplier": "1", "inputTokens": 10, "freshInputTokens": 10, "outputTokens": 500, "cacheReadTokens": 0, "cacheCreationTokens": 0, "inputCostUsd": "0", "outputCostUsd": "0",
            "cacheReadCostUsd": "0", "cacheCreationCostUsd": "0", "totalCostUsd": "0", "latencyMs": 10_000, "statusCode": 200, "createdAt": 5, "dataSource": "codex_session",
        });
        change.as_object().unwrap().iter().for_each(|(key, value)| log[key] = value.clone());
        model::request(serde_json::from_value(log).unwrap())
    };
    let row = log(json!({ "requestModel": "gpt-5", "pricingTier": "fast,long_context,other", "pricingModel": "gpt-5", "errorMessage": "", "reasoningEffort": "high" }));
    assert_eq!((row.at, row.app_name.as_str(), row.model_name.as_str(), row.request_model.as_deref(), row.effort.as_deref(), row.error), (5000, "Codex", "GPT-5", Some("gpt-5"), Some("high"), None));
    assert_eq!((row.tiers, row.unpriced), (vec!["快速模式加价".to_string(), "长上下文加价".into()], true));
    assert_eq!((row.timing.speed, row.timing.first_token, row.timing.duration, row.timing.estimated), (Some(50.0), None, Some(10.0), true), "会话日志按整段耗时估算");
    assert_eq!(log(json!({ "requestModel": "gpt-5-codex" })).request_model, None);
    assert_eq!((log(json!({ "outputTokens": 199 })).timing.speed, log(json!({ "latencyMs": 999 })).timing.speed, log(json!({ "latencyMs": 0 })).timing.duration), (None, None, None));
    let routed = |change: Value| { let mut all = json!({ "dataSource": "proxy", "firstTokenMs": 2000 }); change.as_object().unwrap().iter().for_each(|(key, value)| all[key] = value.clone()); log(all) };
    assert_eq!((routed(json!({})).timing.speed, routed(json!({})).timing.estimated), (Some(62.5), false), "有首字计时的从首字算起");
    assert_eq!((routed(json!({ "outputTokens": 99 })).timing.speed, routed(json!({ "firstTokenMs": null })).timing.speed, routed(json!({ "firstTokenMs": 20_000 })).timing.speed), (None, None, None));
    assert!(!routed(json!({ "statusCode": 500, "errorMessage": "x" })).unpriced && !log(json!({ "costMultiplier": 0 })).unpriced && !log(json!({ "totalCostUsd": "0.1" })).unpriced);
}

#[test]
fn unnamed_sessions_and_older_usage() {
    let calendar = singapore();
    let (query, now) = (UsageQuery { range: UsageRange::All, app: None, session: Some("nobody".into()), metric: UsageMetric::Cost, compact: false }, at(2026, 12, 22, 12) * 1000);
    let client = Client(Arc::new(Partial(Demo::new(calendar, now, 0))));
    let known: HashSet<&str> = HashSet::from(["1"]);
    let data = model::load(&client, &query, now, &calendar, |sessions| demo::names().into_iter().filter(|(id, _)| sessions.iter().any(|(_, known)| known == id) && known.contains(id.as_str())).collect()).unwrap();
    let report = model::report(&data, &query, &dollars(), 9, &calendar);
    assert_eq!((report.revision, report.query.session, report.selected), (9, None, None), "不在范围内的会话随之清除");
    assert!(report.sessions.iter().all(|row| row.named == (row.id == "1") && row.openable == row.named));
    let unnamed = report.sessions.iter().find(|row| !row.named).unwrap();
    assert_eq!(unnamed.name, format!("未命名会话 · {}", format::day(unnamed.first_at)));
    let (older, listed) = (report.older.unwrap(), report.sessions.iter().map(|row| row.figures.tokens).sum::<u64>());
    assert_eq!((older.requests, older.tokens + listed, older.timing.samples), (1000, report.totals.tokens, 0));
    assert_eq!(report.unpriced, ["Haiku 5.5"]);
    assert!(report.models.iter().find(|row| row.model == "claude-haiku-5-5").unwrap().unpriced);
    // 面板只要合计、图表与模型
    let query = UsageQuery { session: None, compact: true, ..query };
    let brief = model::report(&model::load(&client, &query, now, &calendar, |_| unreachable!()).unwrap(), &query, &dollars(), 9, &calendar);
    assert!(brief.sessions.is_empty() && brief.tools.is_empty() && brief.older.is_none() && brief.models == report.models && brief.bars == report.bars);
}

/// 另有一部分只剩每日合计，且一个模型没有价格
struct Partial(Demo<FixedOffset>);

impl client::Backend for Partial {
    fn call(&self, command: &str, args: Value) -> Result<Value, String> {
        let mut result = client::Backend::call(&self.0, command, args)?;
        let more = |value: &mut Value, by: u64| *value = (value.as_u64().unwrap() + by).into();
        match command {
            "get_usage_summary" => { more(&mut result["totalRequests"], 1000); more(&mut result["totalInputTokens"], 500); more(&mut result["realTotalTokens"], 500); }
            "get_usage_slices" => {
                let rows = result.as_array_mut().unwrap();
                rows.iter_mut().filter(|row| row["model"] == "claude-haiku-5-5").for_each(|row| row["totalCost"] = 0.into());
                more(&mut rows[0]["requestCount"], 1000);
                more(&mut rows[0]["freshInputTokens"], 500);
                more(&mut rows[0]["totalTokens"], 500);
            }
            "get_model_pricing" => result.as_array_mut().unwrap().retain(|row| row["modelId"] != "claude-haiku-5-5"),
            _ => {}
        }
        Ok(result)
    }
}

// ───────────── 网络 ─────────────

/// 只在本机应答一次的服务
fn serve(answer: impl FnOnce(&mut std::net::TcpStream) + Send + 'static) -> String {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/a.json", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let length = stream.read(&mut request).unwrap();
        let request = String::from_utf8_lossy(&request[..length]).to_lowercase();
        assert!(request.contains("user-agent: usage-client/1.0") && request.contains("accept: application/json") && !request.contains("cookie"), "{request}");
        answer(&mut stream);
    });
    address
}

#[test]
fn downloads_are_limited() {
    use std::io::Write;
    use std::time::{Duration, Instant};
    let limits = web::Limits { stall: Duration::from_millis(800), total: Duration::from_millis(2500), bytes: 200_000 };
    let whole = |size: usize, declared: bool| serve(move |stream| {
        let length = if declared { format!("Content-Length: {size}\r\n") } else { String::new() };
        let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\n{length}Connection: close\r\n\r\n").as_bytes());
        let _ = stream.write_all(&vec![b'x'; size]);
    });
    assert_eq!(web::get(&whole(200_000, true), limits).map(|data| data.len()), Ok(200_000), "读取全部内容");
    assert_eq!(web::get(&whole(200_000, false), limits).map(|data| data.len()), Ok(200_000));
    assert_eq!(web::get(&whole(200_001, true), limits), Err("返回的内容过大".into()), "超过上限时放弃");
    assert_eq!(web::get(&whole(200_001, false), limits), Err("返回的内容过大".into()), "没有声明长度的同样如此");
    assert_eq!(web::get(&serve(|stream| { let _ = stream.write_all(b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n"); }), limits), Err("HTTP 503".into()));
    assert_eq!(web::get(&serve(|stream| { let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhalf"); }), limits), Err("网络连接已中断".into()), "中途断开");
    // 不断有内容到达时不受停顿的时限限制，但仍有总时长
    let drip = |pause: u64, count: usize| serve(move |stream| {
        let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {count}\r\n\r\n").as_bytes());
        for _ in 0..count {
            std::thread::sleep(Duration::from_millis(pause));
            if stream.write_all(b"x").is_err() { return; }
        }
    });
    assert_eq!(web::get(&drip(150, 5), limits).map(|data| data.len()), Ok(5));
    for (pause, count, least, most) in [(9000, 1, 700, 2400), (150, 100, 2300, 6000)] {
        let start = Instant::now();
        assert_eq!(web::get(&drip(pause, count), limits), Err("连接超时".into()));
        let spent = start.elapsed().as_millis();
        assert!((least..most).contains(&spent), "{spent}");
    }
    let closed = { let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); listener.local_addr().unwrap() };
    // Windows 在本机的端口没有服务时也会重试数次，约两秒
    let patient = web::Limits { stall: Duration::from_secs(8), total: Duration::from_secs(8), ..limits };
    assert_eq!(web::get(&format!("http://{closed}/"), patient), Err("无法连接到服务器".into()));
}

/// 加密连接：以自签的证书应答，应当拒绝，且说明为不安全而不是网络中断
#[test]
#[allow(deprecated)]
fn untrusted_servers_are_refused() {
    use std::io::Read;
    use std::time::Duration;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let own = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::try_from(own.signing_key.serialize_der()).unwrap();
    let config = Arc::new(rustls::ServerConfig::builder().with_no_client_auth().with_single_cert(vec![own.cert.der().clone()], key).unwrap());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut stream = rustls::StreamOwned::new(rustls::ServerConnection::new(config).unwrap(), stream);
        assert!(stream.read(&mut [0; 16]).is_err());
    });
    let limits = web::Limits { stall: Duration::from_secs(5), total: Duration::from_secs(5), bytes: 100 };
    assert_eq!(web::get(&format!("https://localhost:{port}/"), limits), Err("无法建立安全连接".into()));
    // 改到别处的，说明以最后的地址为准
    let plain = serve(|stream| { let _ = std::io::Write::write_all(stream, b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\n\r\n"); });
    assert_eq!(web::get(&plain, limits), Err("无法连接到服务器".into()));
}
