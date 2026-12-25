//! 虚构的用量数据，用于演示、截图与测试。同样的参数总是得到同样的结果。移植自原版 `DemoBackend.swift`，数值完全相同（由 fixtures/demo/reports.json 核对）。

use super::buckets::Calendar;
use super::client::Backend;
use super::format;
use crate::contract::{BarUnit, Millis};
use crate::sources::NameEntry;
use crate::t;
use chrono::{Days, Local, TimeZone, Timelike, Utc, Weekday};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

struct Profile {
    app: &'static str,
    model: &'static str,
    effort: &'static str,
    weight: f64,
    input: f64,
    output: f64,
}

const PROFILES: [Profile; 6] = [
    Profile { app: "claude", model: "claude-opus-5-6", effort: "xhigh", weight: 1.0, input: 5.0, output: 25.0 },
    Profile { app: "claude", model: "claude-haiku-5-5", effort: "high", weight: 0.45, input: 1.0, output: 5.0 },
    Profile { app: "claude", model: "claude-sonnet-5-6", effort: "medium", weight: 0.3, input: 3.0, output: 15.0 },
    Profile { app: "codex", model: "gpt-5-codex", effort: "high", weight: 0.25, input: 1.25, output: 10.0 },
    Profile { app: "agy", model: "gemini-4-neon", effort: "high", weight: 0.2, input: 2.0, output: 12.0 },
    Profile { app: "claude", model: "claude-opus-5-6", effort: "high", weight: 0.35, input: 5.0, output: 25.0 },
];

/// 虚构的会话：编号、工具、用量的相对大小、所用的 PROFILES 序号。次序参与计算，不可调换
const SESSIONS: [(&str, &str, f64, &[usize]); 7] =
    [("1", "claude", 1.0, &[0, 1, 5]), ("6", "claude", 0.7, &[0, 1]), ("2", "claude", 0.5, &[2, 1]), ("3", "codex", 0.9, &[3]), ("7", "claude", 0.22, &[2]), ("4", "agy", 0.8, &[4]), ("5", "claude", 0.12, &[5])];

/// 会话的名称，与 SESSIONS 的次序一致
pub fn names() -> HashMap<String, NameEntry> {
    let names = [t!("重构登录流程"), t!("性能回归排查"), t!("文档站改版"), t!("修复分页边界"), t!("数据导入脚本"), t!("图表配色方案"), t!("依赖升级")];
    SESSIONS.iter().zip(names).map(|((id, ..), name)| (id.to_string(), NameEntry { name, link: Some("https://example.com".into()) })).collect()
}

/// 某一小时内，一个会话使用一个模型的用量
#[derive(Clone)]
struct Cell {
    at: i64,
    session: &'static str,
    profile: &'static Profile,
    requests: i64,
    input: i64,
    output: i64,
    write: i64,
    read: i64,
    cost: f64,
}

impl Cell {
    fn seed(&self) -> i64 {
        self.profile.model.chars().chain(self.profile.effort.chars()).fold(0, |sum, c| (sum * 31 + i64::from(u32::from(c))) % 997)
    }
}

/// 稳定的伪随机数，0–1
fn noise(a: i64, b: i64) -> f64 {
    let mut x = (a.wrapping_mul(73_856_093) ^ b.wrapping_mul(19_349_663)) as u64;
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) % 10_000) as f64 / 10_000.0
}

/// 演示所用的日历与固定的时刻：原版写出 fixtures/demo/ 的那一刻，按整天平移到今天，因此数值与其中的相同，“当天”也总有足够的数据。
/// 每周的第一天随之平移，使各周包含同样的日子。最后一项为当地时间与原来的 UTC 时间相差的秒数
pub fn today() -> (Calendar<Local>, Millis, i64) {
    let file: Value = serde_json::from_str(include_str!("../../../fixtures/demo/clock.json")).unwrap_or_default();
    let (made, offset) = (file["now"].as_i64().unwrap_or(0) / 1000, file["offset"].as_i64().unwrap_or(0) / 1000);
    let mut calendar = Calendar { zone: Local, first_weekday: Weekday::Mon };
    let (then, today) = (Calendar { zone: Utc, first_weekday: Weekday::Mon }.local(made + offset), calendar.local(crate::demo::now() / 1000).date());
    let days = today.signed_duration_since(then.date()).num_days();
    (0..days.rem_euclid(7)).for_each(|_| calendar.first_weekday = calendar.first_weekday.succ());
    (calendar, calendar.at(today.and_time(then.time())) * 1000, days * 86_400 + offset)
}

