//! 真正的数据库：由核心库建立，写入 fixtures/usage/records.json 中的虚构记录，再与原版由同一份数据库得出的内容逐项核对（fixtures/usage/expected.json，由其中的 generate.py 写出）。
//! 核心库与语言对整个进程有效，因此只有一个测试。记录所在的时区有夏令时；Windows 不能以环境变量指定时区，只核对其余部分。
//!
//! 环境变量 SESSIONS_HELPER_COMPARE 可另指一个文件夹，用于核对 `generate.py --live` 写出的较大的一份。

use serde_json::{json, Value};
use sessions_helper::contract::*;
use sessions_helper::files::Paths;
use sessions_helper::settings::{defaults, usage_defaults, Store};
use sessions_helper::usage::{format, Usage};
use sessions_helper::{i18n, t};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::async_runtime::block_on;

/// 逐处比较，把不同之处加入 found。数值至多相差两个最低位：serde_json 读入小数时不保证最末一位
fn differences(at: &str, a: &Value, b: &Value, found: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            keys.into_iter().for_each(|key| differences(&format!("{at}.{key}"), a.get(key).unwrap_or(&Value::Null), b.get(key).unwrap_or(&Value::Null), found));
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a.iter().zip(b).enumerate().for_each(|(index, (a, b))| differences(&format!("{at}[{index}]"), a, b, found)),
        (Value::Number(a), Value::Number(b)) if { let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap()); (a - b).abs() <= a.abs() * 4e-16 } => {}
        _ if a == b => {}
        _ => found.push(format!("{at}: {a} ≠ {b}")),
    }
}

fn insert(base: &Path, records: &Value) {
    let mut base = rusqlite::Connection::open(base).unwrap();
    let turn = base.transaction().unwrap();
    for (table, part) in [("proxy_request_logs", &records["logs"]), ("usage_daily_rollups", &records["days"])] {
        let columns: Vec<&str> = part["columns"].as_array().unwrap().iter().map(|name| name.as_str().unwrap()).collect();
        let sql = format!("INSERT INTO {table} ({}) VALUES ({})", columns.join(","), vec!["?"; columns.len()].join(","));
        let mut statement = turn.prepare(&sql).unwrap();
        for row in part["rows"].as_array().unwrap() {
            let values = row.as_array().unwrap().iter().map(|value| match value {
                Value::String(text) => rusqlite::types::Value::Text(text.clone()),
                Value::Number(number) => rusqlite::types::Value::Integer(number.as_i64().unwrap()),
                _ => rusqlite::types::Value::Null,
            });
            statement.execute(rusqlite::params_from_iter(values)).unwrap();
        }
    }
    turn.commit().unwrap();
}

