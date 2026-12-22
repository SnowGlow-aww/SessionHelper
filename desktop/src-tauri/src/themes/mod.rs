//! 主题：内置的五种、自定义主题、强调色，以及由此得出的样式变量。移植自 macOS 版的 `Live/ThemeModel.swift`。
//!
//! [`Themes`] 持有当前外观的状态，并负责自定义主题的编辑（复制、更改、对比度提示）与手机的 `/theme.css`。

pub mod colors;

use crate::context::{Reply, State};
use crate::contract::{Appearance, AppearanceMode, ErrorCode, ErrorInfo, Fonts, GlassBlock, GlassState, Palette, Series, Side, Slot, SlotValue, Theme, ThemeChange, ThemeEditor, ThemeState};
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
    pub fn edit(&self, id: &str) -> Reply<ThemeEditor> {
        custom(&self.settings.get().app.appearance, id).map(editor)
    }

    /// 复制当前主题（含强调色）并选用，返回新主题
    pub fn duplicate(&self) -> Reply<ThemeEditor> {
        let mut result = Err(ErrorInfo::not_found());
        let saved = self.settings.update(|app, _| {
            let appearance = &mut app.appearance;
            let base = t!("{0} 副本", title(selected(appearance)));
            let taken = |name: &String| all(appearance).any(|theme| title(theme) == *name);
            let name = std::iter::once(base.clone()).chain((2..).map(|number| format!("{base} {number}"))).find(|name| !taken(name)).unwrap_or(base);
            let copy = Theme { id: uuid::Uuid::new_v4().to_string().to_uppercase(), name, ..current(appearance) };
            result = Ok(editor(&copy));
            (appearance.theme, appearance.accent) = (copy.id.clone(), None);
            appearance.themes.push(copy);
        });
        self.finish(saved, result)
    }

    pub fn change(&self, id: &str, change: ThemeChange) -> Reply<ThemeEditor> {
        custom(&self.settings.get().app.appearance, id)?;
        let mut result = Err(ErrorInfo::not_found());
        let saved = self.settings.update(|app, _| {
            if let Some(theme) = app.appearance.themes.iter_mut().find(|theme| theme.id == id) {
                result = apply(theme, change).map(|()| editor(theme));
            }
        });
        self.finish(saved, result)
    }

    /// 删除自定义主题；正在使用的改用默认主题
    pub fn delete(&self, id: &str) -> Reply<()> {
        custom(&self.settings.get().app.appearance, id)?;
        let saved = self.settings.update(|app, _| {
            app.appearance.themes.retain(|theme| theme.id != id);
            if app.appearance.theme == id {
                app.appearance.theme = STANDARD.into();
            }
        });
        self.finish(saved, Ok(()))
    }

    fn finish<T>(&self, saved: Reply<()>, result: Reply<T>) -> Reply<T> {
        self.refresh();
        result.and_then(|value| saved.map(|()| value))
    }

    /// 手机的 `/theme.css`：变量、`--dark`、`color-scheme` 与圆角，按 mode 写为一组或两组
    pub fn css(&self) -> String {
        css(&self.settings.get().app.appearance)
    }

    /// 主题改变后随之改变，手机据此重新载入样式；图标另见 `Icons::mark`
    pub fn mark(&self) -> String {
        crate::phone::digest(self.css().as_bytes())
    }
}

/// 只写手机页面用到的十三种颜色，次序与原版相同
fn css(appearance: &Appearance) -> String {
    let theme = current(appearance);
    let rules = |p: &Palette, dark: bool| {
        let colors = [
            ("ground", &p.ground), ("surface", &p.surface), ("text", &p.text), ("secondary", &p.secondary), ("tertiary", &p.tertiary), ("line", &p.line), ("selection", &p.selection),
            ("accent", &p.accent), ("accent-text", &p.accent_text), ("running", &p.running), ("background", &p.background), ("waiting", &p.waiting), ("idle", &p.idle),
        ];
        let colors: String = colors.into_iter().map(|(name, color)| format!("--{name}:{};", safe(color))).collect();
        format!("{colors}--dark:{};color-scheme:{};", u8::from(dark), if dark { "dark" } else { "light" })
    };
    let (light, dark) = (rules(&theme.light, false), rules(&theme.dark, true));
    let text = match appearance.mode {
        AppearanceMode::Light => format!(":root{{{light}}}"),
        AppearanceMode::Dark => format!(":root{{{dark}}}"),
        AppearanceMode::System => format!(":root{{{light}}}@media(prefers-color-scheme:dark){{:root{{{dark}}}}}"),
    };
    format!("{text}:root{{--corner:{}px}}", theme.corner.clamp(0, 28))
}