pub struct Demo<Z> {
    calendar: Calendar<Z>,
    /// 固定的时刻。请求明细另以真正的现在为准
    now: Millis,
    /// 当地时间减去此数，即原来的 UTC 时间；以当地时间计，因此不受夏令时影响
    shift: i64,
    prices: Mutex<Vec<Value>>,
    catalog: Mutex<Value>,
}

impl<Z: TimeZone> Demo<Z> {
    pub fn new(calendar: Calendar<Z>, now: Millis, shift: i64) -> Self {
        let mut profiles: Vec<&Profile> = vec![];
        for profile in &PROFILES {
            if !profiles.iter().any(|known| known.model == profile.model) {
                profiles.push(profile);
            }
        }
        profiles.sort_by_key(|profile| profile.model);
        let price = |profile: &Profile| json!({
            "modelId": profile.model, "displayName": profile.model, "inputCostPerMillion": format::trimmed(profile.input, 4), "outputCostPerMillion": format::trimmed(profile.output, 4),
            "cacheReadCostPerMillion": format::trimmed(profile.input / 10.0, 4), "cacheCreationCostPerMillion": format::trimmed(profile.input * 1.25, 4),
        });
        let config = crate::demo::catalog_state();
        let catalog = json!({
            "source": config.config.source, "autoSyncEnabled": config.config.auto_sync, "includeCommonModels": config.config.include_common, "selectedModelKeys": config.config.selected,
            "excludedCommonModelKeys": config.config.excluded, "lastSyncAt": config.last_sync, "lastSyncError": null,
        });
        Demo { calendar, now, shift, prices: Mutex::new(profiles.into_iter().map(price).collect()), catalog: Mutex::new(catalog) }
    }

    fn cells(&self, args: &Value) -> Vec<Cell> {
        let end = args["endDate"].as_i64().unwrap_or(self.now / 1000);
        let earliest = self.calendar.at(self.calendar.local(end) - Days::new(200));
        let start = args["startDate"].as_i64().unwrap_or(0).max(earliest);
        let (app, model, chosen) = (args["appType"].as_str(), args["model"].as_str(), args["sessionId"].as_str());
        let (mut cells, mut last) = (vec![], i64::MIN);
        for at in (self.calendar.floor(start, BarUnit::Hour)..=end).step_by(3600) {
            let local = self.calendar.local(at);
            let hour = (local.and_utc().timestamp() - self.shift).div_euclid(3600);
            // 夏令时结束时重复的一小时只计一次
            if (2..9).contains(&local.hour()) || hour <= last {
                continue;
            }
            last = hour;
            for (place, (session, _, weight, models)) in SESSIONS.iter().enumerate().filter(|(_, session)| chosen.is_none_or(|id| id == session.0)) {
                for index in *models {
                    let profile = &PROFILES[*index];
                    if app.is_some_and(|app| app != profile.app) || model.is_some_and(|model| model != profile.model) {
                        continue;
                    }
                    let (index, place) = (*index as i64, place as i64);
                    let (n, daily) = (noise(hour, index * 11 + place), noise(hour / 24, index + place * 7 + 50));
                    let requests = (n * 26.0 * profile.weight * weight * (0.4 + daily)) as i64;
                    if daily <= 0.2 || requests <= 0 {
                        continue;
                    }
                    let (input, output, write, read) = (requests * 60, requests * (300.0 + 500.0 * n) as i64, requests * 2_400, requests * (60_000.0 + 60_000.0 * daily) as i64);
                    let cost = (input as f64 * profile.input + output as f64 * profile.output + write as f64 * profile.input * 1.25 + read as f64 * profile.input / 10.0) / 1e6;
                    cells.push(Cell { at, session, profile, requests, input, output, write, read, cost });
                }
            }
        }
        cells
    }

    fn bucket(&self, at: i64, args: &Value) -> String {
        let hourly = args["hourly"].as_bool().unwrap_or(false);
        self.calendar.local(at).format(if hourly { "%Y-%m-%dT%H" } else { "%Y-%m-%d" }).to_string()
    }

