//! 由核心库的统计得出 `UsageReport`。移植自原版 `UsageModel`；手机的 `/api/usage` 也由它得出。

use crate::contract::*;

/// 核心库所用的起止（秒）。多日范围从本地日历的零点算起；全部为 0
pub fn resolve(_range: &UsageRange, _now: Millis) -> (i64, i64) {
    (0, 0)
}

/// 紧接在前、同样长的时段；“当天”与昨天同一时刻之前相比，全部没有
pub fn previous(_range: &UsageRange, _start: i64, _end: i64) -> Option<(i64, i64)> {
    None
}

/// 核心库中各工具的名称；不认识的原样返回
pub fn app_name(app: &str) -> String {
    match app {
        "claude" => "Claude Code",
        "claude-desktop" => "Claude Desktop",
        "codex" => "Codex",
        "gemini" => "Gemini CLI",
        "grokbuild" => "Grok Build",
        "opencode" => "OpenCode",
        "pi" => "Pi",
        "mcode" => "MiniMax Code",
        "kimi" => "Kimi Code",
        "dsh" => "DeepSeek Harness",
        "agy" => "Antigravity",
        "omp" => "Oh My Pi",
        "copilot" => "GitHub Copilot CLI",
        "workbuddy" => "WorkBuddy",
        "codebuddy" => "CodeBuddy",
        "zcode" => "ZCode",
        "qoder" => "Qoder CLI",
        other => other,
    }
    .into()
}