fn custom<'a>(appearance: &'a Appearance, id: &str) -> Reply<&'a Theme> {
    if BUILT_IN.iter().any(|theme| theme.id == id) {
        return Err(ErrorInfo::new(ErrorCode::Disabled, t!("内置主题不可修改，请先复制")));
    }
    appearance.themes.iter().find(|theme| theme.id == id).ok_or_else(ErrorInfo::not_found)
}

fn apply(theme: &mut Theme, change: ThemeChange) -> Reply<()> {
    let invalid = || ErrorInfo::new(ErrorCode::Invalid, t!("填写的内容无效"));
    match change {
        ThemeChange::Name { name } => {
            let name: String = name.trim().chars().take(60).collect();
            theme.name = Some(name).filter(|name| !name.is_empty()).ok_or_else(invalid)?;
        }
        ThemeChange::Corner { corner } => theme.corner = Some(corner).filter(|corner| (0..=28).contains(corner)).ok_or_else(invalid)?,
        ThemeChange::Color { side, slot, value } => {
            let color = components(&value).ok_or_else(invalid)?;
            *slot_mut(if side == Side::Light { &mut theme.light } else { &mut theme.dark }, slot) = hex([color[0], color[1], color[2]], color[3]);
        }
    }
    Ok(())
}

const SLOTS: [Slot; 14] = [
    Slot::Ground, Slot::Surface, Slot::Text, Slot::Secondary, Slot::Tertiary, Slot::Line, Slot::Track, Slot::Selection, Slot::Accent, Slot::AccentText, Slot::Running, Slot::Background, Slot::Waiting, Slot::Idle,
];

fn slot_title(slot: Slot) -> String {
    match slot {
        Slot::Ground => t!("底色"),
        Slot::Surface => t!("内容底色"),
        Slot::Text => t!("主要文字"),
        Slot::Secondary => t!("次要文字"),
        Slot::Tertiary => t!("辅助文字"),
        Slot::Line => t!("分隔线"),
        Slot::Track => t!("控件凹槽"),
        Slot::Selection => t!("选中底色"),
        Slot::Accent => t!("图表与进度"),
        Slot::AccentText => t!("强调文字"),
        Slot::Running => t!("运行中"),
        Slot::Background => t!("后台运行"),
        Slot::Waiting => t!("等待与预警"),
        Slot::Idle => t!("空闲"),
    }
}

fn slot_mut(p: &mut Palette, slot: Slot) -> &mut String {
    match slot {
        Slot::Ground => &mut p.ground,
        Slot::Surface => &mut p.surface,
        Slot::Text => &mut p.text,
        Slot::Secondary => &mut p.secondary,
        Slot::Tertiary => &mut p.tertiary,
        Slot::Line => &mut p.line,
        Slot::Track => &mut p.track,
        Slot::Selection => &mut p.selection,
        Slot::Accent => &mut p.accent,
        Slot::AccentText => &mut p.accent_text,
        Slot::Running => &mut p.running,
        Slot::Background => &mut p.background,
        Slot::Waiting => &mut p.waiting,
        Slot::Idle => &mut p.idle,
    }
}