    fn timing(&self, args: &Value) -> Value {
        // 每个模型与 effort 各有固定的速度，合计由各项得出
        let row = |level: &str, key: Vec<String>, cells: &[Cell]| {
            let requests = sum(cells, |cell| cell.requests).max(1);
            let average = |value: fn(i64) -> i64| sum(cells, |cell| value(cell.seed()) * cell.requests) / requests;
            json!({
                "level": level, "key": key, "speedOutputTokens": sum(cells, |cell| cell.output), "speedDurationMs": sum(cells, |cell| cell.output * (11 + cell.seed() % 7)),
                "firstTokenMs": average(|seed| 1300 + seed % 9 * 130), "firstTokenSamples": requests, "durationMs": average(|seed| 7000 + seed % 7 * 900), "durationSamples": requests, "estimated": true,
            })
        };
        let all = self.cells(args);
        let mut rows = vec![row("total", vec![], &all)];
        type Key<'a> = Box<dyn Fn(&Cell) -> Vec<String> + 'a>;
        let levels: [(&str, Key); 5] = [
            ("bucket", Box::new(|cell| vec![self.bucket(cell.at, args)])),
            ("app", Box::new(|cell| vec![cell.profile.app.into()])),
            ("model", Box::new(|cell| vec![cell.profile.app.into(), cell.profile.model.into()])),
            ("session", Box::new(|cell| vec![cell.session.into()])),
            ("effort", Box::new(|cell| vec![cell.profile.app.into(), cell.profile.model.into(), cell.profile.effort.into()])),
        ];
        for (level, key) in levels {
            rows.extend(grouped(all.clone(), key).into_iter().map(|(key, cells)| row(level, key, &cells)));
        }
        rows.into()
    }

    fn log(&self, index: i64) -> Value {
        let profile = &PROFILES[(noise(index, 7) * PROFILES.len() as f64) as usize];
        let (output, input, write, read) = ((80.0 + 1800.0 * noise(index, 1)) as i64, 54, (4_000.0 * noise(index, 2)) as i64, (120_000.0 + 200_000.0 * noise(index, 3)) as i64);
        let costs = [f64::from(input) * profile.input / 1e6, output as f64 * profile.output / 1e6, read as f64 * profile.input / 1e7, write as f64 * profile.input * 1.25 / 1e6];
        json!({
            "requestId": format!("demo-{index}"), "appType": profile.app, "model": profile.model, "reasoningEffort": profile.effort, "costMultiplier": "1", "inputTokens": input, "freshInputTokens": input,
            "outputTokens": output, "cacheReadTokens": read, "cacheCreationTokens": write, "inputCostUsd": costs[0], "outputCostUsd": costs[1], "cacheReadCostUsd": costs[2], "cacheCreationCostUsd": costs[3],
            "totalCostUsd": costs.iter().fold(0.0, |sum, cost| sum + cost), "latencyMs": output * 14 + 1500, "firstTokenMs": 1500, "statusCode": 200, "createdAt": crate::demo::now() / 1000 - index * 97, "dataSource": "session_log",
        })
    }

    fn logs(&self, args: &Value) -> Value {
        let (filters, page, size) = (&args["filters"], args["page"].as_u64().unwrap_or(0) as usize, args["pageSize"].as_u64().unwrap_or(20) as usize);
        // 条数与同一范围的统计一致
        let cells = self.cells(filters);
        let total = sum(&cells, |cell| cell.requests);
        let kinds: BTreeSet<(&str, &str)> = cells.iter().map(|cell| (cell.profile.model, cell.profile.effort)).collect();
        let fits = |row: &Value| kinds.contains(&(row["model"].as_str().unwrap_or_default(), row["reasoningEffort"].as_str().unwrap_or_default()));
        let wanted = size.min((total as usize).saturating_sub(page * size));
        // 每六条左右有一条属于某一模型；有上限，不会无休止地取下去
        let rows: Vec<Value> = (0..(total + 100) * 20).map(|index| self.log(index)).filter(fits).skip(page * size).take(wanted).collect();
        json!({ "total": total, "data": rows })
    }
}

fn sum(cells: &[Cell], value: impl Fn(&Cell) -> i64) -> i64 {
    cells.iter().map(value).sum()
}

fn grouped<K: Ord>(cells: Vec<Cell>, key: impl Fn(&Cell) -> K) -> BTreeMap<K, Vec<Cell>> {
    let mut groups = BTreeMap::<K, Vec<Cell>>::new();
    for cell in cells {
        groups.entry(key(&cell)).or_default().push(cell);
    }
    groups
}

fn summary(cells: &[Cell]) -> Value {
    let (input, output, write, read) = (sum(cells, |cell| cell.input), sum(cells, |cell| cell.output), sum(cells, |cell| cell.write), sum(cells, |cell| cell.read));
    json!({
        "totalRequests": sum(cells, |cell| cell.requests), "totalCost": cells.iter().fold(0.0, |sum, cell| sum + cell.cost), "totalInputTokens": input, "totalOutputTokens": output,
        "totalCacheCreationTokens": write, "totalCacheReadTokens": read, "realTotalTokens": input + output + write + read,
    })
}