/// 由同一份报告得出手机 `/api/usage` 的内容，写法与原版 `PhoneData.read` 相同；图标与颜色取自别处，不在其中
fn phone(report: &UsageReport, money: &Money) -> Value {
    let (totals, metric) = (&report.totals, report.query.metric);
    let known = |text: String| if totals.requests > 0 { text } else { "—".into() };
    let mark = |timing: &Timing, value: Option<f64>, write: &dyn Fn(f64) -> String| value.map_or("—".into(), |value| if timing.estimated { "≈".to_string() } else { String::new() } + &write(value));
    let timed = |value: Option<f64>, metric| known(mark(&totals.timing, value, &|value| format::metric(metric, value, money)));
    let cost = |row: &UsageFigures, unpriced: bool| if unpriced { t!("未定价") } else { format::full(row.cost, 2, money) };
    let speed = |row: &UsageFigures| mark(&row.timing, row.timing.speed, &format::speed);
    let first = |row: &UsageFigures| mark(&row.timing, row.timing.first_token, &format::first_token);
    // 图中的费用已换算为显示币种
    let shown = Money { rate: 1.0, ..money.clone() };
    let total = |bar: &UsageBar| if report.additive { bar.values.iter().fold(0.0, |sum, value| sum + value) } else { 0.0 };
    let describe = |bar: &UsageBar| match metric {
        UsageMetric::Tokens | UsageMetric::Requests => format::integer(total(bar) as u64),
        UsageMetric::Cost => format::full(total(bar), 2, &shown),
        _ => bar.ratio.map_or("—".into(), |value| format::metric(metric, value, money)),
    };
    let short = |value: f64| if metric == UsageMetric::Cost { format::short(value, &shown) } else { format::metric(metric, value, money) };
    let unit = if report.bars.len() < 2 { t!("合计") } else { [t!("按小时"), t!("按天"), t!("按周"), t!("按月")][report.unit as usize].clone() };
    json!({
        "empty": totals.requests == 0, "unit": unit, "layered": report.additive,
        "tiles": [
            { "title": "Tokens", "value": known(format::tokens(totals.tokens)), "detail": t!("输出 {0}", known(format::tokens(report.parts.output))) },
            { "title": t!("费用"), "value": known(format::full(totals.cost, if totals.cost * money.rate >= 10_000.0 { 0 } else { 2 }, money)), "detail": t!("每次 {0}", known(format::full(totals.cost / totals.requests as f64, 3, money))) },
            { "title": t!("请求"), "value": known(format::integer(totals.requests)), "detail": t!("每次 {0}", timed(totals.timing.duration, UsageMetric::Duration)) },
            { "title": t!("缓存命中率"), "value": known(totals.hit_rate.map_or("—".into(), format::rate)), "detail": t!("命中 {0}", known(format::tokens(report.parts.cached))) },
            { "title": "TPS", "value": timed(totals.timing.speed, UsageMetric::Speed), "detail": t!("输出速度") }, { "title": "TTFT", "value": timed(totals.timing.first_token, UsageMetric::FirstToken), "detail": t!("首字延迟") },
        ],
        "ticks": report.ticks,
        "groups": report.groups.iter().map(|group| json!({ "name": group.name })).collect::<Vec<_>>(),
        "bars": report.bars.iter().map(|bar| json!({
            "label": bar.label, "title": bar.title, "total": describe(bar), "values": if report.additive { bar.values.clone() } else { vec![bar.ratio.unwrap_or(0.0)] },
            "texts": bar.values.iter().map(|value| short(*value)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "models": report.models.iter().map(|row| json!({
            "id": format!("{}|{}", row.app, row.model), "name": row.name, "tokens": format::tokens(row.figures.tokens), "cost": cost(&row.figures, row.unpriced), "requests": format::integer(row.figures.requests), "speed": speed(&row.figures),
            "first": first(&row.figures), "efforts": row.efforts.iter().map(|item| json!({
                "name": item.effort.clone().unwrap_or_else(|| t!("未记录 effort")), "known": item.effort.is_some(), "tokens": format::tokens(item.figures.tokens), "cost": cost(&item.figures, item.unpriced),
                "requests": format::integer(item.figures.requests), "speed": speed(&item.figures), "first": first(&item.figures),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

/// 去掉各处的某些字段
fn without(value: &mut Value, names: &[&str]) {
    match value {
        Value::Object(map) => {
            names.iter().for_each(|name| { map.shift_remove(*name); });
            map.values_mut().for_each(|value| without(value, names));
        }
        Value::Array(list) => list.iter_mut().for_each(|value| without(value, names)),
        _ => {}
    }
}

#[test]
fn the_same_database_gives_the_same_figures() {
    let (home, given) = (std::env::temp_dir().join(format!("sessions-helper-usage-{}", uuid::Uuid::new_v4())), std::env::var_os("SESSIONS_HELPER_COMPARE").map(PathBuf::from));
    let folder = given.clone().unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/usage"));
    let read = |name: &str| serde_json::from_slice::<Value>(&std::fs::read(folder.join(name)).unwrap()).unwrap();
    let (records, expected) = (read("records.json"), read("expected.json"));
    // 不读取本机的任何记录。须在其他线程开始之前
    std::env::set_var("CC_SWITCH_TEST_HOME", &home);
    std::env::set_var("TZ", records["zone"].as_str().unwrap());
    std::env::set_var("LC_ALL", "en_GB.UTF-8");

    let paths = Paths { data: home.join("数据 #1"), phone: PathBuf::new(), home: home.clone() };
    let settings = Arc::new(Store::memory(defaults(), UsageSettings { auto_sync: false, exchange_rates: [("CNY".to_string(), 7.1234), ("JPY".into(), 151.25)].into(), ..usage_defaults() }));
    let usage = Usage::start(&paths, settings.clone());
    let status = || usage.status().borrow().clone();
    assert!(status().available, "{:?}", status().problem);
    assert_eq!((status().last_sync, usage.today().map(|today| today.requests)), (None, Some(0)), "不自动扫描");
    insert(&paths.data.join("usage.db"), &records);

    let mut found = vec![];
    for case in expected.as_array().unwrap().iter().filter(|_| cfg!(unix)) {
        let (mut query, language) = (serde_json::from_value::<UsageQuery>(case["query"].clone()).unwrap(), serde_json::from_value(case["language"].clone()).unwrap());
        // 近 24 小时的起止随时在变，改为写出时的那一段
        if query.range == UsageRange::Day {
            query.range = UsageRange::Custom { from: case["report"]["start"].as_i64().unwrap(), to: case["report"]["end"].as_i64() };
        }
        settings.update(|_, usage| usage.currency = serde_json::from_value(case["currency"].clone()).unwrap()).unwrap();
        for _ in 0..500 {
            if status().money.currency == settings.get().usage.currency { break; }
            std::thread::sleep(Duration::from_millis(1));
        }
        let (report, money) = (block_on(i18n::answer_in(language, usage.report(query.clone()))).unwrap(), status().money.clone());
        let at = format!("{:?} {:?} {:?} {:?}", query.range, query.metric, query.app, query.session);
        let (mut one, mut two) = (serde_json::to_value(&report).unwrap(), case["report"].clone());
        let ignored: &[&str] = if given.is_some() { &["revision", "end", "start", "range"] } else { &["revision"] };
        without(&mut one, ignored);
        without(&mut two, ignored);
        // 原版在不足两段时不称呼每段的长短
        if two["unit"].is_null() {
            one["unit"] = Value::Null;
        }
        let mut own = vec![];
        differences("", &one, &two, &mut own);
        // 等待时间按周、按月合并时，原版的次序不固定，因此可能相差数毫秒
        if matches!(query.metric, UsageMetric::FirstToken | UsageMetric::Duration) && matches!(report.unit, BarUnit::Week | BarUnit::Month) {
            own.retain(|line| {
                let numbers: Vec<f64> = line.split(": ").nth(1).unwrap_or_default().split(" ≠ ").filter_map(|text| text.parse().ok()).collect();
                !(line.starts_with(".bars[") && line.contains("].ratio") && matches!(numbers[..], [a, b] if (a - b).abs() < 0.03))
            });
        }
        if let Some(phone_case) = case.get("phone") {
            let mut two = phone_case.clone();
            without(&mut two, &["tool", "look", "color"]);
            let mut one = i18n::with(language, || phone(&report, &money));
            if !(matches!(query.metric, UsageMetric::FirstToken | UsageMetric::Duration) && matches!(report.unit, BarUnit::Week | BarUnit::Month)) {
                differences(".phone", &one, &two, &mut own);
            } else {
                without(&mut one, &["bars"]);
                without(&mut two, &["bars"]);
                differences(".phone", &one, &two, &mut own);
            }
        }
        found.extend(own.into_iter().map(|line| format!("{at}{line}")));
    }
    assert!(found.is_empty(), "{} 处不同\n{}", found.len(), found.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));

    // 请求明细与合计相符，翻页不重不漏
    let query = UsageQuery { range: UsageRange::All, app: Some("codex".into()), session: None, metric: UsageMetric::Tokens, compact: false };
    let total = block_on(usage.report(query.clone())).unwrap().logged;
    let mut ids = std::collections::HashSet::new();
    for page in 0.. {
        let rows = block_on(usage.requests(query.clone(), page, 7)).unwrap();
        assert_eq!(rows.total, total);
        if rows.rows.is_empty() { break; }
        assert!(rows.rows.iter().all(|row| row.app == "codex" && ids.insert(row.id.clone())));
    }
    assert_eq!(ids.len() as u64, total);

    // 真正的扫描、定价、维护与重建
    let project = home.join(".claude/projects/p");
    std::fs::create_dir_all(&project).unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    let line = |id: usize| json!({ "type": "assistant", "timestamp": now, "sessionId": "s", "message": { "id": format!("m{id}"), "model": "claude-opus-5-6", "stop_reason": "end_turn", "usage": { "input_tokens": 3, "output_tokens": 100, "cache_read_input_tokens": 5000 } } }).to_string() + "\n";
    std::fs::write(project.join("s.jsonl"), (0..50).map(line).collect::<String>()).unwrap();
    let today = || block_on(usage.report(UsageQuery { range: UsageRange::Today, app: None, ..query.clone() })).unwrap().totals.requests;
    let before = today();
    let report = block_on(usage.sync()).unwrap();
    assert_eq!((report.imported, report.errors.len(), today() - before, usage.today().unwrap().requests), (50, 0, 50, today()));
    assert!(status().last_sync.is_some() && !status().syncing);
    assert_eq!(block_on(usage.sync()).unwrap().imported, 0);
    let table = block_on(usage.pricing()).unwrap();
    assert!(table.rows.len() > 100 && table.unpriced.iter().any(|row| row.model == "home-made-model") && !table.unpriced.iter().any(|row| row.model.ends_with("-free")));
    assert_eq!(PathBuf::from(table.file.replacen('~', &home.to_string_lossy(), 1)), usage.pricing_file());
    let row = PricingRow { id: "home-made-model".into(), name: "Home".into(), input: "1".into(), output: "2".into(), cache_read: "0".into(), cache_write: "0".into() };
    block_on(usage.save_pricing(row)).unwrap();
    assert!(!block_on(usage.pricing()).unwrap().unpriced.iter().any(|row| row.model == "home-made-model") && usage.pricing_file().is_file());
    let all = |app: Option<&str>| block_on(usage.report(UsageQuery { app: app.map(String::from), ..query.clone() })).unwrap();
    let before = all(None).totals;
    settings.update(|_, usage| usage.retain_days = 1).unwrap();
    for _ in 0..1000 {
        if all(None).logged < total { break; }
        std::thread::sleep(Duration::from_millis(10));
    }
    let after = all(None);
    assert_eq!((after.totals.tokens, after.totals.requests), (before.tokens, before.requests), "缩短保留天数后合计不变");
    assert!(after.older.is_some_and(|row| row.requests > 0));
    let before = all(Some("codex")).totals.requests;
    let rebuilt = block_on(usage.rebuild_codex()).unwrap();
    assert!(rebuilt.imported == 0 && all(Some("codex")).totals.requests < before, "没有日志的历史不能重新导入");
    assert!(paths.data.join("backups").read_dir().unwrap().count() == 1);
    assert_eq!(block_on(usage.import_cc_switch()).unwrap_err().code, ErrorCode::Internal, "没有 CC Switch 的数据库");

    // 切换语言：通知订阅者时，应用的语言已经更新，否则由此写出的文字会停留在原来的语言
    settings.update(|_, usage| usage.today_items = vec![TodayItem::Requests]).unwrap();
    let mut late = 0;
    for turn in 0..2000 {
        let next = if turn % 2 == 0 { Language::English } else { Language::Chinese };
        let watcher = std::thread::spawn({ let settings = settings.clone(); move || { while settings.get().language != next { std::hint::spin_loop(); } i18n::application() } });
        settings.update(|app, _| app.appearance.language = if turn % 2 == 0 { LanguageChoice::English } else { LanguageChoice::Chinese }).unwrap();
        late += usize::from(watcher.join().unwrap() != next);
    }
    assert_eq!(late, 0);
    settings.update(|app, _| app.appearance.language = LanguageChoice::English).unwrap();
    for _ in 0..1000 {
        if status().today[0].ends_with("requests") { break; }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(status().today[0].ends_with("requests"), "{:?}", status().today);
    drop(usage);
    let _ = std::fs::remove_dir_all(home);
}
