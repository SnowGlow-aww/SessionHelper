//! 主题：内置的五种、自定义主题、强调色，以及由此得出的样式变量。移植自 macOS 版的 `Live/ThemeModel.swift`。
//!
//! 颜色换算与 [`theme_state`] 已完成；[`Themes`] 的编辑（复制、更改、对比度提示）与手机的 `/theme.css` 由“phone”部分实现。

pub mod colors;

use crate::context::{Reply, State};
use crate::contract::{Appearance, Fonts, GlassBlock, GlassState, Palette, Series, Theme, ThemeChange, ThemeEditor, ThemeState};
use crate::settings::Store;
use crate::sys::System;
use crate::t;
use colors::{components, contrast, hex, rgb, Oklch};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::watch;

pub const STANDARD: &str = "cool";

static BUILT_IN: LazyLock<Vec<Theme>> = LazyLock::new(built_in);

pub fn all(appearance: &Appearance) -> impl Iterator<Item = &Theme> {
    BUILT_IN.iter().chain(&appearance.themes)
}

pub fn standard() -> &'static Theme {
    &BUILT_IN[0]
}

pub fn selected(appearance: &Appearance) -> &Theme {
    all(appearance).find(|theme| theme.id == appearance.theme).unwrap_or(standard())
}

/// 应用强调色之后的主题
pub fn current(appearance: &Appearance) -> Theme {
    let mut result = selected(appearance).clone();
    if let Some(accent) = appearance.accent.as_deref().filter(|accent| rgb(accent).is_some()) {
        result.light = accented(&result.light, accent, false);
        result.dark = accented(&result.dark, accent, true);
    }
    result
}

/// 显示的名称。内置主题的 name 会随主题保存，不翻译
pub fn title(theme: &Theme) -> String {
    match theme.id.as_str() {
        "cool" => t!("冷灰"),
        "graphite" => t!("石墨"),
        "paper" => t!("暖纸"),
        "mint" => t!("薄荷"),
        "contrast" => t!("高对比"),
        _ => theme.name.clone(),
    }
}

/// 当前外观的全部样式变量，名称见 DESIGN.md 第 7.1 节。block 为开启了玻璃而不能使用的原因
pub fn theme_state(appearance: &Appearance, fonts: &Fonts, block: Option<GlassBlock>) -> ThemeState {
    let theme = current(appearance);
    ThemeState {
        mode: appearance.mode,
        light: variables(&theme.light, false),
        dark: variables(&theme.dark, true),
        series: Series { light: series(&theme.light, false), dark: series(&theme.dark, true) },
        corner: theme.corner.clamp(0, 28),
        fonts: fonts.clone(),
        glass: GlassState { wanted: appearance.glass, tint: appearance.tint, blocked: block },
    }
}

/// 主题可自由填写，写入样式之前一律重新生成
pub fn safe(color: &str) -> String {
    let c = components(color).unwrap_or([0.5, 0.5, 0.5, 1.0]);
    hex([c[0], c[1], c[2]], c[3])
}

fn faint(color: &str, alpha: f64) -> String {
    hex(rgb(color).unwrap_or([0.5; 3]), alpha)
}

fn variables(p: &Palette, dark: bool) -> BTreeMap<String, String> {
    let plain = [
        ("ground", &p.ground), ("surface", &p.surface), ("text", &p.text), ("secondary", &p.secondary), ("tertiary", &p.tertiary), ("line", &p.line), ("track", &p.track), ("selection", &p.selection),
        ("accent", &p.accent), ("accent-text", &p.accent_text), ("running", &p.running), ("background", &p.background), ("waiting", &p.waiting), ("idle", &p.idle),
    ];
    let derived = [
        ("raised", if dark { faint(&p.text, 0.17) } else { safe(&p.surface) }),
        ("fill", faint(&p.text, if dark { 0.10 } else { 0.06 })),
        ("hairline", faint(&p.text, if dark { 0.08 } else { 0.05 })),
    ];
    plain.into_iter().map(|(name, color)| (name.to_string(), safe(color))).chain(derived.into_iter().map(|(name, color)| (name.to_string(), color))).collect()
}

/// 区分模型的一组颜色：首个为强调色，其余取固定色相，明暗与强调色相当；与强调色相近的色相略去，以免混淆。
pub fn series(palette: &Palette, dark: bool) -> Vec<String> {
    let Some(base) = Oklch::parse(&palette.accent) else { return vec![palette.accent.clone()] };
    let light = base.l.clamp(if dark { 0.70 } else { 0.58 }, if dark { 0.82 } else { 0.72 });
    // 紫、青、琥珀、灰蓝、珊瑚、草绿、桃红；灰蓝彩度低，与各色都能区分。与强调色相近的略去，至多两种，仍有六色可用
    let hues: [(f64, f64); 7] = [(290.0, 0.12), (178.0, 0.09), (75.0, 0.11), (250.0, 0.035), (28.0, 0.12), (130.0, 0.10), (330.0, 0.12)];
    let distance = |hue: f64| {
        let d = (hue.to_radians() - base.h).abs() % std::f64::consts::TAU;
        d.min(std::f64::consts::TAU - d)
    };
    let rest = hues.into_iter().filter(|(h, c)| base.c < 0.03 || *c < 0.05 || distance(*h) >= 0.6);
    std::iter::once(palette.accent.clone()).chain(rest.map(|(h, c)| Oklch { l: light, c, h: h.to_radians() }.hex())).collect()
}

