//! 用量核心的调用：命令的名称、参数与返回值见 `core/src/commands.rs`。移植自原版 `UsageCore.swift`、`UsageTypes.swift`。
//!
//! 均会阻塞，只在后台线程调用；失败时为可以直接显示的原因，已按应用的语言写好。

use crate::contract::Millis;
use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// 执行一条命令。实现为核心库、演示数据，或测试中的内存实现
pub trait Backend: Send + Sync {
    fn call(&self, command: &str, args: Value) -> Result<Value, String>;
}

/// 核心库。整个进程共用一个数据库
pub struct Core;

impl Core {
    pub fn open(path: &Path) -> Result<Self, String> {
        usage_core::open(path).map(|()| Core)
    }
}

impl Backend for Core {
    fn call(&self, command: &str, args: Value) -> Result<Value, String> {
        usage_core::call(command, args)
    }
}

/// 金额在库中是十进制文字，个别接口给数字，一并接受
fn amount<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(text) => text.trim().parse().unwrap_or(0.0),
        other => other.as_f64().unwrap_or(0.0),
    })
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub total_requests: u64,
    #[serde(deserialize_with = "amount")]
    pub total_cost: f64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_creation_tokens: u64,
    pub total_cache_read_tokens: u64,
    /// 新增输入 + 输出 + 缓存写入 + 缓存命中
    pub real_total_tokens: u64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSummary {
    pub app_type: String,
    pub summary: Summary,
}

/// 一个会话在所选范围内的用量；时刻为秒
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStats {
    pub session_id: String,
    pub app_type: String,
    pub request_count: u64,
    pub total_tokens: u64,
    #[serde(deserialize_with = "amount")]
    pub total_cost: f64,
    pub cache_read_tokens: u64,
    pub cacheable_input_tokens: u64,
    pub first_at: i64,
    pub last_at: i64,
}

/// 一个时段内，同一工具、模型与 effort 的用量
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slice {
    /// 本地时间：2026-12-22，或按小时的 2026-12-22T21
    pub bucket: String,
    pub app_type: String,
    pub model: String,
    /// 每日合计与不支持 effort 的模型没有
    pub reasoning_effort: Option<String>,
    pub request_count: u64,
    pub total_tokens: u64,
    pub fresh_input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    #[serde(deserialize_with = "amount")]
    pub total_cost: f64,
}

/// 一组请求的速度与等待时间；level 为 total、bucket、app、model、effort 或 session，key 为该分组的值
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timings {
    pub level: String,
    pub key: Vec<String>,
    pub speed_output_tokens: u64,
    pub speed_duration_ms: u64,
    pub first_token_ms: Option<u64>,
    pub first_token_samples: u64,
    pub duration_ms: Option<u64>,
    pub duration_samples: u64,
    /// 由会话日志的时间戳推算，而非实际计时
    pub estimated: bool,
}

impl Timings {
    /// 每秒输出的 Token
    pub fn speed(&self) -> Option<f64> {
        (self.speed_duration_ms > 0 && self.speed_output_tokens > 0).then(|| self.speed_output_tokens as f64 / self.speed_duration_ms as f64 * 1000.0)
    }

