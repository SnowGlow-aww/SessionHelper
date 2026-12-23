//! 移植自 cc-switch（MIT）的 src-tauri/src/services/model_pricing.rs，去掉了联网获取价格的部分（由应用自己获取）。

use crate::config::{atomic_write, get_app_config_dir};
use crate::database::{lock_conn, Database};
use crate::error::{tr, AppError};
use rusqlite::{params, Transaction};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::{Mutex, OnceLock};

const MODEL_PRICING_FILE_NAME: &str = "model-pricing.json";
const MODEL_PRICING_FILE_VERSION: u32 = 1;

static MODEL_PRICING_FILE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn file_lock() -> &'static Mutex<()> {
    MODEL_PRICING_FILE_LOCK.get_or_init(|| Mutex::new(()))
}

fn default_true() -> bool {
    true
}

fn default_file_version() -> u32 {
    MODEL_PRICING_FILE_VERSION
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPricingInfo {
    pub model_id: String,
    pub display_name: String,
    pub input_cost_per_million: String,
    pub output_cost_per_million: String,
    pub cache_read_cost_per_million: String,
    pub cache_creation_cost_per_million: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ModelCatalogSource {
    #[default]
    #[serde(rename = "models.dev")]
    ModelsDev,
    #[serde(rename = "modelinfo.dev")]
    ModelInfoDev,
}

fn deserialize_model_catalog_source<'de, D>(deserializer: D) -> Result<ModelCatalogSource, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<String> = Option::deserialize(deserializer)?;
    Ok(match raw.as_deref() {
        Some("modelinfo.dev") => ModelCatalogSource::ModelInfoDev,
        _ => ModelCatalogSource::ModelsDev,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevSyncConfig {
    #[serde(default, deserialize_with = "deserialize_model_catalog_source")]
    pub source: ModelCatalogSource,
    /// 上游默认开启；本应用未经用户同意不联网，因此默认关闭。
    #[serde(default)]
    pub auto_sync_enabled: bool,
    #[serde(default = "default_true")]
    pub include_common_models: bool,
    #[serde(default)]
    pub selected_model_keys: Vec<String>,
    #[serde(default)]
    pub excluded_common_model_keys: Vec<String>,
    #[serde(default)]
    pub last_sync_at: Option<i64>,
    #[serde(default)]
    pub last_sync_error: Option<String>,
}

impl Default for ModelsDevSyncConfig {
    fn default() -> Self {
        Self {
            source: ModelCatalogSource::ModelsDev,
            auto_sync_enabled: false,
            include_common_models: true,
            selected_model_keys: Vec::new(),
            excluded_common_model_keys: Vec::new(),
            last_sync_at: None,
            last_sync_error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelPricingFile {
    #[serde(default = "default_file_version")]
    version: u32,
    #[serde(default)]
    models_dev_sync: ModelsDevSyncConfig,
    #[serde(default)]
    models: Vec<ModelPricingInfo>,
    #[serde(default)]
    deleted_model_ids: Vec<String>,
}

impl Default for ModelPricingFile {
    fn default() -> Self {
        Self {
            version: MODEL_PRICING_FILE_VERSION,
            models_dev_sync: ModelsDevSyncConfig::default(),
            models: Vec::new(),
            deleted_model_ids: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevSyncState {
    pub config: ModelsDevSyncConfig,
    pub config_path: String,
}

pub fn model_pricing_file_path() -> PathBuf {
    get_app_config_dir().join(MODEL_PRICING_FILE_NAME)
}

fn normalize_decimal(label: &str, value: &str) -> Result<String, AppError> {
    let value = value.trim();
    let parsed = Decimal::from_str(value).map_err(|error| {
        AppError::localized(
            "usage.invalidPrice",
            format!("{label} 价格无效: {value} - {error}"),
            format!("{label} price is invalid: {value} - {error}"),
        )
    })?;
    if parsed < Decimal::ZERO {
        return Err(AppError::localized(
            "usage.invalidPrice",
            format!("{label} 价格必须为非负数: {value}"),
            format!("{label} price must be non-negative: {value}"),
        ));
    }
    Ok(value.to_string())
}

fn normalize_pricing(entry: ModelPricingInfo) -> Result<ModelPricingInfo, AppError> {
    let model_id = entry.model_id.trim().to_string();
    let display_name = entry.display_name.trim().to_string();
    if model_id.is_empty() {
        return Err(AppError::localized(
            "usage.modelIdRequired",
            "模型 ID 不能为空",
            "Model ID is required",
        ));
    }
    if display_name.is_empty() {
        return Err(AppError::localized(
            "usage.displayNameRequired",
            "显示名称不能为空",
            "Display name is required",
        ));
    }

    Ok(ModelPricingInfo {
        model_id,
        display_name,
        input_cost_per_million: normalize_decimal("input_cost", &entry.input_cost_per_million)?,
        output_cost_per_million: normalize_decimal("output_cost", &entry.output_cost_per_million)?,
        cache_read_cost_per_million: normalize_decimal(
            "cache_read_cost",
            &entry.cache_read_cost_per_million,
        )?,
        cache_creation_cost_per_million: normalize_decimal(
            "cache_creation_cost",
            &entry.cache_creation_cost_per_million,
        )?,
    })
}

fn normalize_key_list(values: Vec<String>) -> Vec<String> {
    values
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn normalize_sync_config(mut config: ModelsDevSyncConfig) -> ModelsDevSyncConfig {
    config.selected_model_keys = normalize_key_list(config.selected_model_keys);
    config.excluded_common_model_keys = normalize_key_list(config.excluded_common_model_keys);
    config.last_sync_error = config.last_sync_error.and_then(|error| {
        let trimmed = error.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.chars().take(1000).collect())
        }
    });
    config
}

fn normalize_file(mut file: ModelPricingFile) -> Result<ModelPricingFile, AppError> {
    if file.version > MODEL_PRICING_FILE_VERSION {
        return Err(AppError::Config(format!(
            "model-pricing.json version {} is newer than supported version {}",
            file.version, MODEL_PRICING_FILE_VERSION
        )));
    }

    let deleted = normalize_key_list(file.deleted_model_ids)
        .into_iter()
        .collect::<BTreeSet<_>>();
    let mut models = BTreeMap::new();
    for entry in file.models {
        let entry = normalize_pricing(entry)?;
        if !deleted.contains(&entry.model_id) {
            models.insert(entry.model_id.clone(), entry);
        }
    }

    file.version = MODEL_PRICING_FILE_VERSION;
    file.models_dev_sync = normalize_sync_config(file.models_dev_sync);
    file.models = models.into_values().collect();
    file.deleted_model_ids = deleted.into_iter().collect();
    Ok(file)
}

/// 用户会以记事本等修改这份文件，保存时可能在开头加上字节顺序标记
fn parse(content: &str) -> serde_json::Result<ModelPricingFile> {
    serde_json::from_str(content.trim_start_matches('\u{feff}'))
}

fn read_file_unlocked() -> Result<Option<ModelPricingFile>, AppError> {
    let path = model_pricing_file_path();
    if !path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&path).map_err(|error| AppError::io(&path, error))?;
    let file = parse(&content).map_err(|error| AppError::json(&path, error))?;
    normalize_file(file).map(Some)
}

fn write_file_unlocked(file: &ModelPricingFile) -> Result<(), AppError> {
    let path = model_pricing_file_path();
    let mut data = serde_json::to_vec_pretty(file).map_err(|error| {
        AppError::Config(tr!(
            "序列化模型定价配置失败: {error}",
            "Couldn’t encode the pricing file: {error}"
        ))
    })?;
    data.push(b'\n');
    atomic_write(&path, &data)
}

fn load_or_create_file_unlocked() -> Result<ModelPricingFile, AppError> {
    if let Some(file) = read_file_unlocked()? {
        return Ok(file);
    }

    // The local file stores user/models.dev overrides only. Exporting the
    // complete seeded table here would turn built-in prices into overrides and
    // roll back future repair_current_model_pricing corrections on startup.
    let file = ModelPricingFile::default();
    write_file_unlocked(&file)?;
    Ok(file)
}

fn upsert_pricing(
    transaction: &Transaction<'_>,
    entry: &ModelPricingInfo,
) -> Result<usize, AppError> {
    transaction
        .execute(
            "INSERT INTO model_pricing (
                model_id, display_name, input_cost_per_million, output_cost_per_million,
                cache_read_cost_per_million, cache_creation_cost_per_million
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(model_id) DO UPDATE SET
                display_name = excluded.display_name,
                input_cost_per_million = excluded.input_cost_per_million,
                output_cost_per_million = excluded.output_cost_per_million,
                cache_read_cost_per_million = excluded.cache_read_cost_per_million,
                cache_creation_cost_per_million = excluded.cache_creation_cost_per_million
            WHERE display_name <> excluded.display_name
               OR input_cost_per_million <> excluded.input_cost_per_million
               OR output_cost_per_million <> excluded.output_cost_per_million
               OR cache_read_cost_per_million <> excluded.cache_read_cost_per_million
               OR cache_creation_cost_per_million <> excluded.cache_creation_cost_per_million",
            params![
                entry.model_id,
                entry.display_name,
                entry.input_cost_per_million,
                entry.output_cost_per_million,
                entry.cache_read_cost_per_million,
                entry.cache_creation_cost_per_million
            ],
        )
        .map_err(|error| {
            AppError::Database(tr!(
                "更新模型定价失败: {error}",
                "Couldn’t update model prices: {error}"
            ))
        })
}

fn apply_file_to_database(
    db: &Database,
    file: &ModelPricingFile,
) -> Result<(usize, usize), AppError> {
    let mut conn = lock_conn!(db.conn);
    let transaction = conn.transaction()?;
    let mut upserted = 0;
    for entry in &file.models {
        upserted += upsert_pricing(&transaction, entry)?;
    }
    let mut deleted = 0;
    for model_id in &file.deleted_model_ids {
        deleted += transaction.execute(
            "DELETE FROM model_pricing WHERE model_id = ?1",
            params![model_id],
        )?;
    }
    transaction.commit()?;
    Ok((upserted, deleted))
}

/// Load user-maintained overrides from `model-pricing.json` beside the database.
/// Built-in rows remain database-owned so application updates can repair them;
/// the file contains only explicit overrides and deletion tombstones.
pub fn sync_local_model_pricing(db: &Database) -> Result<usize, AppError> {
    let (upserted, deleted) = {
        let _file_guard = crate::sync_utils::lock_file_operation(file_lock());
        let file = load_or_create_file_unlocked()?;
        apply_file_to_database(db, &file)?
    };

    // Deleting pricing cannot make a zero-cost usage row calculable. In
    // particular, seeded rows covered by tombstones may be reinserted and
    // deleted on every startup; they must not trigger a full-table backfill.
    if upserted > 0 {
        if let Err(error) = db.backfill_missing_usage_costs() {
            log::warn!("本地模型定价同步后回填历史用量成本失败: {error}");
        }
    }
    Ok(upserted + deleted)
}

/// 用户自定义或删除过价格的模型
pub(crate) fn overridden_model_ids() -> Result<Vec<String>, AppError> {
    let _file_guard = crate::sync_utils::lock_file_operation(file_lock());
    let file = read_file_unlocked()?.unwrap_or_default();
    Ok(file
        .models
        .into_iter()
        .map(|entry| entry.model_id)
        .chain(file.deleted_model_ids)
        .collect())
}

/// 并入 cc-switch 的 model-pricing.json：本应用没有动过的模型沿用它的自定义与删除记录，
/// 价格目录的设置只在本应用尚未设置过时沿用。文件不存在或读不了时跳过，不影响导入用量。
pub(crate) fn merge_pricing_file(source: &std::path::Path) {
    let merge = || -> Result<(), AppError> {
        let content = fs::read_to_string(source).map_err(|error| AppError::io(source, error))?;
        let other = parse(&content).map_err(|error| AppError::json(source, error))?;
        let other = normalize_file(other)?;
        let _file_guard = crate::sync_utils::lock_file_operation(file_lock());
        let mut file = load_or_create_file_unlocked()?;
        let known: BTreeSet<String> = file
            .models
            .iter()
            .map(|entry| entry.model_id.clone())
            .chain(file.deleted_model_ids.iter().cloned())
            .collect();
        file.models.extend(
            other
                .models
                .into_iter()
                .filter(|entry| !known.contains(&entry.model_id)),
        );
        file.deleted_model_ids.extend(
            other
                .deleted_model_ids
                .into_iter()
                .filter(|model_id| !known.contains(model_id)),
        );
        if file.models_dev_sync == ModelsDevSyncConfig::default() {
            file.models_dev_sync = other.models_dev_sync;
        }
        write_file_unlocked(&normalize_file(file)?)
    };
    if source.exists() {
        if let Err(error) = merge() {
            log::warn!("未能导入 CC Switch 的自定义价格: {error}");
        }
    }
}

pub fn get_models_dev_sync_state(db: &Database) -> Result<ModelsDevSyncState, AppError> {
    sync_local_model_pricing(db)?;
    let _file_guard = crate::sync_utils::lock_file_operation(file_lock());
    let file = load_or_create_file_unlocked()?;
    Ok(ModelsDevSyncState {
        config: file.models_dev_sync,
        config_path: model_pricing_file_path().display().to_string(),
    })
}

pub fn save_models_dev_sync_config(
    db: &Database,
    config: ModelsDevSyncConfig,
) -> Result<(), AppError> {
    sync_local_model_pricing(db)?;
    let _file_guard = crate::sync_utils::lock_file_operation(file_lock());
    let mut file = load_or_create_file_unlocked()?;
    file.models_dev_sync = normalize_sync_config(config);
    write_file_unlocked(&file)
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ModelsDevSyncResult {
    Success {
        synced_at: i64,
        entries: Vec<ModelPricingInfo>,
    },
    Failure {
        error: String,
    },
}

/// Compare the requested catalog under the same lock used to save the prices
/// and sync state. None means this request became obsolete, even on failure.
pub fn record_models_dev_sync_result(
    db: &Database,
    expected_source: ModelCatalogSource,
    force: bool,
    result: ModelsDevSyncResult,
) -> Result<Option<usize>, AppError> {
    sync_local_model_pricing(db)?;
    let changed = {
        let _file_guard = crate::sync_utils::lock_file_operation(file_lock());
        let mut file = load_or_create_file_unlocked()?;
        let config = &mut file.models_dev_sync;
        if config.source != expected_source || (!force && !config.auto_sync_enabled) {
            return Ok(None);
        }
        let entries = match result {
            ModelsDevSyncResult::Success { synced_at, entries } => {
                config.last_sync_at = Some(synced_at);
                config.last_sync_error = None;
                normalize_pricing_batch(entries)?
            }
            ModelsDevSyncResult::Failure { error } => {
                config.last_sync_error = Some(error);
                Vec::new()
            }
        };
        file.models_dev_sync = normalize_sync_config(file.models_dev_sync);
        if entries.is_empty() {
            write_file_unlocked(&file)?;
            return Ok(Some(0));
        }
        persist_pricing_batch_unlocked(db, file, &entries)?
    };
    if changed > 0 {
        if let Err(error) = db.backfill_missing_usage_costs() {
            log::warn!("批量更新模型定价后回填历史用量成本失败: {error}");
        }
    }
    Ok(Some(changed))
}

fn normalize_pricing_batch(
    entries: Vec<ModelPricingInfo>,
) -> Result<Vec<ModelPricingInfo>, AppError> {
    let mut normalized = BTreeMap::new();
    for entry in entries {
        let entry = normalize_pricing(entry)?;
        normalized.insert(entry.model_id.clone(), entry);
    }
    Ok(normalized.into_values().collect())
}

// The caller holds file_lock through both the file write and the SQL commit.
fn persist_pricing_batch_unlocked(
    db: &Database,
    mut file: ModelPricingFile,
    entries: &[ModelPricingInfo],
) -> Result<usize, AppError> {
    let mut file_models = file
        .models
        .into_iter()
        .map(|entry| (entry.model_id.clone(), entry))
        .collect::<BTreeMap<_, _>>();
    let updated_ids = entries
        .iter()
        .map(|entry| entry.model_id.clone())
        .collect::<BTreeSet<_>>();
    for entry in entries {
        file_models.insert(entry.model_id.clone(), entry.clone());
    }
    file.models = file_models.into_values().collect();
    file.deleted_model_ids
        .retain(|model_id| !updated_ids.contains(model_id));

    let mut conn = lock_conn!(db.conn);
    let transaction = conn.transaction()?;
    let mut changed = 0;
    for entry in entries {
        changed += upsert_pricing(&transaction, entry)?;
    }
    crate::mcode_config::write_and_commit(
        &model_pricing_file_path(),
        || write_file_unlocked(&file),
        || transaction.commit().map_err(AppError::from),
    )?;
    Ok(changed)
}

pub fn update_model_pricing(db: &Database, entry: ModelPricingInfo) -> Result<usize, AppError> {
    let entry = normalize_pricing(entry)?;
    sync_local_model_pricing(db)?;
    let changed = {
        let _file_guard = crate::sync_utils::lock_file_operation(file_lock());
        let file = load_or_create_file_unlocked()?;
        persist_pricing_batch_unlocked(db, file, std::slice::from_ref(&entry))?
    };
    if changed > 0 {
        let model_id = entry.model_id;
        if let Err(error) = db.backfill_missing_usage_costs_for_model(&model_id) {
            log::warn!("模型定价更新后回填历史用量成本失败 (model_id={model_id}): {error}");
        }
    }
    Ok(changed)
}

pub fn delete_model_pricing(db: &Database, model_id: &str) -> Result<(), AppError> {
    let model_id = model_id.trim();
    if model_id.is_empty() {
        return Err(AppError::localized(
            "usage.modelIdRequired",
            "模型 ID 不能为空",
            "Model ID is required",
        ));
    }

    sync_local_model_pricing(db)?;
    let _file_guard = crate::sync_utils::lock_file_operation(file_lock());
    let mut file = load_or_create_file_unlocked()?;
    file.models.retain(|entry| entry.model_id != model_id);
    if !file.deleted_model_ids.iter().any(|entry| entry == model_id) {
        file.deleted_model_ids.push(model_id.to_string());
        file.deleted_model_ids.sort();
    }

    let mut conn = lock_conn!(db.conn);
    let transaction = conn.transaction()?;
    transaction.execute(
        "DELETE FROM model_pricing WHERE model_id = ?1",
        params![model_id],
    )?;
    crate::mcode_config::write_and_commit(
        &model_pricing_file_path(),
        || write_file_unlocked(&file),
        || transaction.commit().map_err(AppError::from),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    fn with_test_home(test: impl FnOnce(&Database, &PathBuf)) {
        let temp = tempfile::tempdir().expect("tempdir");
        let env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", temp.path());

        let db = Database::memory().expect("memory database");
        let path = model_pricing_file_path();
        test(&db, &path);

        drop(env);
    }

    fn turn_automatic_sync_on(db: &Database) {
        let config = ModelsDevSyncConfig {
            auto_sync_enabled: true,
            ..ModelsDevSyncConfig::default()
        };
        save_models_dev_sync_config(db, config).unwrap();
    }

    fn sample_pricing() -> ModelPricingInfo {
        ModelPricingInfo {
            model_id: "custom-model".to_string(),
            display_name: "Custom Model".to_string(),
            input_cost_per_million: "1.25".to_string(),
            output_cost_per_million: "5".to_string(),
            cache_read_cost_per_million: "0.1".to_string(),
            cache_creation_cost_per_million: "1.5".to_string(),
        }
    }

    #[test]
    #[serial]
    fn failed_sql_commit_restores_pricing_file_for_update_and_delete() {
        with_test_home(|db, path| {
            turn_automatic_sync_on(db);
            update_model_pricing(db, sample_pricing()).unwrap();
            let original = fs::read(path).unwrap();
            #[cfg(unix)]
            let original_mode = {
                use std::os::unix::fs::PermissionsExt;
                fs::metadata(path).unwrap().permissions().mode()
            };
            let expected = original.clone();
            let checked_path = path.clone();
            // Let the initial file-to-DB sync commit, but reject the later
            // mutation once its new file is visible to SQLite's commit hook.
            db.conn
                .lock()
                .unwrap()
                .commit_hook(Some(move || fs::read(&checked_path).unwrap() != expected));
            let mut changed = sample_pricing();
            changed.input_cost_per_million = "9".into();
            let success: ModelsDevSyncResult = serde_json::from_value(serde_json::json!({
                "status": "success",
                "syncedAt": 456,
                "entries": [changed.clone()],
            }))
            .unwrap();
            assert!(record_models_dev_sync_result(
                db,
                ModelCatalogSource::ModelsDev,
                false,
                success
            )
            .is_err());
            // The failed batch must roll back the success timestamp along with the prices.
            assert_eq!(fs::read(path).unwrap(), original);
            assert!(update_model_pricing(db, changed).is_err());
            assert_eq!(fs::read(path).unwrap(), original);
            assert!(delete_model_pricing(db, "custom-model").is_err());
            assert_eq!(fs::read(path).unwrap(), original);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode(),
                    original_mode
                );
            }
            let conn = db.conn.lock().unwrap();
            assert_eq!(conn.query_row("SELECT input_cost_per_million FROM model_pricing WHERE model_id = 'custom-model'", [], |row| row.get::<_, String>(0)).unwrap(), "1.25");
        });
    }

    #[test]
    #[serial]
    fn creates_local_file_with_auto_sync_disabled_by_default() {
        with_test_home(|db, path| {
            let state = get_models_dev_sync_state(db).expect("sync state");
            assert!(path.exists());
            assert!(!state.config.auto_sync_enabled);
            assert!(state.config.include_common_models);
            assert_eq!(state.config_path, path.display().to_string());

            let content = fs::read_to_string(path).expect("read pricing file");
            let file: ModelPricingFile = serde_json::from_str(&content).expect("parse file");
            assert!(file.models.is_empty());

            fs::write(path, format!("\u{feff}{content}")).unwrap();
            assert!(read_file_unlocked().unwrap().is_some(), "带有字节顺序标记");
        });
    }

    /// 手动同步一次不等于同意此后自动联网。
    #[test]
    #[serial]
    fn a_forced_sync_does_not_turn_automatic_sync_on() {
        with_test_home(|db, _| {
            for result in [
                serde_json::json!({"status": "success", "syncedAt": 1, "entries": [sample_pricing()]}),
                serde_json::json!({"status": "failure", "error": "offline"}),
            ] {
                let result: ModelsDevSyncResult = serde_json::from_value(result).unwrap();
                record_models_dev_sync_result(db, ModelCatalogSource::ModelsDev, true, result)
                    .unwrap();
                let state = get_models_dev_sync_state(db).unwrap();
                assert!(!state.config.auto_sync_enabled);
            }
        });
    }

    #[test]
    #[serial]
    fn existing_file_with_auto_sync_disabled_stays_disabled() {
        with_test_home(|db, path| {
            // Files written before the default flipped carry an explicit `false`.
            fs::create_dir_all(path.parent().expect("pricing file parent"))
                .expect("create config dir");
            fs::write(
                path,
                r#"{"version":1,"modelsDevSync":{"autoSyncEnabled":false}}"#,
            )
            .expect("write pricing file");

            let state = get_models_dev_sync_state(db).expect("sync state");
            assert!(!state.config.auto_sync_enabled);
            assert_eq!(state.config.source, ModelCatalogSource::ModelsDev);
        });
    }

    #[test]
    #[serial]
    fn persists_model_catalog_source_selection() {
        with_test_home(|db, path| {
            let config = ModelsDevSyncConfig {
                source: ModelCatalogSource::ModelInfoDev,
                ..ModelsDevSyncConfig::default()
            };
            save_models_dev_sync_config(db, config).expect("save source");

            let state = get_models_dev_sync_state(db).expect("reload source");
            assert_eq!(state.config.source, ModelCatalogSource::ModelInfoDev);

            let content = fs::read_to_string(path).expect("read pricing file");
            assert!(content.contains(r#""source": "modelinfo.dev""#));
        });
    }

    #[test]
    #[serial]
    fn unknown_or_null_catalog_source_falls_back_to_models_dev() {
        with_test_home(|db, path| {
            fs::create_dir_all(path.parent().expect("pricing file parent"))
                .expect("create config dir");

            for raw_source in ["null", r#""future-source""#] {
                fs::write(
                    path,
                    format!(r#"{{"version":1,"modelsDevSync":{{"source":{raw_source}}}}}"#),
                )
                .expect("write pricing file");

                let state = get_models_dev_sync_state(db).expect("load sync state");
                assert_eq!(state.config.source, ModelCatalogSource::ModelsDev);
            }
        });
    }

    #[test]
    #[serial]
    fn empty_override_file_does_not_roll_back_builtin_pricing_repairs() {
        with_test_home(|db, path| {
            get_models_dev_sync_state(db).expect("create override file");
            {
                let conn = db.conn.lock().expect("lock test database");
                assert_eq!(
                    conn.execute(
                        "UPDATE model_pricing
                         SET input_cost_per_million = '99'
                         WHERE model_id = 'claude-sonnet-5'",
                        [],
                    )
                    .expect("simulate built-in pricing repair"),
                    1
                );
            }

            assert_eq!(sync_local_model_pricing(db).expect("reload overrides"), 0);

            let conn = db.conn.lock().expect("lock test database");
            let input: String = conn
                .query_row(
                    "SELECT input_cost_per_million
                     FROM model_pricing WHERE model_id = 'claude-sonnet-5'",
                    [],
                    |row| row.get(0),
                )
                .expect("query repaired pricing");
            drop(conn);
            assert_eq!(input, "99");

            let content = fs::read_to_string(path).expect("read override file");
            let file: ModelPricingFile = serde_json::from_str(&content).expect("parse file");
            assert!(file.models.is_empty());
        });
    }

    #[test]
    #[serial]
    fn models_dev_batch_sync_overwrites_existing_manual_pricing() {
        with_test_home(|db, path| {
            turn_automatic_sync_on(db);
            let mut manual = sample_pricing();
            manual.input_cost_per_million = "9".to_string();
            manual.output_cost_per_million = "18".to_string();
            update_model_pricing(db, manual).expect("save manual pricing");

            let synced = sample_pricing();
            let success = ModelsDevSyncResult::Success {
                synced_at: 123,
                entries: vec![synced.clone()],
            };
            assert_eq!(
                record_models_dev_sync_result(db, ModelCatalogSource::ModelsDev, false, success)
                    .expect("sync models.dev pricing"),
                Some(1)
            );

            let conn = db.conn.lock().expect("lock test database");
            let input: String = conn
                .query_row(
                    "SELECT input_cost_per_million FROM model_pricing WHERE model_id = ?1",
                    params!["custom-model"],
                    |row| row.get(0),
                )
                .expect("query synced pricing");
            drop(conn);
            assert_eq!(input, synced.input_cost_per_million);

            let content = fs::read_to_string(path).expect("read pricing file");
            let file: ModelPricingFile = serde_json::from_str(&content).expect("parse file");
            let saved = file
                .models
                .iter()
                .find(|entry| entry.model_id == "custom-model")
                .expect("saved synced pricing");
            assert_eq!(saved, &synced);
        });
    }

    #[test]
    #[serial]
    fn batch_update_and_delete_are_persisted_to_local_file() {
        with_test_home(|db, path| {
            turn_automatic_sync_on(db);
            assert_eq!(
                record_models_dev_sync_result(
                    db,
                    ModelCatalogSource::ModelsDev,
                    false,
                    ModelsDevSyncResult::Success {
                        synced_at: 123,
                        entries: vec![sample_pricing()],
                    }
                )
                .expect("batch update"),
                Some(1)
            );
            let content = fs::read_to_string(path).expect("read pricing file");
            let file: ModelPricingFile = serde_json::from_str(&content).expect("parse file");
            assert!(file
                .models
                .iter()
                .any(|entry| entry.model_id == "custom-model"));

            delete_model_pricing(db, "custom-model").expect("delete pricing");
            let content = fs::read_to_string(path).expect("read updated file");
            let file: ModelPricingFile =
                serde_json::from_str(&content).expect("parse updated file");
            assert!(!file
                .models
                .iter()
                .any(|entry| entry.model_id == "custom-model"));
            assert!(file
                .deleted_model_ids
                .iter()
                .any(|entry| entry == "custom-model"));
        });
    }

    #[test]
    #[serial]
    fn reloads_manual_file_edits_and_deletion_tombstones() {
        with_test_home(|db, path| {
            get_models_dev_sync_state(db).expect("create pricing file");
            let content = fs::read_to_string(path).expect("read pricing file");
            let mut file: ModelPricingFile =
                serde_json::from_str(&content).expect("parse pricing file");
            file.models.push(sample_pricing());
            fs::write(
                path,
                serde_json::to_vec_pretty(&file).expect("serialize file"),
            )
            .expect("write manual edit");

            assert_eq!(sync_local_model_pricing(db).expect("reload file"), 1);
            {
                let conn = db.conn.lock().expect("lock test database");
                let input: String = conn
                    .query_row(
                        "SELECT input_cost_per_million FROM model_pricing WHERE model_id = ?1",
                        params!["custom-model"],
                        |row| row.get(0),
                    )
                    .expect("query manually added pricing");
                assert_eq!(input, "1.25");
            }

            let content = fs::read_to_string(path).expect("read updated pricing file");
            let mut file: ModelPricingFile =
                serde_json::from_str(&content).expect("parse updated pricing file");
            file.deleted_model_ids.push("custom-model".to_string());
            fs::write(
                path,
                serde_json::to_vec_pretty(&file).expect("serialize tombstone"),
            )
            .expect("write tombstone");

            assert_eq!(sync_local_model_pricing(db).expect("apply tombstone"), 1);
            let conn = db.conn.lock().expect("lock test database");
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM model_pricing WHERE model_id = ?1",
                    params!["custom-model"],
                    |row| row.get(0),
                )
                .expect("query deleted pricing");
            assert_eq!(count, 0);
        });
    }

    #[test]
    #[serial]
    fn repeated_seeded_tombstone_deletion_does_not_backfill_unrelated_usage() {
        with_test_home(|db, _path| {
            get_models_dev_sync_state(db).expect("create override file");
            {
                let conn = db.conn.lock().expect("lock test database");
                conn.execute(
                    "INSERT INTO proxy_request_logs (
                        request_id, provider_id, app_type, model, request_model,
                        input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                        input_cost_usd, output_cost_usd, cache_read_cost_usd,
                        cache_creation_cost_usd, total_cost_usd, latency_ms,
                        status_code, created_at, data_source
                    ) VALUES (
                        'pending-cost', 'test-provider', 'codex', 'gpt-5', 'gpt-5',
                        1000000, 0, 0, 0, '0', '0', '0', '0', '0', 100, 200, 1, 'proxy'
                    )",
                    [],
                )
                .expect("insert zero-cost usage");
            }

            delete_model_pricing(db, "claude-sonnet-5").expect("create tombstone");
            db.ensure_model_pricing_seeded()
                .expect("reseed built-in pricing");
            assert_eq!(sync_local_model_pricing(db).expect("apply tombstone"), 1);

            let conn = db.conn.lock().expect("lock test database");
            let deleted_count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM model_pricing
                     WHERE model_id = 'claude-sonnet-5'",
                    [],
                    |row| row.get(0),
                )
                .expect("query tombstoned pricing");
            let total_cost: f64 = conn
                .query_row(
                    "SELECT CAST(total_cost_usd AS REAL)
                     FROM proxy_request_logs WHERE request_id = 'pending-cost'",
                    [],
                    |row| row.get(0),
                )
                .expect("query pending usage cost");
            assert_eq!(deleted_count, 0);
            assert_eq!(total_cost, 0.0);
        });
    }

    #[test]
    #[serial]
    fn recording_sync_result_preserves_user_selection_and_switches() {
        with_test_home(|db, _path| {
            let config = ModelsDevSyncConfig {
                source: ModelCatalogSource::ModelInfoDev,
                auto_sync_enabled: false,
                include_common_models: false,
                selected_model_keys: vec!["relay/custom-model".to_string()],
                excluded_common_model_keys: vec!["openai/gpt-5".to_string()],
                last_sync_at: Some(123),
                last_sync_error: Some("old error".to_string()),
            };
            save_models_dev_sync_config(db, config.clone()).expect("save sync config");

            let success = || ModelsDevSyncResult::Success {
                synced_at: 456,
                entries: Vec::new(),
            };
            assert_eq!(
                record_models_dev_sync_result(db, config.source, false, success()).unwrap(),
                None
            );
            assert_eq!(get_models_dev_sync_state(db).unwrap().config, config);
            assert_eq!(
                record_models_dev_sync_result(db, config.source, true, success())
                    .expect("record success"),
                Some(0)
            );
            let state = get_models_dev_sync_state(db).expect("read sync state");
            assert_eq!(state.config.source, config.source);
            assert_eq!(state.config.auto_sync_enabled, config.auto_sync_enabled);
            assert_eq!(
                state.config.include_common_models,
                config.include_common_models
            );
            assert_eq!(state.config.selected_model_keys, config.selected_model_keys);
            assert_eq!(
                state.config.excluded_common_model_keys,
                config.excluded_common_model_keys
            );
            assert_eq!(state.config.last_sync_at, Some(456));
            assert_eq!(state.config.last_sync_error, None);

            let failure = ModelsDevSyncResult::Failure {
                error: "offline".into(),
            };
            record_models_dev_sync_result(db, config.source, true, failure)
                .expect("record failure");
            let state = get_models_dev_sync_state(db).expect("read failure state");
            assert_eq!(state.config.last_sync_at, Some(456));
            assert_eq!(state.config.last_sync_error.as_deref(), Some("offline"));
        });
    }

    #[test]
    #[serial]
    fn switched_catalog_rejects_prices_and_outcomes_from_the_previous_source() {
        with_test_home(|db, path| {
            let config = ModelsDevSyncConfig {
                source: ModelCatalogSource::ModelInfoDev,
                auto_sync_enabled: true,
                ..Default::default()
            };
            save_models_dev_sync_config(db, config.clone()).unwrap();
            let original = fs::read(path).unwrap();
            let success = || ModelsDevSyncResult::Success {
                synced_at: 456,
                entries: vec![sample_pricing()],
            };
            let failure = ModelsDevSyncResult::Failure {
                error: "offline".into(),
            };
            for result in [success(), failure] {
                assert_eq!(
                    record_models_dev_sync_result(db, ModelCatalogSource::ModelsDev, true, result)
                        .unwrap(),
                    None,
                );
                assert_eq!(fs::read(path).unwrap(), original);
            }
            let count = || {
                db.conn
                    .lock()
                    .unwrap()
                    .query_row(
                        "SELECT count(*) FROM model_pricing WHERE model_id = 'custom-model'",
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .unwrap()
            };
            assert_eq!(count(), 0);
            assert_eq!(
                record_models_dev_sync_result(db, config.source, false, success()).unwrap(),
                Some(1)
            );
            assert_eq!(count(), 1);
            let file: ModelPricingFile = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(file.models, vec![sample_pricing()]);
            assert_eq!(file.models_dev_sync.last_sync_at, Some(456));
        });
    }
}
