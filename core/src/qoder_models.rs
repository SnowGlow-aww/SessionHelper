//! 移植自 cc-switch（MIT）的 src-tauri/src/qoder_models.rs，只保留用量统计用到的部分。

use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

use crate::{
    error::AppError,
    qoder_config::{self, QoderEdition},
};

/// 读取 settings.json（允许注释与尾逗号），校验供应商一节的形状。上游用保留格式的 JSONC
/// 文档解析，因为它还要写回；这里只读，用 json5 即可。
fn read(path: &Path) -> Result<Value, AppError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "{}".into(),
        Err(error) => return Err(AppError::io(path, error)),
    };
    let document: Value = json5::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| AppError::Config(format!("Invalid Qoder settings: {error}")))?;
    if document
        .get("providers")
        .is_some_and(|value| !value.is_object())
    {
        return Err(AppError::Config(
            "Qoder 'providers' must be an object".into(),
        ));
    }
    Ok(document)
}

/// 所选版本 settings.json 里的自带供应商（按文件顺序）。
pub(crate) fn providers(edition: QoderEdition) -> Result<Map<String, Value>, AppError> {
    let mut document = read(&qoder_config::data_dir(edition).join("settings.json"))?;
    Ok(match document.get_mut("providers").map(Value::take) {
        Some(Value::Object(providers)) => providers,
        _ => Map::new(),
    })
}