/// 换用另一种强调色：图表、选中底色与强调文字随之推算，深浅按当前底色取得足够的对比度。
pub fn accented(palette: &Palette, color: &str, dark: bool) -> Palette {
    let mut copy = palette.clone();
    let (Some(base), Some(backdrop), Some(sheet)) = (Oklch::parse(color), rgb(&palette.ground), rgb(&palette.surface)) else { return copy };
    if dark {
        copy.accent = Oklch { l: base.l.max(0.74), c: base.c * 1.1, h: base.h }.hex();
        copy.selection = Oklch { l: 0.40, c: (base.c * 0.7).min(0.09), h: base.h }.hex();
    } else {
        copy.accent = Oklch { l: base.l.min(0.72), c: if base.l > 0.72 { base.c * 1.35 } else { base.c }, h: base.h }.hex();
        copy.selection = Oklch { l: 0.93, c: (base.c * 0.55).min(0.055), h: base.h }.hex();
    }
    let mut ink = Oklch { l: if dark { 0.72 } else { 0.62 }, c: if base.c < 0.02 { base.c } else { (base.c * 1.5).max(0.09) }, h: base.h };
    while ink.l > 0.1 && ink.l < 0.98 && contrast(ink.rgb(), backdrop).min(contrast(ink.rgb(), sheet)) < 4.6 {
        ink.l += if dark { 0.01 } else { -0.01 };
    }
    copy.accent_text = ink.hex();
    copy
}

fn built_in() -> Vec<Theme> {
    let palette = |c: [&str; 14]| Palette {
        ground: c[0].into(), surface: c[1].into(), text: c[2].into(), secondary: c[3].into(), tertiary: c[4].into(), line: c[5].into(), track: c[6].into(), selection: c[7].into(),
        accent: c[8].into(), accent_text: c[9].into(), running: c[10].into(), background: c[11].into(), waiting: c[12].into(), idle: c[13].into(),
    };
    let light = palette(["#edf0f4", "#ffffff", "#14181f", "#414954", "#59626e", "#1b2a4224", "#1b2a4214", "#fde2f3", "#ce8cb9", "#a04e89", "#19b981", "#8f7fd0", "#b04400", "#9aa3af"]);
    let night = palette(["#141119", "#26202d", "#f1edf7", "#b9b1c7", "#9d95ad", "#e2d6ff1f", "#e2d6ff17", "#533b4b", "#d69cc3", "#e3abd1", "#2cc08c", "#a99be6", "#ffab4a", "#7b7389"]);
    // 依次为底色、内容底色、三级文字、分隔线与凹槽的色调、强调色
    let tone = |base: &Palette, c: [&str; 7], dark: bool| {
        let mut p = base.clone();
        (p.ground, p.surface, p.text, p.secondary, p.tertiary) = (c[0].into(), c[1].into(), c[2].into(), c[3].into(), c[4].into());
        (p.line, p.track) = (format!("{}24", c[5]), format!("{}14", c[5]));
        accented(&p, c[6], dark)
    };
    let theme = |id: &str, name: &str, light: Palette, dark: Palette| Theme { id: id.into(), name: name.into(), light, dark, corner: 18 };
    vec![
        theme("cool", "冷灰", light.clone(), night.clone()), // 不译
        theme("graphite", "石墨", // 不译
            tone(&light, ["#eeeeee", "#ffffff", "#1b1b1b", "#4e4e4e", "#636363", "#1b1b1b", "#6b6b70"], false),
            tone(&night, ["#161616", "#242424", "#f0f0f0", "#b6b6b6", "#979797", "#ffffff", "#a9a9ae"], true)),
        theme("paper", "暖纸", // 不译
            tone(&light, ["#f1ece3", "#fdfaf4", "#2a231a", "#574c3e", "#6e6252", "#4a3413", "#c9824a"], false),
            tone(&night, ["#1a1612", "#28221c", "#f4ede3", "#c4b8a7", "#a39785", "#ffe9c9", "#d99a63"], true)),
        theme("mint", "薄荷", // 不译
            tone(&light, ["#e9f1ee", "#ffffff", "#12201c", "#3c4f49", "#546760", "#103a2e", "#33ccbb"], false),
            tone(&night, ["#0f1715", "#1b2623", "#e9f5f1", "#aac1ba", "#8aa39b", "#c9fff0", "#4fd0bf"], true)),
        theme("contrast", "高对比", // 不译
            tone(&light, ["#ffffff", "#ffffff", "#000000", "#262626", "#404040", "#000000", "#7a2f66"], false),
            tone(&night, ["#000000", "#0d0d0d", "#ffffff", "#e0e0e0", "#c4c4c4", "#ffffff", "#f0a9d6"], true)),
    ]
}

