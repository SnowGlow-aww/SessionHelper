//! 移植自 cc-switch（MIT）的 src-tauri/src/error.rs，只保留用量统计用到的部分。

use std::path::Path;
use std::sync::PoisonError;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("配置错误：{0}")]
    Config(String),
    #[error("{0}")]
    InvalidInput(String),
    /// Native files changed after CC Switch last read them.
    #[error("并发冲突：{0}")]
    Conflict(String),
    #[error("读写失败：{path}：{source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{context}：{source}")]
    IoContext {
        context: String,
        #[source]
        source: std::io::Error,
    },
    #[error("JSON 解析错误：{path}：{source}")]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("锁获取失败：{0}")]
    Lock(String),
    #[error("{0}")]
    Message(String),
    /// 上游同时显示中英文；本应用的界面只有中文。
    #[error("{0}")]
    Localized(String),
    #[error("数据库错误：{0}")]
    Database(String),
}

impl AppError {
    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().display().to_string(),
            source,
        }
    }

    pub fn json(path: impl AsRef<Path>, source: serde_json::Error) -> Self {
        Self::Json {
            path: path.as_ref().display().to_string(),
            source,
        }
    }

    pub fn localized(_key: &'static str, zh: impl Into<String>, _en: impl Into<String>) -> Self {
        Self::Localized(zh.into())
    }
}

impl<T> From<PoisonError<T>> for AppError {
    fn from(err: PoisonError<T>) -> Self {
        Self::Lock(err.to_string())
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Database(err.to_string())
    }
}
