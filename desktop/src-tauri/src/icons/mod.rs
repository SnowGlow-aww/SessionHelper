//! 各工具的图标：按设置取自桌面应用、内置图标或自选图片。移植自原版 `ToolIcons.swift`，由“phone”部分实现；内置图标由 scripts/icons.py 取出。

use crate::context::State;
use crate::contract::{IconLook, ToolIcon};
use crate::settings::Store;
use crate::sys::System;
use base64::prelude::{Engine, BASE64_STANDARD};
use std::sync::Arc;
use tokio::sync::watch;

macro_rules! built_in {
    ($($name:literal)*) => { &[$(($name, include_str!(concat!("../../assets/icons/", $name, ".svg")))),*] };
}

/// 内置的矢量图标，键为图标名称
pub const BUILT_IN: &[(&str, &str)] = built_in!("claude" "codex" "gemini" "grokbuild" "opencode" "pi" "mcode" "kimi" "dsh" "agy" "omp" "copilot" "workbuddy" "codebuddy" "qoder");
const ZCODE: &[u8] = include_bytes!("../../assets/icons/zcode.png");
/// 单色，显示时随文字颜色
const MONO: [&str; 6] = ["opencode", "codex", "grokbuild", "copilot", "codebuddy", "qoder"];

/// 应用标识或 `Tool` 的取值 → 图标名称
pub fn key(app: &str) -> &str {
    match app {
        "claude-desktop" => "claude",
        "antigravity" => "agy",
        other => other,
    }
}

/// 内置图标；没有时为 `None`
pub fn built_in(app: &str) -> Option<ToolIcon> {
    let key = key(app);
    if key == "zcode" {
        return Some(ToolIcon { key: key.into(), look: IconLook::Color, src: format!("data:image/png;base64,{}", BASE64_STANDARD.encode(ZCODE)) });
    }
    let (name, svg) = BUILT_IN.iter().find(|(name, _)| *name == key)?;
    let look = if MONO.contains(name) { IconLook::Mono } else { IconLook::Color };
    Some(ToolIcon { key: key.into(), look, src: format!("data:image/svg+xml;base64,{}", BASE64_STANDARD.encode(svg)) })
}

pub fn all_built_in() -> Vec<ToolIcon> {
    BUILT_IN.iter().map(|(name, _)| *name).chain(["zcode"]).filter_map(built_in).collect()
}

/// 裁去四周的空白与淡影，缩至 160 像素见方，输出 PNG；不是图片或过大（边长超过 2048，或来自手机的）时为 `None`
pub fn trimmed(_image: &[u8]) -> Option<Vec<u8>> {
    None
}

pub struct Icons {
    state: State<Vec<ToolIcon>>,
}

impl Icons {
    /// 桌面应用的图标以 `Host::application_icon` 的标记判断是否改变，至多每半分钟核对一次
    pub fn start(_system: &System, _settings: Arc<Store>) -> Arc<Self> {
        Arc::new(Icons { state: State::new(all_built_in()) })
    }

    /// 已按设置选定的全部图标
    pub fn state(&self) -> watch::Receiver<Arc<Vec<ToolIcon>>> {
        self.state.watch()
    }

    /// 设置改变后调用
    pub fn refresh(&self) {}

    /// 供手机的 `/icons/<名称>`：类型与内容
    pub fn file(&self, app: &str) -> Option<(&'static str, Vec<u8>)> {
        let icon = self.state.get().iter().find(|icon| icon.key == key(app))?.clone();
        let (kind, data) = icon.src.strip_prefix("data:")?.split_once(";base64,")?;
        let kind = if kind == "image/svg+xml" { "image/svg+xml" } else { "image/png" };
        Some((kind, BASE64_STANDARD.decode(data).ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_icons() {
        assert_eq!(all_built_in().len(), 16);
        assert_eq!(built_in("antigravity").unwrap().key, "agy");
        assert!(built_in("codex").unwrap().look == IconLook::Mono && built_in("none").is_none());
        assert_eq!(crate::demo::icons(), all_built_in());
    }
}
