//! 移植自 cc-switch（MIT）的 src-tauri/src/app_config.rs，只保留用量统计用到的部分。

use std::str::FromStr;

use crate::error::AppError;

/// 应用类型。不走 serde：输出用 [`AppType::as_str`]，解析只走 [`FromStr`]（唯一的别名表）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AppType {
    Claude,
    ClaudeDesktop,
    Codex,
    Gemini,
    GrokBuild,
    OpenCode,
    OpenClaw,
    Hermes,
    Pi,
    Mcode,
    Kimi,
    Dsh,
    Ftai,
    Agy,
    Omp,
    Copilot,
    WorkBuddy,
    Codebuddy,
    ZCode,
    Qoder,
}

impl AppType {
    pub fn as_str(&self) -> &'static str {
        match self {
            AppType::Claude => "claude",
            AppType::ClaudeDesktop => "claude-desktop",
            AppType::Codex => "codex",
            AppType::Gemini => "gemini",
            AppType::GrokBuild => "grokbuild",
            AppType::OpenCode => "opencode",
            AppType::OpenClaw => "openclaw",
            AppType::Hermes => "hermes",
            AppType::Pi => "pi",
            AppType::Mcode => "mcode",
            AppType::Kimi => "kimi",
            AppType::Dsh => "dsh",
            AppType::Ftai => "ftai",
            AppType::Agy => "agy",
            AppType::Omp => "omp",
            AppType::Copilot => "copilot",
            AppType::WorkBuddy => "workbuddy",
            AppType::Codebuddy => "codebuddy",
            AppType::ZCode => "zcode",
            AppType::Qoder => "qoder",
        }
    }
}

impl std::fmt::Display for AppType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AppType {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let normalized = s.trim().to_lowercase();
        match normalized.as_str() {
            "claude" => Ok(AppType::Claude),
            "claude-desktop" | "claude_desktop" | "claudedesktop" => Ok(AppType::ClaudeDesktop),
            "codex" => Ok(AppType::Codex),
            "gemini" => Ok(AppType::Gemini),
            "grokbuild" | "grok-build" | "grok_build" | "grok" => Ok(AppType::GrokBuild),
            "opencode" => Ok(AppType::OpenCode),
            "openclaw" => Ok(AppType::OpenClaw),
            "hermes" => Ok(AppType::Hermes),
            "pi" => Ok(AppType::Pi),
            "mcode" => Ok(AppType::Mcode),
            "kimi" | "kimi-code" => Ok(AppType::Kimi),
            "dsh" | "deepseek-harness" => Ok(AppType::Dsh),
            "ftai" => Ok(AppType::Ftai),
            "agy" | "antigravity" | "antigravity-cli" => Ok(AppType::Agy),
            "omp" | "oh-my-pi" | "oh_my_pi" | "ohmypi" => Ok(AppType::Omp),
            "copilot" | "copilot-cli" | "github-copilot" | "github-copilot-cli" => {
                Ok(AppType::Copilot)
            }
            "workbuddy" | "work-buddy" | "work_buddy" => Ok(AppType::WorkBuddy),
            "codebuddy" | "codebuddy-code" | "codebuddy_code" => Ok(AppType::Codebuddy),
            "zcode" | "z-code" | "z_code" => Ok(AppType::ZCode),
            "qoder" | "qoder-cli" | "qodercli" => Ok(AppType::Qoder),
            other => Err(AppError::localized(
                "unsupported_app",
                format!("不支持的应用标识: '{other}'。可选值: claude, claude-desktop, codex, gemini, grokbuild, opencode, openclaw, hermes, pi, mcode, kimi, dsh, ftai, agy, omp, copilot, workbuddy, codebuddy, zcode, qoder。"),
                format!("Unsupported app id: '{other}'. Allowed: claude, claude-desktop, codex, gemini, grokbuild, opencode, openclaw, hermes, pi, mcode, kimi, dsh, ftai, agy, omp, copilot, workbuddy, codebuddy, zcode, qoder."),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_type_parses_claude_desktop_aliases() {
        assert_eq!(
            "claude-desktop".parse::<AppType>().unwrap(),
            AppType::ClaudeDesktop
        );
        assert_eq!(
            "claude_desktop".parse::<AppType>().unwrap(),
            AppType::ClaudeDesktop
        );
        assert_eq!(
            "claudeDesktop".parse::<AppType>().unwrap(),
            AppType::ClaudeDesktop
        );
        assert_eq!(AppType::ClaudeDesktop.as_str(), "claude-desktop");
    }

    #[test]
    fn app_type_parses_omp_aliases() {
        assert_eq!("omp".parse::<AppType>().unwrap(), AppType::Omp);
        assert_eq!("oh-my-pi".parse::<AppType>().unwrap(), AppType::Omp);
        assert_eq!("oh_my_pi".parse::<AppType>().unwrap(), AppType::Omp);
        assert_eq!("ohmypi".parse::<AppType>().unwrap(), AppType::Omp);
        assert_eq!("OMP".parse::<AppType>().unwrap(), AppType::Omp);
        assert_eq!(AppType::Omp.as_str(), "omp");
    }

    #[test]
    fn ids_round_trip() {
        for id in [
            "claude",
            "claude-desktop",
            "codex",
            "gemini",
            "grokbuild",
            "opencode",
            "openclaw",
            "hermes",
            "pi",
            "mcode",
            "kimi",
            "dsh",
            "ftai",
            "agy",
            "omp",
            "copilot",
            "workbuddy",
            "codebuddy",
            "zcode",
            "qoder",
        ] {
            assert_eq!(id.parse::<AppType>().unwrap().as_str(), id);
        }
    }
}
