//! 各工具的图标：按设置取自桌面应用、内置图标或自选图片。移植自原版 `ToolIcons.swift`；内置图标由 scripts/icons.py 取出，图片的裁剪见 [`trim`]。

mod trim;

pub use trim::{from_phone, trimmed};

use crate::context::State;
use crate::contract::{IconLook, Tool, ToolIcon};
use crate::settings::Store;
use crate::sys::System;
use base64::prelude::{Engine, BASE64_STANDARD};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;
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

/// 可选择图标的工具，次序与设置页相同
pub const TOOLS: [(&str, Tool); 16] = [
    ("claude", Tool::Claude),
    ("codex", Tool::Codex),
    ("agy", Tool::Antigravity),
    ("gemini", Tool::Gemini),
    ("grokbuild", Tool::Grokbuild),
    ("opencode", Tool::Opencode),
    ("pi", Tool::Pi),
    ("mcode", Tool::Mcode),
    ("kimi", Tool::Kimi),
    ("dsh", Tool::Dsh),
    ("omp", Tool::Omp),
    ("copilot", Tool::Copilot),
    ("workbuddy", Tool::Workbuddy),
    ("codebuddy", Tool::Codebuddy),
    ("zcode", Tool::Zcode),
    ("qoder", Tool::Qoder),
];
/// 其中图标可取自桌面应用的：前三种
const APPLICATIONS: usize = 3;
/// 设置中表示“内置图标”的值；没有写明为桌面应用的图标，其余为 base64 的 PNG
pub const CHOSEN_BUILT_IN: &str = "builtin";
/// 桌面应用的图标可能由用户更换或随应用更新
const RECHECK: Duration = Duration::from_secs(30);

/// 图标名称 → 来源的标记，与裁好的图片（base64）；图片无法使用的为 `None`
type Pictures = HashMap<&'static str, (String, Option<String>)>;

