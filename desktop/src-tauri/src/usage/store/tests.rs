//! 操作、定时与自动更新，移植自原版的 `tests/usage/main.swift`。时刻由测试给出，联网与数据库均为内存中的替代。

use super::*;
use crate::settings::{defaults, usage_defaults};
use crate::usage::client::Backend;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI64, Ordering};
use tauri::async_runtime::block_on;

/// 与 core/ 的 model_pricing.rs 相同规则的内存实现
#[derive(Default)]
struct Memory(Mutex<Records>);

#[derive(Default)]
struct Records {
    config: Value,
    /// 依次取用的设置：模拟下载期间发生的改动
    script: VecDeque<Value>,
    rows: Value,
    recorded: Vec<Value>,
    updates: Vec<Value>,
    saved: Vec<Value>,
    calls: Vec<String>,
    retained: Vec<i64>,
    reject: bool,
    failing: Vec<&'static str>,
    first: Option<&'static str>,
    /// 扫描期间的状态：syncing 与 first_scan
    status: Option<watch::Receiver<Arc<UsageStatus>>>,
    scanning: Vec<(bool, bool)>,
}

impl Backend for Arc<Memory> {
    fn call(&self, command: &str, args: Value) -> Result<Value, String> {
        let r = &mut *lock(&self.0);
        // 今日用量随时会读取，不计
        if command != "get_usage_summary" {
            r.calls.push(command.into());
        }
        if r.failing.contains(&command) {
            return Err("失败".into());
        }
        Ok(match command {
            "get_models_dev_sync_config" => {
                if let Some(next) = r.script.pop_front() {
                    r.config = next;
                }
                json!({ "config": r.config, "configPath": "/tmp/model-pricing.json" })
            }
            "save_models_dev_sync_config" => {
                r.config = args["config"].clone();
                r.saved.push(r.config.clone());
                Value::Null
            }
            "record_models_dev_sync_result" => {
                r.recorded.push(args.clone());
                if r.reject || args["expectedSource"] != r.config["source"] {
                    return Ok(Value::Null);
                }
                let result = &args["result"];
                if result["status"] == "success" {
                    r.config["lastSyncAt"] = result["syncedAt"].clone();
                    r.config["lastSyncError"] = Value::Null;
                    return Ok(result["entries"].as_array().unwrap().len().into());
                }
                r.config["lastSyncError"] = result["error"].clone();
                0.into()
            }
            "get_model_pricing" => r.rows.clone(),
            "update_model_pricing" => { r.updates.push(args); Value::Null }
            "maintain" => { r.retained.push(args["retainDays"].as_i64().unwrap()); json!({ "pruned": 0 }) }
            "get_usage_first_date" => r.first.into(),
            "get_model_stats" => json!([]),
            "import_cc_switch" => json!({ "requests": 1200, "dailyRollups": 90, "pricing": 40, "syncedFiles": 300 }),
            "rebuild_codex_usage" => json!({ "imported": 5, "skipped": 0, "filesScanned": 3, "suspectedDuplicates": 1, "deferredFiles": 2, "errors": [] }),
            "sync_session_usage" => {
                let seen = r.status.as_ref().map(|status| { let status = status.borrow(); (status.syncing, status.first_scan) });
                r.scanning.extend(seen);
                json!({ "imported": 1200, "skipped": 0, "filesScanned": 3, "suspectedDuplicates": 0, "deferredFiles": 0, "errors": [] })
            }
            "get_usage_summary" => json!({ "totalRequests": 3, "totalCost": "1.5", "totalInputTokens": 100, "totalOutputTokens": 1, "totalCacheCreationTokens": 0, "totalCacheReadTokens": 300, "realTotalTokens": 12_345 }),
            _ => Value::Null,
        })
    }
}

impl Memory {
    fn get<T>(&self, read: impl FnOnce(&Records) -> T) -> T {
        read(&lock(&self.0))
    }

    fn set(&self, change: impl FnOnce(&mut Records)) {
        change(&mut lock(&self.0));
    }

    fn entries(&self, key: &str) -> Vec<String> {
        self.get(|r| r.recorded.last().unwrap()["result"]["entries"].as_array().unwrap().iter().map(|entry| entry[key].as_str().unwrap().into()).collect())
    }
}

/// 假想的网络，记下访问过的网址
struct Network {
    urls: Mutex<Vec<String>>,
    /// 没有的为离线
    data: Mutex<Option<Value>>,
}

impl Network {
    fn new() -> Arc<Self> {
        let data = json!({
            "openai": { "models": { "gpt-5": { "name": "GPT-5", "release_date": "2025-08-01", "cost": { "input": 1, "output": 2 } } } },
            "relay": { "models": { "custom-model": { "name": "Custom Model", "release_date": "2025-07-01", "cost": { "input": 0.5, "output": 1 } } } },
        });
        Arc::new(Network { urls: Mutex::default(), data: Mutex::new(Some(data)) })
    }

    fn offline() -> Arc<Self> {
        let network = Self::new();
        *lock(&network.data) = None;
        network
    }