/// 当前外观的状态，与自定义主题的编辑
pub struct Themes {
    settings: Arc<Store>,
    system: System,
    /// 页面告知的原因；系统设置中的原因由 `Host::glass_block` 得出，优先于此
    slow: Mutex<Option<GlassBlock>>,
    state: State<ThemeState>,
}

impl Themes {
    pub fn start(system: &System, settings: Arc<Store>) -> Arc<Self> {
        let now = settings.get();
        let state = State::new(theme_state(&now.app.appearance, &now.app.panel.fonts, system.host.glass_block()));
        Arc::new(Themes { settings, system: system.clone(), slow: Mutex::default(), state })
    }

    pub fn state(&self) -> watch::Receiver<Arc<ThemeState>> {
        self.state.watch()
    }

    /// 设置或系统的透明度改变后，由 `App` 调用
    pub fn refresh(&self) {
        let now = self.settings.get();
        let block = self.system.host.glass_block().or(*self.slow.lock().unwrap());
        self.state.set(theme_state(&now.app.appearance, &now.app.panel.fonts, block));
    }

    /// 页面告知玻璃绘制过慢或没有 WebGL2；`None` 为解除
    pub fn block(&self, reason: Option<GlassBlock>) {
        *self.slow.lock().unwrap() = reason;
        self.refresh();
    }

    /// 自定义主题的各色与对比度提示；内置主题为 `Disabled`
    pub fn edit(&self, _id: &str) -> Reply<ThemeEditor> {
        Ok(crate::demo::theme_editor())
    }

    /// 复制当前主题（含强调色）并选用，返回新主题
    pub fn duplicate(&self) -> Reply<ThemeEditor> {
        Ok(crate::demo::theme_editor())
    }

    pub fn change(&self, _id: &str, _change: ThemeChange) -> Reply<ThemeEditor> {
        Ok(crate::demo::theme_editor())
    }

    /// 删除自定义主题；正在使用的改用默认主题
    pub fn delete(&self, _id: &str) -> Reply<()> {
        Ok(())
    }

    /// 手机的 `/theme.css`：变量、`--dark`、`color-scheme` 与圆角，按 mode 写为一组或两组
    pub fn css(&self) -> String {
        String::new()
    }

    /// 主题或图标改变后随之改变，手机据此重新载入样式
    pub fn mark(&self) -> String {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 由原版算出的各主题，见 scripts/fixtures.swift
    #[test]
    fn same_as_the_original() {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Case { theme: Theme, accent: Option<String>, light: Palette, dark: Palette, series: Series }
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../../fixtures/themes.json")).unwrap();
        assert!(cases.len() > BUILT_IN.len());
        for case in cases {
            let appearance = Appearance { theme: case.theme.id.clone(), accent: case.accent.clone(), ..crate::settings::defaults().appearance };
            assert_eq!(*selected(&appearance), case.theme, "{}", case.theme.id);
            let theme = current(&appearance);
            assert_eq!((&theme.light, &theme.dark), (&case.light, &case.dark), "{} {:?}", case.theme.id, case.accent);
            assert_eq!((series(&theme.light, false), series(&theme.dark, true)), (case.series.light, case.series.dark));
        }
    }

    /// 界面演示所用的各内置主题。规则改变后以环境变量 UPDATE_FIXTURES=1 运行一次，重新写出
    #[test]
    fn demo_themes_are_current() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/demo/themes.json");
        let state = |theme: &Theme| theme_state(&Appearance { theme: theme.id.clone(), ..crate::settings::defaults().appearance }, &crate::settings::defaults().panel.fonts, None);
        let all: BTreeMap<&str, ThemeState> = BUILT_IN.iter().map(|theme| (theme.id.as_str(), state(theme))).collect();
        let text = serde_json::to_string_pretty(&all).unwrap() + "\n";
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(path, &text).unwrap();
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), text);
    }

    #[test]
    fn variables_are_rewritten() {
        let mut appearance = crate::settings::defaults().appearance;
        let mut theme = standard().clone();
        (theme.id, theme.light.ground) = ("x".into(), "red;}body{display:none".into());
        (appearance.theme, appearance.themes) = ("x".into(), vec![theme]);
        let state = theme_state(&appearance, &crate::settings::defaults().panel.fonts, None);
        assert_eq!(state.light["ground"], "#808080");
        assert!(state.light.len() == 17 && state.light.values().chain(state.dark.values()).all(|color| color.starts_with('#') && [7, 9].contains(&color.len())));
    }
}