pub struct Icons {
    settings: Arc<Store>,
    system: System,
    state: State<Vec<ToolIcon>>,
    mark: Mutex<String>,
    applications: Mutex<Pictures>,
    chosen: Mutex<Pictures>,
    /// 释放时唤醒核对的线程，使其随即结束
    ended: Arc<(Mutex<bool>, Condvar)>,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Icons {
    /// 桌面应用的图标在另一线程中读取，每半分钟以 `Host::application_icon` 的标记核对一次；此前先用内置图标
    pub fn start(system: &System, settings: Arc<Store>) -> Arc<Self> {
        let icons = Arc::new(Icons {
            settings,
            system: system.clone(),
            state: State::new(all_built_in()),
            mark: Mutex::default(),
            applications: Mutex::default(),
            chosen: Mutex::default(),
            ended: Arc::default(),
        });
        icons.refresh();
        let (weak, ended): (Weak<Self>, _) = (Arc::downgrade(&icons), icons.ended.clone());
        let work = move || loop {
            let Some(icons) = weak.upgrade() else { return };
            icons.look_for_applications();
            drop(icons);
            if *ended.1.wait_timeout_while(held(&ended.0), RECHECK, |ended| !*ended).unwrap_or_else(PoisonError::into_inner).0 {
                return;
            }
        };
        if let Err(error) = std::thread::Builder::new().name("icons".into()).spawn(work) {
            log::warn!("{error}");
        }
        icons
    }

    /// 已按设置选定的全部图标
    pub fn state(&self) -> watch::Receiver<Arc<Vec<ToolIcon>>> {
        self.state.watch()
    }

    /// 设置改变后调用
    pub fn refresh(&self) {
        let choices = self.settings.get().app.appearance.icons.clone();
        let (applications, mut chosen) = (held(&self.applications), held(&self.chosen));
        let picture = |icon: ToolIcon| {
            let found = match choices.get(&icon.key).map(String::as_str) {
                None => applications.get(icon.key.as_str()).and_then(|(_, picture)| picture.clone()),
                Some(CHOSEN_BUILT_IN) => None,
                // 自选的只解码一次，更换后随之改变；损坏的用内置图标
                Some(source) => {
                    if chosen.get(icon.key.as_str()).is_none_or(|(known, _)| known != source) {
                        let name = BUILT_IN.iter().map(|(name, _)| *name).chain(["zcode"]).find(|name| *name == icon.key)?;
                        let picture = BASE64_STANDARD.decode(source).ok().and_then(|data| trimmed(&data)).map(|png| BASE64_STANDARD.encode(png));
                        chosen.insert(name, (source.into(), picture));
                    }
                    chosen.get(icon.key.as_str()).and_then(|(_, picture)| picture.clone())
                }
            };
            Some(match found {
                Some(png) => ToolIcon { look: IconLook::Picture, src: format!("data:image/png;base64,{png}"), ..icon },
                None => icon,
            })
        };
        let icons: Vec<ToolIcon> = all_built_in().into_iter().filter_map(picture).collect();
        let text: String = icons.iter().filter(|icon| icon.look == IconLook::Picture).map(|icon| format!("{} {}\n", icon.key, icon.src)).collect();
        *held(&self.mark) = crate::phone::digest(text.as_bytes());
        self.state.set(icons);
    }

    /// 读取各桌面应用的图标，有改变时更新
    fn look_for_applications(&self) {
        let mut changed = false;
        for (key, tool) in TOOLS.into_iter().take(APPLICATIONS) {
            let found = self.system.host.application_icon(tool);
            let mut known = held(&self.applications);
            if known.get(key).map(|(mark, _)| mark) == found.as_ref().map(|(mark, _)| mark) {
                continue;
            }
            changed = true;
            match found {
                Some((mark, image)) => known.insert(key, (mark, trimmed(&image).map(|png| BASE64_STANDARD.encode(png)))),
                None => known.remove(key),
            };
        }
        if changed {
            self.refresh();
        }
    }

    /// 此工具的桌面应用已安装，且取得了图标
    pub fn has_application(&self, app: &str) -> bool {
        held(&self.applications).get(key(app)).is_some_and(|(_, picture)| picture.is_some())
    }

    pub fn look(&self, app: &str) -> IconLook {
        self.state.get().iter().find(|icon| icon.key == key(app)).map_or(IconLook::Color, |icon| icon.look)
    }

    /// 图标改变后随之改变，手机据此重新载入
    pub fn mark(&self) -> String {
        held(&self.mark).clone()
    }

    /// 供手机的 `/icons/<名称>`：类型与内容
    pub fn file(&self, app: &str) -> Option<(&'static str, Vec<u8>)> {
        let icon = self.state.get().iter().find(|icon| icon.key == key(app))?.clone();
        let (kind, data) = icon.src.strip_prefix("data:")?.split_once(";base64,")?;
        let kind = if kind == "image/svg+xml" { "image/svg+xml" } else { "image/png" };
        Some((kind, BASE64_STANDARD.decode(data).ok()?))
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        *held(&self.ended.0) = true;
        self.ended.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{defaults, usage_defaults};
    use crate::sys::demo::Machine;

    #[test]
    fn built_in_icons() {
        assert_eq!(all_built_in().len(), 16);
        assert_eq!(built_in("antigravity").unwrap().key, "agy");
        assert!(built_in("codex").unwrap().look == IconLook::Mono && built_in("none").is_none());
        assert_eq!(crate::demo::icons(), all_built_in());
    }

    fn picture(color: [u8; 4]) -> String {
        BASE64_STANDARD.encode(trimmed(&trim::tests::png(20, 20, &[(color, [0, 0, 20, 20])])).unwrap())
    }

    #[test]
    fn icons_follow_the_settings() {
        let settings = Arc::new(Store::memory(defaults(), usage_defaults()));
        let icons = Icons::start(&Machine::new().system(), settings.clone());
        let choose = |key: &str, value: Option<String>| {
            settings.update(|app, _| match value {
                Some(value) => drop(app.appearance.icons.insert(key.into(), value)),
                None => drop(app.appearance.icons.remove(key)),
            }).unwrap();
            icons.refresh();
            (icons.look(key), icons.mark())
        };
        let (red, blue) = (picture([255, 0, 0, 255]), picture([0, 0, 255, 255]));
        let (none, start) = choose("claude", None);
        assert_eq!((none, icons.look("codex"), icons.has_application("claude")), (IconLook::Color, IconLook::Mono, false));
        let (look, first) = choose("claude", Some(red.clone()));
        assert!(look == IconLook::Picture && first != start && icons.look("claude-desktop") == IconLook::Picture, "以图标名称对应各应用标识");
        assert_eq!(icons.file("claude").unwrap().0, "image/png");
        assert_ne!(choose("claude", Some(blue)).1, first, "更换后随之改变");
        assert_eq!(choose("claude", Some(red.clone())), (IconLook::Picture, first));
        assert_eq!(choose("claude", Some(CHOSEN_BUILT_IN.into())), (IconLook::Color, start.clone()));
        assert_eq!(icons.file("claude").unwrap().0, "image/svg+xml");
        // 损坏的图片回退到内置图标
        for broken in ["不是 base64 @@", "", "AAAA", &red[..60]] {
            assert_eq!(choose("claude", Some(broken.into())), (IconLook::Color, start.clone()), "{broken}");
        }
        assert_eq!(choose("agy", Some(red)).0, IconLook::Picture);
        assert!(icons.file("none").is_none() && icons.file("../app.js").is_none());
    }
}
