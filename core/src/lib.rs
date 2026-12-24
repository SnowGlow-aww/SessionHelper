//! SessionHelper 的用量统计核心库，移植自 cc-switch（MIT）。
//!
//! 对外为 `include/usage_core.h` 声明的 C 函数，见 [`ffi`]，供 macOS 版使用；Rust 直接调用
//! [`open`]、[`call`] 与 [`set_language`]，两者相同。命令的名称、参数和返回值与 cc-switch 的
//! Tauri 命令一致，见 [`commands`]。模块划分沿用上游的目录结构。

pub mod commands;
pub mod ffi;
pub mod live;

mod agy_config;
mod app_config;
mod codebuddy_config;
mod codex_config;
mod codex_rollout_file;
mod config;
mod copilot_config;
mod database;
mod dsh_config;
mod dsh_like_file;
mod error;
mod ftai_config;
mod gemini_config;
mod grok_config;
mod import;
mod kimi_config;
mod kimi_session;
mod mcode_config;
mod omp_config;
mod opencode_config;
mod pi_config;
mod proxy;
mod qoder_config;
mod qoder_models;
mod services;
mod session_manager;
mod sync_utils;
#[cfg(test)]
mod test_support;
mod usage_events;
mod workbuddy_config;
mod zcode_config;

use error::{english, tr, AppError};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// 打开（必要时创建）数据库，`db_path` 须为绝对路径。`model-pricing.json` 与备份也放在它旁边。
/// 整个进程共用一个数据库；重复打开同一个文件时沿用已有的连接。
pub fn open(db_path: &std::path::Path) -> Result<(), String> {
    guarded(|| commands::open(db_path))
}

/// 执行一条命令，失败时返回可以直接显示的原因。会阻塞，请在后台线程调用；可以在多个线程同时调用。
pub fn call(command: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    guarded(|| commands::call(command, args))
}

/// 设置错误信息的语言：`en` 为英文，其余为中文。只影响之后产生的错误。
pub fn set_language(language: &str) {
    error::set_english(language == "en");
}

/// panic 当作错误返回，此后的命令照常执行：数据库的锁会自行恢复，见 `database::lock_recovering`。
fn guarded<T>(work: impl FnOnce() -> Result<T, AppError>) -> Result<T, String> {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(payload) => {
            let reason = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or(if english() {
                    "unknown reason"
                } else {
                    "未知原因"
                });
            Err(tr!(
                "核心库内部错误：{reason}",
                "Internal error in the usage component: {reason}"
            ))
        }
    }
}
