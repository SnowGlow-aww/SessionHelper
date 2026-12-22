//! 移植自 cc-switch（MIT）的 src-tauri/src/error.rs，只保留用量统计用到的部分。

use std::fmt::Display;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::PoisonError;

use thiserror::Error;

/// 错误信息的语言，由应用设置；默认为中文。
static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// 会显示给用户的文字：`tr!("中文 {x}", "English {x}", 参数…)`，按当前语言取其一。
macro_rules! tr {
    ($zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::error::english() { format!($en $(, $arg)*) } else { format!($zh $(, $arg)*) }
    };
}
pub(crate) use tr;

/// 错误的类别与内容：“配置错误：…”、“Configuration error: …”
fn labelled(zh: &str, en: &str, parts: &[&dyn Display]) -> String {
    let (label, colon) = if english() { (en, ": ") } else { (zh, "：") };
    parts.iter().fold(label.to_string(), |text, part| {
        let colon = if text.is_empty() { "" } else { colon };
        format!("{text}{colon}{part}")
    })
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{}", labelled("配置错误", "Configuration error", &[.0]))]
    Config(String),
    #[error("{0}")]
    InvalidInput(String),
    /// Native files changed after CC Switch last read them.
    #[error("{}", labelled("并发冲突", "Conflicting changes", &[.0]))]
    Conflict(String),
    #[error("{}", labelled("读写失败", "Couldn’t read or write", &[.path, .source]))]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{}", labelled("", "", &[.context, .source]))]
    IoContext {
        context: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{}", labelled("JSON 解析错误", "Invalid JSON", &[.path, .source]))]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("{}", labelled("锁获取失败", "Couldn’t acquire the lock", &[.0]))]
    Lock(String),
    #[error("{0}")]
    Message(String),
    /// 上游同时显示中英文；这里只取当前语言的一种。
    #[error("{0}")]
    Localized(String),
    #[error("{}", labelled("数据库错误", "Database error", &[.0]))]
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

    pub fn localized(_key: &'static str, zh: impl Into<String>, en: impl Into<String>) -> Self {
        Self::Localized(if english() { en.into() } else { zh.into() })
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