fn editor(theme: &Theme) -> ThemeEditor {
    let side = |palette: &Palette| {
        let mut palette = palette.clone();
        let backs = [rgb(&palette.ground), rgb(&palette.surface)];
        let slot = |slot: Slot| {
            let value = slot_mut(&mut palette, slot).clone();
            // 文字与两种底色的对比度，取较低的一个
            let ratio = [Slot::Text, Slot::Secondary, Slot::Tertiary, Slot::AccentText, Slot::Waiting].contains(&slot).then(|| {
                let ink = rgb(&value)?;
                Some(contrast(ink, backs[0]?).min(contrast(ink, backs[1]?)))
            });
            let warning = ratio.flatten().filter(|ratio| *ratio < 4.5).map(|ratio| t!("对比度 {0}，偏低", format!("{ratio:.1}")));
            SlotValue { slot, title: slot_title(slot), value, warning }
        };
        SLOTS.into_iter().map(slot).collect()
    };
    ThemeEditor { id: theme.id.clone(), name: theme.name.clone(), corner: theme.corner, light: side(&theme.light), dark: side(&theme.dark) }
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

    fn themes() -> (Arc<Store>, Arc<Themes>) {
        let settings = Arc::new(Store::memory(crate::settings::defaults(), crate::settings::usage_defaults()));
        (settings.clone(), Themes::start(&crate::sys::demo::Machine::new().system(), settings))
    }

    #[test]
    fn the_style_sheet_is_the_same_as_the_original() {
        let (settings, themes) = themes();
        assert_eq!(themes.css(), include_str!("../../../fixtures/phone/theme.css"));
        let before = themes.mark();
        settings.update(|app, _| app.appearance.mode = AppearanceMode::Dark).unwrap();
        assert!(themes.css().starts_with(":root{--ground:#141119;") && !themes.css().contains("@media") && themes.mark() != before);
        // 颜色由用户填写，不得借此写入其他样式
        settings.update(|app, _| {
            let mut theme = standard().clone();
            (theme.id, theme.dark.ground) = ("x".into(), "red;}body{display:none".into());
            (app.appearance.theme, app.appearance.themes) = ("x".into(), vec![theme]);
        }).unwrap();
        assert!(!themes.css().contains("display"));
    }

    #[test]
    fn custom_themes_are_edited() {
        let (settings, themes) = themes();
        settings.update(|app, _| app.appearance.accent = Some("#3366cc".into())).unwrap();
        let first = themes.duplicate().unwrap();
        let now = settings.get();
        assert_eq!((first.name.as_str(), &now.app.appearance.theme, &now.app.appearance.accent), ("冷灰 副本", &first.id, &None)); // 不译
        // 强调色已写入副本的各色
        assert_ne!(now.app.appearance.themes[0].light.accent, standard().light.accent);
        assert_eq!(themes.state().borrow().light["accent"], now.app.appearance.themes[0].light.accent);
        settings.update(|app, _| app.appearance.theme = STANDARD.into()).unwrap();
        assert_eq!(themes.duplicate().unwrap().name, "冷灰 副本 2"); // 不译

        let color = |slot, value: &str| ThemeChange::Color { side: Side::Light, slot, value: value.into() };
        let edited = themes.change(&first.id, color(Slot::Tertiary, "#CCC")).unwrap();
        let tertiary = edited.light.iter().find(|item| item.slot == Slot::Tertiary).unwrap();
        assert_eq!((tertiary.value.as_str(), tertiary.warning.as_deref()), ("#cccccc", Some("对比度 1.4，偏低"))); // 不译
        assert!(edited.dark.iter().all(|item| item.warning.is_none()) && edited.light.len() == 14);
        assert_eq!(themes.change(&first.id, ThemeChange::Name { name: "  晨雾 ".into() }).unwrap().name, "晨雾"); // 不译
        assert_eq!(themes.change(&first.id, ThemeChange::Corner { corner: 0 }).unwrap().corner, 0);
        for change in [color(Slot::Text, "red"), ThemeChange::Name { name: " ".into() }, ThemeChange::Corner { corner: 29 }] {
            assert_eq!(themes.change(&first.id, change).unwrap_err().code, ErrorCode::Invalid);
        }
        assert_eq!(themes.edit(&first.id).unwrap(), settings.get().app.appearance.themes.iter().find(|theme| theme.id == first.id).map(editor).unwrap());
        for id in [STANDARD, "none"] {
            let code = if id == STANDARD { ErrorCode::Disabled } else { ErrorCode::NotFound };
            assert_eq!([themes.edit(id).unwrap_err().code, themes.change(id, color(Slot::Text, "#000")).unwrap_err().code, themes.delete(id).unwrap_err().code], [code; 3]);
        }

        settings.update(|app, _| app.appearance.theme = first.id.clone()).unwrap();
        themes.delete(&first.id).unwrap();
        let now = settings.get();
        assert!(now.app.appearance.theme == STANDARD && now.app.appearance.themes.len() == 1 && themes.state().borrow().light["accent"] == standard().light.accent);
    }

    #[test]
    fn glass_is_blocked_by_the_system_first() {
        let machine = crate::sys::demo::Machine::new();
        let settings = Arc::new(Store::memory(crate::settings::defaults(), crate::settings::usage_defaults()));
        let themes = Themes::start(&machine.clone().system(), settings);
        let blocked = || themes.state().borrow().glass.blocked;
        themes.block(Some(GlassBlock::Slow));
        assert_eq!(blocked(), Some(GlassBlock::Slow));
        *machine.glass_block.lock().unwrap() = Some(GlassBlock::Contrast);
        themes.refresh();
        assert_eq!(blocked(), Some(GlassBlock::Contrast));
        *machine.glass_block.lock().unwrap() = None;
        themes.block(None);
        assert_eq!(blocked(), None);
    }
}