    /// 相邻时段合并。中位数不能相加，以样本数加权近似
    pub fn merge(&mut self, other: &Timings) {
        fn middle(a: Option<u64>, n: u64, b: Option<u64>, m: u64) -> Option<u64> {
            match (a, b) {
                (Some(a), Some(b)) if n + m > 0 => Some(((a as f64 * n as f64 + b as f64 * m as f64) / (n + m) as f64) as u64),
                (a, b) => a.or(b),
            }
        }
        self.speed_output_tokens += other.speed_output_tokens;
        self.speed_duration_ms += other.speed_duration_ms;
        self.first_token_ms = middle(self.first_token_ms, self.first_token_samples, other.first_token_ms, other.first_token_samples);
        self.first_token_samples += other.first_token_samples;
        self.duration_ms = middle(self.duration_ms, self.duration_samples, other.duration_ms, other.duration_samples);
        self.duration_samples += other.duration_samples;
        self.estimated |= other.estimated;
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStats {
    pub model: String,
    pub total_tokens: u64,
    #[serde(deserialize_with = "amount")]
    pub total_cost: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Log {
    pub request_id: String,
    pub app_type: String,
    pub model: String,
    pub request_model: Option<String>,
    pub reasoning_effort: Option<String>,
    /// fast、long_context、peak、off_peak，以逗号分隔
    pub pricing_tier: Option<String>,
    pub pricing_model: Option<String>,
    #[serde(deserialize_with = "amount")]
    pub cost_multiplier: f64,
    pub input_tokens: u64,
    pub fresh_input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    #[serde(deserialize_with = "amount")]
    pub input_cost_usd: f64,
    #[serde(deserialize_with = "amount")]
    pub output_cost_usd: f64,
    #[serde(deserialize_with = "amount")]
    pub cache_read_cost_usd: f64,
    #[serde(deserialize_with = "amount")]
    pub cache_creation_cost_usd: f64,
    #[serde(deserialize_with = "amount")]
    pub total_cost_usd: f64,
    pub latency_ms: u64,
    pub first_token_ms: Option<u64>,
    pub status_code: u32,
    pub error_message: Option<String>,
    /// 秒
    pub created_at: i64,
    pub data_source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Logs {
    pub data: Vec<Log>,
    pub total: u64,
}

/// 单价为每百万 Token 的美元数，十进制文字
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Price {
    pub model_id: String,
    pub display_name: String,
    pub input_cost_per_million: String,
    pub output_cost_per_million: String,
    pub cache_read_cost_per_million: String,
    pub cache_creation_cost_per_million: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Synced {
    pub imported: u32,
    pub skipped: u32,
    pub files_scanned: u32,
    pub suspected_duplicates: u32,
    pub deferred_files: u32,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub requests: u32,
    pub daily_rollups: u32,
    pub pricing: u32,
    pub synced_files: u32,
}

/// `model-pricing.json` 中价格目录的设置
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConfig {
    pub source: crate::contract::CatalogSource,
    pub auto_sync_enabled: bool,
    pub include_common_models: bool,
    pub selected_model_keys: Vec<String>,
    pub excluded_common_model_keys: Vec<String>,
    pub last_sync_at: Option<Millis>,
    pub last_sync_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncState {
    pub config: SyncConfig,
    pub config_path: String,
}

/// 查询的范围（秒）与工具
#[derive(Clone, Copy, Debug)]
pub struct Scope<'a> {
    pub start: i64,
    pub end: i64,
    pub app: Option<&'a str>,
}

impl Scope<'_> {
    /// 不超过一天的按小时细分
    fn hourly(&self) -> bool {
        self.end - self.start <= 86_400
    }
}

/// 带类型的命令
#[derive(Clone)]
pub struct Client(pub Arc<dyn Backend>);

impl Client {
    fn run<T: DeserializeOwned>(&self, command: &str, args: Value) -> Result<T, String> {
        serde_json::from_value(self.0.call(command, args)?).map_err(|error| format!("{command}: {error}"))
    }

    fn perform(&self, command: &str, args: Value) -> Result<(), String> {
        self.0.call(command, args).map(|_| ())
    }

    pub fn summary(&self, scope: Scope) -> Result<Summary, String> {
        self.run("get_usage_summary", json!({ "startDate": scope.start, "endDate": scope.end, "appType": scope.app }))
    }

    pub fn summary_by_app(&self, start: i64, end: i64) -> Result<Vec<AppSummary>, String> {
        self.run("get_usage_summary_by_app", json!({ "startDate": start, "endDate": end }))
    }

    /// 最早有记录的日期（YYYY-MM-DD）
    pub fn first_date(&self) -> Result<Option<String>, String> {
        self.run("get_usage_first_date", json!({}))
    }

    pub fn models(&self, start: i64, end: i64) -> Result<Vec<ModelStats>, String> {
        self.run("get_model_stats", json!({ "startDate": start, "endDate": end }))
    }

    /// 有请求明细的会话，费用从高到低
    pub fn sessions(&self, scope: Scope) -> Result<Vec<SessionStats>, String> {
        self.run("get_session_stats", json!({ "startDate": scope.start, "endDate": scope.end, "appType": scope.app }))
    }

    pub fn slices(&self, scope: Scope, session: Option<&str>) -> Result<Vec<Slice>, String> {
        self.run("get_usage_slices", json!({ "startDate": scope.start, "endDate": scope.end, "appType": scope.app, "sessionId": session, "hourly": scope.hourly() }))
    }

    pub fn timings(&self, scope: Scope, session: Option<&str>) -> Result<Vec<Timings>, String> {
        self.run("get_usage_timing", json!({ "startDate": scope.start, "endDate": scope.end, "appType": scope.app, "sessionId": session, "hourly": scope.hourly() }))
    }

    /// page 从 0 起
    pub fn logs(&self, scope: Scope, session: Option<&str>, page: u32, size: u32) -> Result<Logs, String> {
        let filters = json!({ "appType": scope.app, "startDate": scope.start, "endDate": scope.end, "sessionId": session });
        self.run("get_request_logs", json!({ "filters": filters, "page": page, "pageSize": size }))
    }

    /// 价格文件可能在应用之外修改过，核心库会先载入文件
    pub fn pricing(&self) -> Result<Vec<Price>, String> {
        self.run("get_model_pricing", json!({}))
    }

    pub fn save_price(&self, price: &Price) -> Result<(), String> {
        self.perform("update_model_pricing", json!({
            "modelId": price.model_id, "displayName": price.display_name, "inputCost": price.input_cost_per_million, "outputCost": price.output_cost_per_million,
            "cacheReadCost": price.cache_read_cost_per_million, "cacheCreationCost": price.cache_creation_cost_per_million,
        }))
    }

    pub fn delete_price(&self, id: &str) -> Result<(), String> {
        self.perform("delete_model_pricing", json!({ "modelId": id }))
    }

    /// 首次扫描可能需要数分钟
    pub fn sync(&self) -> Result<Synced, String> {
        self.run("sync_session_usage", json!({}))
    }

    /// 将超过保留天数的明细汇总为每日合计。核心库没有使它与扫描互斥，由调用方保证先后
    pub fn maintain(&self, retain_days: i32) -> Result<(), String> {
        self.perform("maintain", json!({ "retainDays": retain_days }))
    }

    pub fn rebuild_codex(&self) -> Result<Synced, String> {
        self.run("rebuild_codex_usage", json!({}))
    }

    /// path 为 cc-switch.db，只读打开
    pub fn import_cc_switch(&self, path: &Path) -> Result<Imported, String> {
        self.run("import_cc_switch", json!({ "path": path.to_string_lossy() }))
    }

    pub fn sync_state(&self) -> Result<SyncState, String> {
        self.run("get_models_dev_sync_config", json!({}))
    }

    pub fn save_sync_config(&self, config: &SyncConfig) -> Result<(), String> {
        self.perform("save_models_dev_sync_config", json!({ "config": config }))
    }

    /// 返回更新的行数；目录已更换或自动同步已关闭时为 None，结果未写入
    pub fn record_sync(&self, source: crate::contract::CatalogSource, force: bool, result: Value) -> Result<Option<u32>, String> {
        self.run("record_models_dev_sync_result", json!({ "expectedSource": source, "force": force, "result": result }))
    }
}
