//! SessionHelper 的用量统计核心库，移植自 cc-switch（MIT）。
//!
//! 对外只有 `include/usage_core.h` 声明的四个 C 函数，见 [`ffi`]；命令的名称、参数和返回值
//! 与 cc-switch 的 Tauri 命令一致，见 [`commands`]。模块划分沿用上游的目录结构。

pub mod commands;
pub mod ffi;

mod agy_config;
mod app_config;
mod codebuddy_config;
mod codex_config;
mod codex_rollout_file;
mod config;
mod copilot_config;
mod database;
mod dsh_config;
mod error;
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

/// 设置错误信息的语言：`en` 为英文，其余为中文。供 Rust 直接调用，与 `usage_core_set_language` 相同。
pub fn set_language(language: &str) {
    error::set_english(language == "en");
}