impl<Z: TimeZone + Send + Sync> Backend for Demo<Z>
where
    Z::Offset: Send + Sync,
{
    fn call(&self, command: &str, args: Value) -> Result<Value, String> {
        let prices = || self.prices.lock().unwrap();
        Ok(match command {
            "get_usage_summary" => summary(&self.cells(&args)),
            "get_usage_summary_by_app" => grouped(self.cells(&args), |cell| cell.profile.app).into_iter().map(|(app, cells)| json!({ "appType": app, "summary": summary(&cells) })).collect(),
            "get_usage_first_date" => self.calendar.local(self.now / 1000 - 200 * 86_400).format("%Y-%m-%d").to_string().into(),
            "get_model_stats" => {
                let row = |(model, cells): (&str, Vec<Cell>)| {
                    let total = summary(&cells);
                    json!({ "model": model, "totalTokens": total["realTotalTokens"], "totalCost": total["totalCost"] })
                };
                grouped(self.cells(&args), |cell| cell.profile.model).into_iter().map(row).collect()
            }
            "get_session_stats" => {
                let row = |(id, cells): (&str, Vec<Cell>)| {
                    let total = summary(&cells);
                    json!({
                        "sessionId": id, "appType": cells[0].profile.app, "requestCount": total["totalRequests"], "totalTokens": total["realTotalTokens"], "totalCost": total["totalCost"],
                        "cacheReadTokens": total["totalCacheReadTokens"], "cacheableInputTokens": sum(&cells, |cell| cell.input + cell.write + cell.read), "firstAt": cells[0].at, "lastAt": cells[cells.len() - 1].at,
                    })
                };
                grouped(self.cells(&args), |cell| cell.session).into_iter().map(row).collect()
            }
            "get_usage_slices" => {
                let key = |cell: &Cell| format!("{}|{}|{}|{}", self.bucket(cell.at, &args), cell.profile.app, cell.profile.model, cell.profile.effort);
                let row = |(key, cells): (String, Vec<Cell>)| {
                    let (total, profile) = (summary(&cells), cells[0].profile);
                    json!({
                        "bucket": key.split('|').next(), "appType": profile.app, "model": profile.model, "reasoningEffort": profile.effort, "requestCount": total["totalRequests"], "totalTokens": total["realTotalTokens"],
                        "freshInputTokens": total["totalInputTokens"], "outputTokens": total["totalOutputTokens"], "cacheReadTokens": total["totalCacheReadTokens"], "cacheCreationTokens": total["totalCacheCreationTokens"],
                        "totalCost": total["totalCost"],
                    })
                };
                grouped(self.cells(&args), key).into_iter().map(row).collect()
            }
            "get_usage_timing" => self.timing(&args),
            "get_request_logs" => self.logs(&args),
            "get_model_pricing" => prices().clone().into(),
            "update_model_pricing" => {
                let mut prices = prices();
                prices.retain(|row| row["modelId"] != args["modelId"]);
                prices.push(json!({
                    "modelId": args["modelId"], "displayName": args["displayName"], "inputCostPerMillion": args["inputCost"], "outputCostPerMillion": args["outputCost"],
                    "cacheReadCostPerMillion": args["cacheReadCost"], "cacheCreationCostPerMillion": args["cacheCreationCost"],
                }));
                Value::Null
            }
            "delete_model_pricing" => {
                prices().retain(|row| row["modelId"] != args["modelId"]);
                Value::Null
            }
            "get_models_dev_sync_config" => json!({ "config": *self.catalog.lock().unwrap(), "configPath": crate::demo::pricing().file }),
            "save_models_dev_sync_config" => {
                *self.catalog.lock().unwrap() = args["config"].clone();
                Value::Null
            }
            "record_models_dev_sync_result" => 0.into(),
            "sync_session_usage" | "rebuild_codex_usage" => json!({ "imported": 12, "skipped": 0, "filesScanned": 86, "suspectedDuplicates": 0, "deferredFiles": 0, "errors": [] }),
            "import_cc_switch" => json!({ "requests": 1200, "dailyRollups": 90, "pricing": 40, "syncedFiles": 300 }),
            "maintain" => json!({ "pruned": 0 }),
            _ => return Err(t!("演示数据不支持 {0}", command)),
        })
    }
}
