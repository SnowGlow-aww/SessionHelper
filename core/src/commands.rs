//! 命令分发。移植自 cc-switch（MIT）的 src-tauri/src/commands/usage.rs：命令名、camelCase
//! 参数和返回值的形状都与上游一致，另加 `maintain`（上游的定期维护）与 `import_cc_switch`。
//!
//! 上游把阻塞的查询放进线程池；这里由调用方在后台线程调用，直接执行到完成为止。

use crate::app_config::AppType;
use crate::database::Database;
use crate::error::{tr, AppError};
use crate::services::model_pricing::{
    self, ModelCatalogSource, ModelPricingInfo, ModelsDevSyncConfig, ModelsDevSyncResult,
};
use crate::services::session_usage::{self, session_sync_lock};
use crate::services::usage_stats::LogFilters;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// 当前打开的数据库及其路径
static OPENED: RwLock<Option<(PathBuf, Database)>> = RwLock::new(None);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenOptions {
    db_path: PathBuf,
}

/// 各项统计共用的范围与筛选
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Scope {
    start_date: Option<i64>,
    end_date: Option<i64>,
    app_type: Option<String>,
    provider_name: Option<String>,
    model: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SliceArgs {
    start_date: Option<i64>,
    end_date: Option<i64>,
    app_type: Option<String>,
    session_id: Option<String>,
    #[serde(default)]
    hourly: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionArgs {
    app_type: String,
    session_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LogsArgs {
    #[serde(default)]
    filters: LogFilters,
    page: u32,
    page_size: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RequestArgs {
    request_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PricingArgs {
    model_id: String,
    display_name: String,
    input_cost: String,
    output_cost: String,
    cache_read_cost: String,
    cache_creation_cost: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelArgs {
    model_id: String,
}

#[derive(Deserialize)]
struct ConfigArgs {
    config: ModelsDevSyncConfig,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogResultArgs {
    expected_source: ModelCatalogSource,
    force: bool,
    result: ModelsDevSyncResult,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MaintainArgs {
    retain_days: i64,
}

impl Default for MaintainArgs {
    fn default() -> Self {
        Self { retain_days: 30 }
    }
}

#[derive(Deserialize)]
struct ImportArgs {
    path: PathBuf,
}

fn decode<T: DeserializeOwned>(args: Value) -> Result<T, AppError> {
    // 没有参数时按空对象处理，参数全可省略的命令就不必传
    let args = if args.is_null() {
        Value::Object(Map::new())
    } else {
        args
    };
    serde_json::from_value(args).map_err(|error| {
        AppError::InvalidInput(tr!("参数不正确：{error}", "Invalid arguments: {error}"))
    })
}

fn encode<T: Serialize>(value: T) -> Result<Value, AppError> {
    serde_json::to_value(value).map_err(|error| {
        AppError::Message(tr!(
            "无法序列化结果：{error}",
            "Couldn’t encode the result: {error}"
        ))
    })
}

/// `usage_core_open` 的参数中的数据库路径
pub(crate) fn db_path(options: Value) -> Result<PathBuf, AppError> {
    decode(options).map(|options: OpenOptions| options.db_path)
}

pub(crate) fn open(path: &Path) -> Result<(), AppError> {
    let folder = path
        .parent()
        .filter(|_| path.is_absolute())
        .ok_or_else(|| {
            AppError::InvalidInput(tr!(
                "dbPath 必须是绝对路径",
                "dbPath must be an absolute path"
            ))
        })?;
    let mut opened = OPENED.write().unwrap_or_else(|e| e.into_inner());
    if opened.as_ref().is_some_and(|(current, _)| current == path) {
        return Ok(());
    }
    crate::config::set_app_config_dir(folder.to_path_buf());
    *opened = Some((path.to_path_buf(), Database::open(path)?));
    Ok(())
}

pub(crate) fn call(command: &str, args: Value) -> Result<Value, AppError> {
    // 只在取用时持锁：命令可能执行很久，不能挡住别的命令
    let (path, db) = OPENED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| {
            AppError::Message(tr!("尚未打开用量数据库", "The usage database isn’t open"))
        })?;
    dispatch(&db, &path, command, args)
}

fn dispatch(db: &Database, path: &Path, command: &str, args: Value) -> Result<Value, AppError> {
    match command {
        "get_usage_summary" => {
            let s: Scope = decode(args)?;
            encode(db.get_usage_summary(
                s.start_date,
                s.end_date,
                s.app_type.as_deref(),
                s.provider_name.as_deref(),
                s.model.as_deref(),
            )?)
        }
        "get_session_usage_summary" => {
            let a: SessionArgs = decode(args)?;
            let app: AppType = a.app_type.parse()?;
            encode(db.get_session_usage_summary(app.as_str(), &a.session_id)?)
        }
        "get_usage_summary_by_app" => {
            let s: Scope = decode(args)?;
            encode(db.get_usage_summary_by_app(
                s.start_date,
                s.end_date,
                s.provider_name.as_deref(),
                s.model.as_deref(),
            )?)
        }
        "get_usage_trends" => {
            let s: Scope = decode(args)?;
            encode(db.get_daily_trends(
                s.start_date,
                s.end_date,
                s.app_type.as_deref(),
                s.provider_name.as_deref(),
                s.model.as_deref(),
            )?)
        }
        "get_usage_first_date" => {
            let s: Scope = decode(args)?;
            encode(db.get_first_usage_date(
                s.app_type.as_deref(),
                s.provider_name.as_deref(),
                s.model.as_deref(),
            )?)
        }
        "get_provider_stats" => {
            let s: Scope = decode(args)?;
            encode(db.get_provider_stats(
                s.start_date,
                s.end_date,
                s.app_type.as_deref(),
                s.provider_name.as_deref(),
                s.model.as_deref(),
            )?)
        }
        "get_model_stats" => {
            let s: Scope = decode(args)?;
            encode(db.get_model_stats(
                s.start_date,
                s.end_date,
                s.app_type.as_deref(),
                s.provider_name.as_deref(),
                s.model.as_deref(),
            )?)
        }
        "get_session_stats" => {
            let s: Scope = decode(args)?;
            encode(db.get_session_stats(s.start_date, s.end_date, s.app_type.as_deref())?)
        }
        "get_usage_timing" => {
            let a: SliceArgs = decode(args)?;
            encode(db.get_usage_timing(
                a.start_date,
                a.end_date,
                a.app_type.as_deref(),
                a.session_id.as_deref(),
                a.hourly,
            )?)
        }
        "get_usage_slices" => {
            let a: SliceArgs = decode(args)?;
            encode(db.get_usage_slices(
                a.start_date,
                a.end_date,
                a.app_type.as_deref(),
                a.session_id.as_deref(),
                a.hourly,
            )?)
        }
        "get_request_logs" => {
            let a: LogsArgs = decode(args)?;
            encode(db.get_request_logs(&a.filters, a.page, a.page_size)?)
        }
        "get_request_detail" => {
            let a: RequestArgs = decode(args)?;
            encode(db.get_request_detail(&a.request_id)?)
        }
        "get_model_pricing" => encode(get_model_pricing(db)?),
        "update_model_pricing" => {
            let a: PricingArgs = decode(args)?;
            model_pricing::update_model_pricing(
                db,
                ModelPricingInfo {
                    model_id: a.model_id,
                    display_name: a.display_name,
                    input_cost_per_million: a.input_cost,
                    output_cost_per_million: a.output_cost,
                    cache_read_cost_per_million: a.cache_read_cost,
                    cache_creation_cost_per_million: a.cache_creation_cost,
                },
            )?;
            Ok(Value::Null)
        }
        "delete_model_pricing" => {
            let a: ModelArgs = decode(args)?;
            model_pricing::delete_model_pricing(db, &a.model_id)?;
            Ok(Value::Null)
        }
        "get_models_dev_sync_config" => encode(model_pricing::get_models_dev_sync_state(db)?),
        "save_models_dev_sync_config" => {
            let a: ConfigArgs = decode(args)?;
            model_pricing::save_models_dev_sync_config(db, a.config)?;
            Ok(Value::Null)
        }
        "record_models_dev_sync_result" => {
            let a: CatalogResultArgs = decode(args)?;
            encode(model_pricing::record_models_dev_sync_result(
                db,
                a.expected_source,
                a.force,
                a.result,
            )?)
        }
        "sync_session_usage" => {
            let _guard = session_sync_lock();
            let result = session_usage::sync_all_unlocked(db);
            db.settle();
            encode(result)
        }
        "get_session_usage_last_sync" => encode(session_usage::last_sync_completed_at()),
        // 备份数据库后，仅重建 Codex session 用量。锁覆盖 backup → reset → import
        // 整个序列，避免后台同步在清理和重导之间插入数据。
        "rebuild_codex_usage" => {
            let _guard = session_sync_lock();
            db.backup_database_file()?;
            db.reset_codex_usage()?;
            let result = crate::services::session_usage_codex::sync_codex_usage(db)?;
            db.settle();
            encode(result)
        }
        "maintain" => {
            let a: MaintainArgs = decode(args)?;
            if !(1..=36_500).contains(&a.retain_days) {
                return Err(AppError::InvalidInput(tr!(
                    "保留天数须为 1 至 36500。",
                    "The retention period must be 1 to 36500 days."
                )));
            }
            Ok(json!({ "pruned": db.maintain(a.retain_days)? }))
        }
        "import_cc_switch" => {
            let a: ImportArgs = decode(args)?;
            let _guard = session_sync_lock();
            let result = crate::import::import_cc_switch(db, path, &a.path)?;
            db.settle();
            encode(result)
        }
        #[cfg(feature = "test-hooks")]
        "__panic" => {
            // 持有写连接并停在事务里时 panic，用来检查之后的命令仍能执行
            let conn = crate::database::lock_conn!(db.conn);
            conn.execute_batch("BEGIN; DELETE FROM proxy_request_logs;")?;
            panic!("测试用的 panic");
        }
        other => Err(AppError::InvalidInput(tr!(
            "不支持的命令 {other}",
            "Unsupported command {other}"
        ))),
    }
}

/// 获取模型定价列表
fn get_model_pricing(db: &Database) -> Result<Vec<ModelPricingInfo>, AppError> {
    db.ensure_model_pricing_seeded()?;
    model_pricing::sync_local_model_pricing(db)?;

    let conn = db.read_conn()?;
    let mut stmt = conn.prepare(
        "SELECT model_id, display_name, input_cost_per_million, output_cost_per_million,
                cache_read_cost_per_million, cache_creation_cost_per_million
         FROM model_pricing
         ORDER BY COALESCE(NULLIF(display_name, ''), model_id) COLLATE NOCASE,
                  model_id COLLATE NOCASE, model_id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(ModelPricingInfo {
            model_id: row.get(0)?,
            display_name: row.get(1)?,
            input_cost_per_million: row.get(2)?,
            output_cost_per_million: row.get(3)?,
            cache_read_cost_per_million: row.get(4)?,
            cache_creation_cost_per_million: row.get(5)?,
        })
    })?;
    let pricing = rows.collect::<Result<Vec<_>, _>>()?;
    Ok(pricing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[serial_test::serial]
    fn model_pricing_orders_display_names_case_insensitively_with_stable_fallbacks() {
        let _home = crate::test_support::TestHome::new();
        let db = crate::database::Database::memory().unwrap();
        let fixtures = [
            ("pricing-sort-b", "Same"),
            ("pricing-sort-z", "Zed"),
            ("pricing-sort-gpt", "GPT"),
            ("pricing-sort-B", "same"),
            ("middle-empty-pricing-sort", ""),
            ("pricing-sort-a", "Same"),
            ("pricing-sort-deepseek", "deepseek-ai/DeepSeek-V4.1-Flash"),
        ];
        {
            let conn = db.conn.lock().unwrap();
            for (model_id, display_name) in fixtures {
                // Insert directly to cover legacy rows with an empty display name.
                conn.execute(
                    "INSERT INTO model_pricing (
                        model_id, display_name, input_cost_per_million, output_cost_per_million,
                        cache_read_cost_per_million, cache_creation_cost_per_million
                     ) VALUES (?1, ?2, '1.25', '5', '0.1', '1.5')",
                    rusqlite::params![model_id, display_name],
                )
                .unwrap();
            }
        }

        let pricing = get_model_pricing(&db).unwrap();
        let custom: Vec<_> = pricing
            .iter()
            .filter(|row| fixtures.iter().any(|(id, _)| *id == row.model_id))
            .collect();
        assert_eq!(
            custom
                .iter()
                .map(|row| row.model_id.as_str())
                .collect::<Vec<_>>(),
            [
                "pricing-sort-deepseek",
                "pricing-sort-gpt",
                "middle-empty-pricing-sort",
                "pricing-sort-a",
                "pricing-sort-B",
                "pricing-sort-b",
                "pricing-sort-z",
            ]
        );
        for row in custom {
            let (_, display_name) = fixtures.iter().find(|(id, _)| *id == row.model_id).unwrap();
            assert_eq!(row.display_name, *display_name);
            assert_eq!(row.input_cost_per_million, "1.25");
            assert_eq!(row.output_cost_per_million, "5");
            assert_eq!(row.cache_read_cost_per_million, "0.1");
            assert_eq!(row.cache_creation_cost_per_million, "1.5");
        }
    }
}