    fn fetch(self: &Arc<Self>) -> Fetch {
        let this = self.clone();
        Arc::new(move |url| {
            lock(&this.urls).push(url.into());
            let data = lock(&this.data).clone().ok_or("offline")?;
            Ok(if url.contains("open.er-api.com") { br#"{"result":"success","rates":{"CNY":6.6}}"#.to_vec() } else { data.to_string().into_bytes() })
        })
    }

    fn count(&self) -> usize {
        lock(&self.urls).len()
    }
}

fn config(change: Value) -> Value {
    let mut config = json!({ "source": "models.dev", "autoSyncEnabled": true, "includeCommonModels": true, "selectedModelKeys": ["relay/custom-model"], "excludedCommonModelKeys": [], "lastSyncAt": null, "lastSyncError": null });
    change.as_object().unwrap().iter().for_each(|(key, value)| config[key] = value.clone());
    config
}

const CLOCK: Millis = 1_790_000_000_000;

/// 一套用量，时钟由测试拨动
struct Bench {
    usage: Arc<Usage>,
    memory: Arc<Memory>,
    network: Arc<Network>,
    clock: Arc<AtomicI64>,
}

impl Bench {
    fn new(settings: UsageSettings, change: Value) -> Self {
        Self::at(settings, change, Paths::demo())
    }

    fn at(settings: UsageSettings, change: Value, paths: Paths) -> Self {
        let (memory, network, clock) = (Arc::new(Memory::default()), Network::new(), Arc::new(AtomicI64::new(CLOCK)));
        memory.set(|r| (r.config, r.rows, r.first) = (config(change), json!([]), Some("2026-01-01")));
        let now = clock.clone();
        let usage = Usage::build(Parts {
            client: Ok(Client(Arc::new(memory.clone()))),
            settings: Arc::new(Store::memory(defaults(), settings)),
            paths,
            demo: false,
            fetch: network.fetch(),
            calendar: Calendar::current(),
            clock: Box::new(move || now.load(Ordering::Relaxed)),
            worker: None,
            prune_delay: 3000,
        }, None);
        memory.set(|r| r.calls.clear());
        Bench { usage, memory, network, clock }
    }

    fn pass(&self, time: Millis) {
        self.clock.fetch_add(time, Ordering::Relaxed);
    }

    fn settings(&self) -> UsageSettings {
        self.usage.settings.get().usage.clone()
    }

    fn change(&self, change: impl FnOnce(&mut UsageSettings)) {
        self.usage.settings.update(|_, usage| change(usage)).unwrap();
        self.usage.apply_settings();
    }

    fn status(&self) -> Arc<UsageStatus> {
        self.usage.status.get()
    }

    /// 等到自动更新结束
    fn settle(&self) {
        for _ in 0..5000 {
            std::thread::sleep(Duration::from_millis(2));
            if self.usage.inner().busy.is_empty() {
                return;
            }
        }
        panic!("{:?}", self.usage.inner().busy);
    }
}

// ───────────── 目录的同步 ─────────────

#[test]
fn catalog_sync() {
    let memory = Arc::new(Memory::default());
    let client = Client(Arc::new(memory.clone()));
    let run = |network: &Arc<Network>, force: bool| catalog::sync(&client, &network.fetch(), || CLOCK, force);
    let skipped = |synced_at: Option<Millis>| Ok(catalog::Outcome { skipped: true, synced_at, ..Default::default() });
    let reset = |change: Value| memory.set(|r| *r = Records { config: config(change), rows: json!([]), ..Default::default() });

    let network = Network::new();
    reset(json!({ "autoSyncEnabled": false }));
    assert_eq!((run(&network, false), network.count()), (skipped(None), 0), "关闭自动同步时不联网");
    let recent = CLOCK - 6 * HOUR + MINUTE;
    reset(json!({ "lastSyncAt": recent }));
    assert_eq!((run(&network, false), network.count(), memory.get(|r| r.recorded.len())), (skipped(Some(recent)), 0, 0), "未到间隔时不联网");

    reset(json!({}));
    assert_eq!(run(&network, false), Ok(catalog::Outcome { skipped: false, imported: 2, changed: 2, synced_at: Some(CLOCK) }));
    assert_eq!((memory.entries("modelId"), memory.entries("inputCostPerMillion")), (vec!["gpt-5".into(), "custom-model".into()], vec!["1".into(), "0.5".into()]), "写入常用与手动选择的模型");
    memory.get(|r| {
        assert_eq!((r.recorded.len(), &r.recorded[0]["force"], &r.recorded[0]["result"]["syncedAt"]), (1, &json!(false), &json!(CLOCK)));
        assert!(!r.calls.iter().any(|call| call == "get_model_pricing"), "价格齐全时不读取已有价格");
    });

    for network in [Network::new(), Network::offline()] {
        reset(json!({}));
        memory.set(|r| r.reject = true);
        assert_eq!((run(&network, false), memory.get(|r| r.recorded.len())), (skipped(None), 1), "写入时已过期，只提交一次");
    }
    reset(json!({}));
    memory.set(|r| r.script = [config(json!({})), config(json!({ "autoSyncEnabled": false, "lastSyncAt": 123 }))].into());
    assert_eq!((run(&network, false), memory.get(|r| r.recorded.len())), (skipped(Some(123)), 0), "下载期间关闭了自动同步，不写入");
    memory.set(|r| r.script = [config(json!({})), config(json!({ "includeCommonModels": false }))].into());
    assert!(run(&network, false).is_ok());
    assert_eq!(memory.entries("modelId"), ["custom-model"], "采用下载期间改动后的选择");
    reset(json!({ "autoSyncEnabled": false, "includeCommonModels": false, "lastSyncAt": CLOCK }));
    assert!(!run(&network, true).unwrap().skipped, "手动同步不受开关与间隔限制");
    assert_eq!((memory.get(|r| r.recorded[0]["force"].clone()), memory.entries("modelId")), (json!(true), vec!["custom-model".to_string()]));

    reset(json!({ "lastSyncAt": 123 }));
    let reason = "无法从 models.dev 获取数据：offline";
    assert_eq!(run(&Network::offline(), false), Err(reason.into()));
    memory.get(|r| assert_eq!((&r.recorded[0]["result"], &r.config["lastSyncAt"]), (&json!({ "status": "failure", "error": reason }), &json!(123)), "记录错误，保留上次成功的时间"));

    let info = Network::new();
    *lock(&info.data) = Some(json!({ "data": [
        { "id": "glm-5", "owned_by": "zhipu", "name": "GLM-5", "info": { "release_date": "2026-02-12" }, "prices": [{ "currency": "USD", "unit": "1M_tokens", "input": 1, "output": 3.2 }] },
        { "id": "custom-info", "owned_by": "relay", "name": "Custom Info", "info": { "release_date": "2026-01-01" }, "prices": [{ "currency": "USD", "unit": "1M_tokens", "input": 0.4, "output": 0.8 }] },
    ] }));
    reset(json!({ "source": "modelinfo.dev", "selectedModelKeys": ["modelinfo:relay/custom-info"] }));
    memory.set(|r| r.rows = json!([{ "modelId": "glm-5", "displayName": "GLM-5", "inputCostPerMillion": "9", "outputCostPerMillion": "9", "cacheReadCostPerMillion": "0.2", "cacheCreationCostPerMillion": "0.3" }]));
    assert!(run(&info, false).is_ok());
    assert!(info.count() == 2 && lock(&info.urls).iter().all(|url| url.starts_with("https://modelinfo.dev/")));
    assert_eq!((memory.entries("modelId"), memory.entries("cacheReadCostPerMillion"), memory.entries("cacheCreationCostPerMillion")), (vec!["glm-5".into(), "custom-info".into()], vec!["0.2".into(), "0".into()], vec!["0.3".into(), "0".into()]), "沿用未公布的缓存价格");

    for network in [Network::new(), Network::offline()] {
        reset(json!({}));
        memory.set(|r| r.script = [config(json!({})), config(json!({ "source": "modelinfo.dev", "lastSyncAt": 999 }))].into());
        assert_eq!((run(&network, false), memory.get(|r| r.recorded.len())), (skipped(Some(999)), 0), "下载期间更换了目录，不写入");
    }
}

// ───────────── 自动更新 ─────────────

/// 未经用户开启不得联网；失败后等待一小时再试
#[test]
fn updates_run_only_when_wanted() {
    let bench = Bench::new(UsageSettings { currency: Currency::Cny, ..usage_defaults() }, json!({ "autoSyncEnabled": false, "selectedModelKeys": [] }));
    let (usage, network) = (&bench.usage, &bench.network);
    usage.update_due();
    assert_eq!((network.count(), bench.memory.get(|r| r.calls.clone())), (0, vec!["get_models_dev_sync_config".to_string()]), "均未开启时不联网");
    usage.update_due();
    assert_eq!(bench.memory.get(|r| r.calls.len()), 1, "五分钟内不重复读取设置");

    // 用户开启自动汇率：随即取一次，失败时说明
    let data = lock(&network.data).take();
    bench.change(|usage| usage.rate_source = RateSource::Auto);
    bench.settle();
    assert_eq!((network.count(), bench.status().rate.problem.as_deref()), (2, Some("自动获取失败，暂用手动填写的汇率或预设汇率。")), "依次尝试两个来源");
    usage.update_due();
    assert_eq!(network.count(), 4);
    usage.update_due();
    assert_eq!((network.count(), bench.settings().rate_fetched_at), (4, None), "自动更新失败后等待一小时，不改动设置");

    bench.pass(HOUR + 1000);
    *lock(&network.data) = data;
    bench.memory.set(|r| r.config = config(json!({})));
    let before = bench.status().revision;
    usage.update_due();
    let status = bench.status();
    assert_eq!((bench.settings().rate(Currency::Cny), status.money.rate, status.rate.provider.as_deref(), status.rate.fetched_at, status.rate.problem.as_deref()), (6.6, 6.6, Some("open.er-api.com"), Some(usage.now()), None), "更新汇率");
    assert_eq!((bench.memory.get(|r| r.recorded.len()), status.revision), (1, before + 2), "同步价格；汇率与价格各使界面重新取数一次");
    assert_eq!(usage.catalog.get().last_sync, Some(usage.now()));

    let count = network.count();
    bench.pass(10 * MINUTE);
    usage.update_due();
    assert_eq!(network.count(), count, "未到间隔时不联网");
    bench.pass(6 * HOUR);
    *lock(&network.data) = None;
    usage.update_due();
    assert_eq!((bench.memory.get(|r| r.recorded.len()), usage.catalog.get().problem.as_deref()), (2, Some("无法从 models.dev 获取数据：offline")), "记录失败");
    let count = network.count();
    bench.pass(10 * MINUTE);
    usage.update_due();
    assert_eq!(network.count(), count, "失败后等待一小时");
}

// ───────────── 扫描 ─────────────

#[test]
fn scans() {
    let bench = Bench::new(usage_defaults(), json!({ "autoSyncEnabled": false }));
    let usage = &bench.usage;
    let first = bench.status();
    assert_eq!((first.revision, first.available, first.last_sync, first.today.clone()), (1, true, None, vec!["$1.50".to_string()]));
    assert_eq!(usage.today(), Some(Today { cost: 1.5, tokens: 12_345, requests: 3, hit_rate: Some(0.75) }));

    let report = block_on(usage.sync()).unwrap();
    assert_eq!((report.imported, report.files), (1200, 3));
    let status = bench.status();
    assert_eq!((status.revision, status.syncing, status.first_scan, status.last_sync, status.last_result.clone()), (2, false, false, Some(CLOCK), Some(report)));
    bench.settle();
    let calls = |bench: &Bench| bench.memory.get(|r| r.calls.iter().filter(|call| *call == "maintain" || *call == "sync_session_usage").cloned().collect::<Vec<_>>());
    assert_eq!(calls(&bench), ["maintain", "sync_session_usage"], "每天首次扫描前维护一次");
    block_on(usage.sync()).unwrap();
    assert_eq!(calls(&bench).len(), 3, "当天不再维护");
    bench.pass(24 * HOUR);
    block_on(usage.sync()).unwrap();
    assert_eq!(calls(&bench).len(), 5);

    bench.memory.set(|r| r.failing = vec!["sync_session_usage"]);
    let error = block_on(usage.sync()).unwrap_err();
    assert_eq!((error.message.as_str(), bench.status().problem.as_deref(), bench.status().syncing), ("同步失败：失败", Some("同步失败：失败"), false));
    bench.memory.set(|r| r.failing.clear());
    block_on(usage.sync()).unwrap();
    assert_eq!(bench.status().problem, None);
}

/// 尚无数据时先取得价格，扫描之后随即汇总旧的明细
#[test]
fn the_first_scan() {
    let bench = Bench::new(usage_defaults(), json!({}));
    bench.memory.set(|r| (r.first, r.status) = (None, Some(bench.usage.status())));
    block_on(bench.usage.sync()).unwrap();
    bench.memory.set(|r| r.first = Some("2026-01-01"));
    block_on(bench.usage.sync()).unwrap();
    assert_eq!(bench.memory.get(|r| r.scanning.clone()), [(true, true), (true, false)]);
    assert_eq!((bench.status().syncing, bench.status().first_scan), (false, false));
    bench.settle();
    let calls: Vec<String> = bench.memory.get(|r| r.calls.iter().filter(|call| !call.contains("config")).cloned().collect());
    assert_eq!(calls, ["maintain", "get_usage_first_date", "record_models_dev_sync_result", "sync_session_usage", "maintain", "get_usage_first_date", "sync_session_usage"]);
}

/// 到时间才扫描；打开用量页时较密，刚扫描过的不再立即扫描
#[test]
fn schedule() {
    let bench = Bench::new(usage_defaults(), json!({ "autoSyncEnabled": false }));
    let (usage, count) = (&bench.usage, || bench.memory.get(|r| r.calls.iter().filter(|call| *call == "sync_session_usage").count()));
    usage.schedule(true);
    usage.tick();
    assert_eq!(count(), 1, "启动时扫描一次");
    bench.pass(9 * MINUTE);
    usage.tick();
    assert_eq!((count(), usage.until_next()), (1, Duration::from_secs(60)), "后台每十分钟一次，但至多等待一分钟便再核对");
    bench.pass(MINUTE);
    usage.tick();
    assert_eq!(count(), 2);
    bench.pass(30_000);
    usage.set_viewer("main", true);
    usage.tick();
    assert_eq!(count(), 2, "刚扫描过的，打开时不再立即扫描");
    bench.pass(MINUTE);
    usage.set_viewer("panel", true);
    usage.tick();
    assert_eq!(count(), 3, "用量页打开时每分钟一次");
    usage.set_viewer("main", false);
    bench.pass(MINUTE);
    usage.tick();
    assert_eq!(count(), 4, "仍有一个窗口显示用量");
    usage.set_viewer("panel", false);
    bench.pass(9 * MINUTE);
    usage.tick();
    assert_eq!(count(), 4);
    usage.set_viewer("main", true);
    usage.tick();
    assert_eq!(count(), 5, "隔得较久的，打开时立即扫描");

    bench.change(|usage| usage.auto_sync = false);
    bench.pass(HOUR);
    usage.tick();
    bench.settle();
    assert_eq!(count(), 5, "关闭后不再自动扫描");
    assert!(usage.inner().next_upkeep > Some(usage.now()), "汇率与价格仍按各自的间隔更新");
    bench.change(|usage| (usage.auto_sync, usage.refresh_interval) = (true, 5));
    bench.pass(5000);
    usage.tick();
    assert_eq!(count(), 6);
    bench.pass(-24 * HOUR);
    usage.tick();
    bench.pass(5000);
    usage.tick();
    assert_eq!(count(), 7, "系统时间被拨回之后");
}

/// 缩短保留天数后随即清理，逐级调整时只取最后的值；延长时不清理
#[test]
fn shorter_retention_prunes() {
    let bench = Bench::new(UsageSettings { auto_sync: false, ..usage_defaults() }, json!({ "autoSyncEnabled": false }));
    let (usage, retained) = (&bench.usage, || bench.memory.get(|r| r.retained.clone()));
    let before = bench.status().revision;
    bench.change(|usage| usage.retain_days = 20);
    bench.pass(2000);
    bench.change(|usage| usage.retain_days = 10);
    bench.pass(2000);
    usage.tick();
    assert!(retained().is_empty(), "仍在调整");
    bench.pass(1000);
    usage.tick();
    assert_eq!((retained(), bench.status().revision, bench.status().syncing), (vec![10], before + 1, false));
    bench.change(|usage| usage.retain_days = 40);
    bench.pass(MINUTE);
    usage.tick();
    assert_eq!(retained(), [10]);
    // 清理失败时说明，此后扫描时再试
    bench.memory.set(|r| r.failing = vec!["maintain"]);
    bench.change(|usage| usage.retain_days = 5);
    bench.pass(MINUTE);
    usage.tick();
    assert_eq!(bench.status().problem.as_deref(), Some("同步失败：失败"));
    bench.memory.set(|r| r.failing.clear());
    block_on(usage.sync()).unwrap();
    assert_eq!(retained(), [10, 5]);
}

#[test]
fn today_follows_the_settings_and_the_date() {
    let bench = Bench::new(usage_defaults(), json!({ "autoSyncEnabled": false }));
    bench.change(|usage| (usage.currency, usage.today_items) = (Currency::Cny, vec![TodayItem::Tokens, TodayItem::Cost]));
    let status = bench.status();
    assert_eq!((status.today.clone(), status.money.symbol.as_str(), status.revision), (vec!["12.3K Tokens".to_string(), "¥10.20".into()], "¥", 2), "币种改变时重新取数");
    bench.change(|usage| usage.today_items = vec![TodayItem::Requests, TodayItem::HitRate]);
    assert_eq!((bench.status().today.clone(), bench.status().revision), (vec!["3 次请求".to_string(), "缓存命中 75.0%".into()], 2), "只改文字的不必重新取数");
    bench.change(|usage| usage.today_items = vec![]);
    assert!(bench.status().today.is_empty());
    let day = bench.usage.inner().today_on;
    bench.pass(24 * HOUR);
    bench.usage.tick();
    assert_eq!(bench.usage.inner().today_on, day.and_then(|day| day.succ_opt()));
}

// ───────────── 导入与重建 ─────────────

#[test]
fn import_and_rebuild() {
    let home = std::env::temp_dir().join(format!("sessions-helper-usage-{}", uuid::Uuid::new_v4()));
    let folder = home.join(".cc-switch");
    std::fs::create_dir_all(&folder).unwrap();
    let bench = Bench::at(usage_defaults(), json!({ "autoSyncEnabled": false }), Paths { data: home.join("data"), phone: PathBuf::new(), home: home.clone() });
    let usage = &bench.usage;
    assert!(!bench.status().cc_switch, "没有数据库时不可导入");
    std::fs::write(folder.join("cc-switch.db"), "").unwrap();
    usage.set_viewer("main", true);
    assert!(bench.status().cc_switch);

    let before = bench.status().revision;
    let result = block_on(usage.import_cc_switch()).unwrap();
    assert_eq!((result, bench.status().revision, bench.status().job), (CcSwitchResult { requests: 1200, days: 90, pricing: 40, files: 300, offer: vec![] }, before + 1, None), "没有设置文件时不询问");
    assert_eq!(block_on(usage.adopt_cc_switch()).unwrap_err().code, ErrorCode::NotFound);
    std::fs::write(folder.join("settings.json"), r#"{"usageDisplay":{"currency":"EUR","trendChartType":"area"}}"#).unwrap();
    assert_eq!(block_on(usage.import_cc_switch()).unwrap().offer, ["币种：EUR · 欧元", "趋势图样式：曲线面积图"]);
    block_on(usage.adopt_cc_switch()).unwrap();
    assert_eq!((bench.settings().currency, bench.settings().trend_chart, bench.status().money.currency), (Currency::Eur, TrendChart::Area, Currency::Eur), "沿用");
    assert_eq!(block_on(usage.adopt_cc_switch()).unwrap_err().code, ErrorCode::NotFound, "沿用后不再询问");
    assert!(block_on(usage.import_cc_switch()).unwrap().offer.is_empty());

    let rebuilt = block_on(usage.rebuild_codex()).unwrap();
    assert_eq!((rebuilt.imported, rebuilt.duplicates, rebuilt.deferred), (5, 1, 2));
    bench.memory.set(|r| r.failing = vec!["import_cc_switch", "rebuild_codex_usage"]);
    let before = bench.status().revision;
    assert_eq!(block_on(usage.import_cc_switch()).unwrap_err().message, "导入失败：失败");
    assert_eq!(bench.status().revision, before);
    assert_eq!(block_on(usage.rebuild_codex()).unwrap_err().message, "Codex 用量重建失败：失败");
    assert_eq!((bench.status().revision, bench.status().job), (before + 1, None), "重建失败时原有记录可能已经清除，同样重新取数");
    std::fs::remove_dir_all(home).unwrap();
}

/// 同类操作正在进行时拒绝；备份与各项写入不同时进行
#[test]
fn operations_take_turns() {
    let bench = Bench::new(usage_defaults(), json!({ "autoSyncEnabled": false }));
    let usage = bench.usage.clone();
    block_on(async {
        let (entered, wait) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let other = usage.clone();
        let backup = tauri::async_runtime::spawn(async move { other.exclusive(move || { entered.send(()).unwrap(); released.recv().unwrap(); 7 }).await });
        tauri::async_runtime::spawn_blocking(move || wait.recv().unwrap()).await.unwrap();
        let other = usage.clone();
        let rebuild = tauri::async_runtime::spawn(async move { other.rebuild_codex().await });
        while usage.status.get().job.is_none() { tokio::task::yield_now().await; }
        assert_eq!(usage.rebuild_codex().await.unwrap_err().code, ErrorCode::Busy);
        assert_eq!(usage.import_cc_switch().await.unwrap_err().code, ErrorCode::Busy);
        assert!(!bench.memory.get(|r| r.calls.iter().any(|call| call == "rebuild_codex_usage")), "备份结束之前不得开始");
        assert_eq!(usage.status.get().job, Some(UsageJob::Rebuild));
        release.send(()).unwrap();
        assert_eq!(backup.await.unwrap(), 7);
        assert_eq!(rebuild.await.unwrap().unwrap().imported, 5);
    });
    assert_eq!(bench.status().job, None);
}

// ───────────── 定价与目录 ─────────────

#[test]
fn pricing_and_catalog() {
    let bench = Bench::new(usage_defaults(), json!({ "lastSyncAt": 5, "lastSyncError": "x" }));
    let (usage, network, memory) = (&bench.usage, &bench.network, &bench.memory);
    let state = || usage.catalog.get();
    assert_eq!((state().last_sync, state().problem.clone(), state().count), (Some(5), Some("x".into()), 0));

    // 载入：一小时内不重复，失败时再试一次
    block_on(usage.load_catalog(false)).unwrap();
    assert_eq!((network.count(), state().count, state().loading), (1, 2, false));
    block_on(usage.load_catalog(false)).unwrap();
    assert_eq!(network.count(), 1);
    block_on(usage.load_catalog(true)).unwrap();
    assert_eq!(network.count(), 2);
    bench.pass(HOUR);
    let data = lock(&network.data).take();
    let error = block_on(usage.load_catalog(false)).unwrap_err();
    assert_eq!((error.code, error.message.as_str(), network.count(), state().loading), (ErrorCode::Network, "无法从 models.dev 获取数据：offline", 4, false));
    *lock(&network.data) = data;

    let query = |text: &str| CatalogQuery { text: text.into(), provider: None, purpose: CatalogPurpose::Select, draft: None };
    let page = block_on(usage.search_catalog(query(""))).unwrap();
    assert_eq!((page.total, page.selected, page.common), (2, 2, 1));
    let draft = block_on(usage.pick_catalog(state().config.clone(), CatalogPick::Toggle { key: "openai/gpt-5".into() })).unwrap();
    assert_eq!((&draft.selected[..], &draft.excluded[..]), (&["relay/custom-model".to_string()][..], &["openai/gpt-5".to_string()][..]));

    // 保存选择时不覆盖后台写入的时间
    memory.set(|r| r.config["lastSyncAt"] = 777.into());
    let saved = block_on(usage.configure_catalog(draft.clone())).unwrap();
    assert_eq!((saved.last_sync, saved.config.excluded.len(), network.count()), (Some(777), 1, 4));

    // 更换目录后随即同步，上次同步的记录不再适用
    let moved = block_on(usage.configure_catalog(CatalogConfig { source: CatalogSource::ModelInfoDev, ..draft.clone() })).unwrap();
    memory.get(|r| assert_eq!((&r.saved.last().unwrap()["source"], &r.saved.last().unwrap()["lastSyncAt"], &r.saved.last().unwrap()["lastSyncError"]), (&json!("modelinfo.dev"), &Value::Null, &Value::Null)));
    assert_eq!((moved.config.source, moved.count), (CatalogSource::ModelInfoDev, 0));
    let wait = |least: usize| for _ in 0..5000 { if memory.get(|r| r.recorded.len()) >= least { return bench.settle(); } std::thread::sleep(Duration::from_millis(2)); };
    wait(1);
    memory.get(|r| assert_eq!(r.recorded.last().unwrap()["expectedSource"], "modelinfo.dev"));

    // 关闭后不再同步；开启后随即同步
    let off = CatalogConfig { source: CatalogSource::ModelsDev, auto_sync: false, ..draft };
    block_on(usage.configure_catalog(off.clone())).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    let records = memory.get(|r| r.recorded.len());
    let result = block_on(usage.sync_catalog()).unwrap();
    assert_eq!((result.checked, state().config.auto_sync, state().syncing, memory.get(|r| r.recorded.len())), (1, false, false, records + 1), "手动同步一次不等于开启");
    block_on(usage.configure_catalog(CatalogConfig { auto_sync: true, ..off })).unwrap();
    wait(records + 2);
    assert_eq!((memory.get(|r| r.recorded.len()), state().problem.clone()), (records + 2, None));

    // 导入与编辑价格
    block_on(usage.load_catalog(false)).unwrap();
    let before = bench.status().revision;
    assert_eq!(block_on(usage.import_catalog(vec!["openai/gpt-5".into(), "relay/custom-model".into()])).unwrap(), 2);
    memory.get(|r| assert_eq!((r.updates.len(), &r.updates[1]["modelId"], &r.updates[1]["inputCost"], &r.updates[1]["cacheReadCost"]), (2, &json!("custom-model"), &json!("0.5"), &json!("0"))));
    assert_eq!(block_on(usage.import_catalog(vec!["none".into()])).unwrap_err().code, ErrorCode::NotFound);
    let row = PricingRow { id: "x".into(), name: "X".into(), input: "1".into(), output: "2".into(), cache_read: "0".into(), cache_write: "-1".into() };
    assert_eq!(block_on(usage.save_pricing(row.clone())).unwrap_err().code, ErrorCode::Invalid);
    block_on(usage.save_pricing(PricingRow { cache_write: "0".into(), ..row })).unwrap();
    block_on(usage.delete_pricing("x")).unwrap();
    block_on(usage.reload_pricing()).unwrap();
    assert_eq!(bench.status().revision, before + 4);
    let table = block_on(usage.pricing()).unwrap();
    assert!(table.rows.is_empty() && table.file.ends_with("model-pricing.json"));
    memory.set(|r| r.failing = vec!["get_model_pricing"]);
    assert_eq!(block_on(usage.pricing()).unwrap_err().message, "加载定价数据失败：失败");
    assert_eq!(block_on(usage.reload_pricing()).unwrap_err().message, "重新加载本地定价文件失败：失败");
}

// ───────────── 演示与不可用 ─────────────

#[test]
fn demo_answers_everything() {
    let settings = Arc::new(Store::memory(defaults(), usage_defaults()));
    let usage = Usage::demo(settings.clone());
    for (range, unit) in [(UsageRange::Today, BarUnit::Hour), (UsageRange::Month, BarUnit::Day), (UsageRange::All, BarUnit::Week)] {
        let query = UsageQuery { range, app: None, session: None, metric: UsageMetric::Tokens, compact: false };
        let report = block_on(usage.report(query.clone())).unwrap();
        assert!(report.unit == unit && report.totals.requests > 20 && report.sessions.iter().all(|row| row.named && row.openable), "{unit:?}");
        // 更换指标时不再查询
        block_on(usage.report(UsageQuery { metric: UsageMetric::Speed, ..query })).unwrap();
    }
    assert_eq!(usage.inner().data.len(), 3);
    assert_eq!(block_on(usage.requests(UsageQuery { range: UsageRange::Week, app: None, session: None, metric: UsageMetric::Tokens, compact: false }, 2, 50)).unwrap().rows.len(), 50);
    let table = block_on(usage.pricing()).unwrap();
    assert_eq!((table.rows.len(), table.unpriced.len(), usage.catalog.get().count), (5, 1, 5));
    let page = block_on(usage.search_catalog(CatalogQuery { text: "opus".into(), provider: None, purpose: CatalogPurpose::Import, draft: None })).unwrap();
    assert_eq!((page.total, page.entries[0].id.as_str()), (1, "claude-opus-5-6"));
    let edited = PricingRow { input: "9".into(), ..table.rows[0].clone() };
    block_on(usage.save_pricing(edited.clone())).unwrap();
    assert!(block_on(usage.pricing()).unwrap().rows.contains(&edited));
    for _ in 0..2 { block_on(usage.sync()).unwrap(); }
    block_on(usage.rebuild_codex()).unwrap();
    block_on(usage.import_cc_switch()).unwrap();
    block_on(usage.adopt_cc_switch()).unwrap();
    block_on(usage.sync_catalog()).unwrap();
    block_on(usage.configure_catalog(usage.catalog.get().config.clone())).unwrap();
    block_on(usage.refresh_rates()).unwrap();
    assert_eq!(block_on(usage.exclusive(|| 5)), 5);
    // 币种随设置改变
    settings.update(|_, usage| usage.currency = Currency::Jpy).unwrap();
    for _ in 0..5000 {
        if usage.status.get().money.currency == Currency::Jpy { break; }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(usage.status.get().today[0].starts_with('¥'));
    // 应答手机时可能用另一种语言
    let english = block_on(i18n::answer_in(Language::English, usage.report(UsageQuery { range: UsageRange::Week, app: None, session: None, metric: UsageMetric::Tokens, compact: true }))).unwrap();
    assert_eq!(english.bars[6].label, "Today");
}

/// 演示的数值与 fixtures/demo/ 中的相同，只是平移了整天；手机的演示也由此得出
#[test]
fn demo_equals_the_fixtures() {
    let usage = Usage::demo(Arc::new(Store::memory(defaults(), usage_defaults())));
    for range in [UsageRange::Today, UsageRange::Week, UsageRange::All] {
        for metric in [UsageMetric::Tokens, UsageMetric::Cost, UsageMetric::Speed] {
            let query = UsageQuery { range: range.clone(), app: None, session: None, metric, compact: false };
            let (own, given) = (block_on(usage.report(query.clone())).unwrap(), crate::demo::report(&query));
            let values = |report: &UsageReport| report.bars.iter().map(|bar| (bar.values.clone(), bar.ratio)).collect::<Vec<_>>();
            let amounts = |report: &UsageReport| (report.totals.tokens, report.totals.requests, report.sessions.iter().map(|row| (row.id.clone(), row.figures.tokens)).collect::<Vec<_>>(), report.models.iter().map(|row| (row.name.clone(), row.figures.requests)).collect::<Vec<_>>());
            assert_eq!(amounts(&own), amounts(&given), "{range:?}");
            assert_eq!(own.bars.len(), given.bars.len());
            for ((a, x), (b, y)) in values(&own).into_iter().zip(values(&given)) {
                assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-6) && (x.unwrap_or(0.0) - y.unwrap_or(0.0)).abs() < 1e-6, "{range:?} {metric:?}");
            }
            assert!((own.end - given.end).abs() < 60_000 && (own.bars[0].at - given.bars[0].at).abs() <= HOUR, "{range:?}");
        }
    }
}

/// 用量中列出的会话多半已经关闭，同样能够打开；没有链接的除外
#[test]
fn closed_sessions_can_be_opened() {
    let home = std::env::temp_dir().join(format!("sessions-helper-links-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::write(home.join(".codex/session_index.jsonl"), "{\"id\":\"t1\",\"thread_name\":\"甲\"}\n").unwrap();
    let bench = Bench::at(usage_defaults(), json!({}), Paths { home: home.clone(), ..Paths::demo() });
    let link = |id: &str| block_on(bench.usage.session_link(id.into()));
    // 本机另设了 Codex 的文件夹时，不在此处
    if std::env::var_os("CODEX_HOME").is_none() {
        assert_eq!(link("t1").as_deref(), Some("codex://threads/t1"));
    }
    assert_eq!(link("t2"), None);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn without_a_database() {
    let settings = Arc::new(Store::memory(defaults(), usage_defaults()));
    let parts = Parts { client: Err("无法打开用量数据库：x".into()), settings, paths: Paths::demo(), demo: false, fetch: Network::new().fetch(), calendar: Calendar::current(), clock: Box::new(|| CLOCK), worker: None, prune_delay: 0 };
    let usage = Usage::build(parts, Some("无法打开用量数据库：x".into()));
    let query = UsageQuery { range: UsageRange::Week, app: None, session: None, metric: UsageMetric::Tokens, compact: false };
    assert!(!usage.status.get().available && usage.today().is_none() && usage.status.get().today.is_empty());
    for _ in 0..2 {
        assert_eq!(block_on(usage.report(query.clone())).unwrap_err().message, "读取用量失败：无法打开用量数据库：x");
        assert_eq!(block_on(usage.sync()).unwrap_err().message, "同步失败：无法打开用量数据库：x");
        assert_eq!(usage.status.get().problem.as_deref(), Some("无法打开用量数据库：x"));
    }
    usage.schedule(true);
    usage.tick();
    assert!(usage.inner().next_scan.is_none());
}
