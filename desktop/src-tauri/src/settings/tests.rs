use super::*;
use crate::contract::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const MACOS: &str = include_str!("../../../fixtures/settings/macos.json");
const DESKTOP: &str = include_str!("../../../fixtures/settings/desktop.json");
const DEFAULTS: &str = include_str!("../../../fixtures/settings/defaults.json");

fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn store() -> Store {
    Store::memory(defaults(), usage_defaults())
}

fn merged(section: &str, key: &str, value: Value) -> AppSettings {
    merge(&json!({ section: { key: value } })).unwrap()
}

#[test]
fn defaults_are_those_of_the_original() {
    assert_eq!(value(&store().export()), value(DEFAULTS));
}

/// 由 macOS 版导出的文件导入再导出，内容相同；本机没有的文件夹置空并列出
#[test]
fn files_travel_between_the_systems() {
    let store = store();
    let notes = store.import(MACOS.as_bytes(), Path::new("/home/demo")).unwrap().unwrap();
    assert_eq!(notes.len(), 1);
    let mut expected = value(MACOS);
    expected["app"]["tools"]["claudeFolder"] = json!("");
    assert_eq!(value(&store.export()), expected);
    let state = store.get();
    assert_eq!((state.app.appearance.themes[0].name.as_str(), state.app.menu_bar.symbols["cpu"].as_str(), state.language), ("海边", "bolt", Language::English));
    assert_eq!(state.usage.rate_at(), Some(1_797_307_200_500));
    assert_eq!((state.usage.rate(Currency::Cny), state.usage.rate(Currency::Jpy), state.usage.rate(Currency::Thb)), (6.8421, 151.25, 33.5));

    let own = self::store();
    own.import(DESKTOP.as_bytes(), Path::new("/home/demo")).unwrap().unwrap();
    let mut expected = value(DESKTOP);
    (expected["app"]["tools"]["claudeFolder"], expected["app"]["backups"]["folder"]) = (json!(""), json!(""));
    assert_eq!(value(&own.export()), expected);
}

#[test]
fn exports_are_tidy() {
    let text = store().export();
    assert!(text.ends_with("}\n") && text.contains("\n  \"app\": {") && !text.contains(".0") && !text.contains("null"), "{text}");
    let keys: Vec<&str> = text.lines().filter(|line| line.starts_with("    \"")).collect();
    assert!(keys.iter().position(|key| key.contains("alerts")) < keys.iter().position(|key| key.contains("appearance")));
}

#[test]
fn one_bad_entry_does_not_spoil_the_others() {
    let given = json!({
        "panel": { "width": "宽", "refreshSeconds": 5, "pages": ["usage", "nothing", "usage", 3], "openingPage": "nothing" },
        "sessions": { "hidden": ["a", 1], "quietMinutes": 30.0 },
        "watch": { "leak": "explode", "leakGrowthMB": 99_999_999_999_i64, "graceSeconds": -4 },
        "appearance": { "accent": null, "icons": { "claude": "builtin", "codex": 3 }, "themes": [
            { "id": "x", "name": "甲", "light": { "ground": "#123456", "surface": "blue" }, "corner": "round" }, { "id": "无名" }, 5,
        ] },
        "menuBar": { "items": "waiting" }, "alerts": 3, "unknown": { "a": 1 },
    });
    let s = merge(&given).unwrap();
    assert_eq!((s.panel.width, s.panel.refresh_seconds, s.panel.pages.as_slice(), s.panel.opening_page), (560, 5, [PanelPage::Usage].as_slice(), None));
    assert!(s.sessions.hidden.is_empty() && s.sessions.quiet_minutes == 30);
    assert_eq!((s.watch.leak, s.watch.leak_growth_mb, s.watch.grace_seconds), (Response::Notify, 1_048_576, 0));
    assert_eq!(s.appearance.icons.len(), 1);
    let theme = &s.appearance.themes[0];
    assert!(s.appearance.themes.len() == 1 && theme.light.ground == "#123456" && theme.light.surface == "#ffffff" && theme.dark == crate::themes::standard().dark && theme.corner == 18);
    assert_eq!((s.menu_bar, s.alerts), (defaults().menu_bar, defaults().alerts));
    assert!(merge(&json!([])).is_none() && merge(&json!({})).unwrap() == defaults());
}

#[test]
fn older_files() {
    let s = merge(&json!({ "panel": { "textSize": "large", "width": 480 } })).unwrap();
    assert_eq!((s.panel.fonts, s.panel.width), (Fonts { body: 17, note: 15, figure: 23 }, 560));
    assert_eq!(merged("panel", "pages", json!([])).panel.pages, [PanelPage::Sessions]);
    // 真假与数字不互相代替
    assert!(merged("sessions", "showIdle", json!(0)).sessions.show_idle);
    assert_eq!(merged("panel", "width", json!(true)).panel.width, 560);
}

#[test]
fn usage_settings() {
    let s = merge_usage(&json!({ "refreshInterval": 1, "retainDays": 99_999, "currency": "XYZ", "todayItems": ["tokens", "requests", "cost"], "autoSync": "yes", "rateFetchedAt": null })).unwrap();
    assert_eq!((s.refresh_interval, s.retain_days, s.currency, s.today_items.as_slice(), s.auto_sync), (5, 3650, Currency::Usd, [TodayItem::Tokens, TodayItem::Requests].as_slice(), true));
    assert_eq!(merge_usage(&json!({ "todayItems": ["tokens", "else"] })).unwrap().today_items, [TodayItem::Cost]);
}

#[test]
fn imports_keep_the_retention() {
    let store = store();
    store.update(|_, usage| usage.retain_days = 200).unwrap();
    assert!(store.import(b"{\"usage\":{}}", Path::new("/")).is_none() && store.import(b"[]", Path::new("/")).is_none() && store.import(b"?", Path::new("/")).is_none());
    store.import(br#"{"app":{},"usage":{"currency":"EUR"}}"#, Path::new("/")).unwrap().unwrap();
    assert_eq!((store.get().usage.retain_days, store.get().usage.currency), (200, Currency::Eur));
    store.import(br#"{"app":{"phone":{"port":9000}}}"#, Path::new("/")).unwrap().unwrap();
    assert_eq!((store.get().app.phone.port, store.get().usage.currency), (9000, Currency::Eur));
    // 以记事本或 PowerShell 改过的，开头可能有字节顺序标记
    store.import("\u{feff}{\"app\":{\"phone\":{\"port\":9001}}}".as_bytes(), Path::new("/")).unwrap().unwrap();
    assert_eq!(store.get().app.phone.port, 9001);
    store.reset().unwrap();
    assert_eq!((store.get().app.clone(), store.get().usage.retain_days, store.get().usage.currency), (defaults(), 200, Currency::Usd));
}

fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("sessions-helper-settings-{}", uuid::Uuid::new_v4()))
}

#[test]
fn changes_are_saved_at_once() {
    let folder = folder();
    let open = || Store::open(&folder, vec!["zh-CN".into()]);
    let store = open();
    let (mut watch, first) = (store.watch(), store.get().revision);
    watch.mark_unchanged();
    store.update(|_, _| ()).unwrap();
    assert!(!watch.has_changed().unwrap() && !folder.exists());
    store.update(|app, _| app.panel.width = 5000).unwrap();
    assert!(watch.has_changed().unwrap());
    assert_eq!((store.get().revision, store.get().app.panel.width, open().get().app.panel.width), (first + 1, 1200, 1200));
    std::fs::write(folder.join("settings.json"), format!("\u{feff}{}", store.export())).unwrap();
    assert!(open().get().app.panel.width == 1200 && !folder.join("settings.json.damaged").exists(), "开头有字节顺序标记的照常读取");
    std::fs::write(folder.join("settings.json"), "{ 写到一半").unwrap();
    assert_eq!(open().get().app, defaults());
    assert!(folder.join("settings.json.damaged").exists());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_interface_remembers() {
    let folder = folder();
    let ui = UiStore::open(&folder);
    let patch = |value: Value| serde_json::from_value::<UiPatch>(value).unwrap();
    ui.set(patch(json!({ "panelPage": "usage", "usageRange": { "kind": "custom", "from": 1, "to": null }, "panelMetric": "duration", "requestPageSize": 33, "requestColumns": [] }))).unwrap();
    let state = UiStore::open(&folder).get();
    assert_eq!((state.panel_page, state.usage_range, state.panel_metric, state.request_page_size, state.request_columns.len()), (PanelPage::Usage, UsageRange::Week, UsageMetric::Tokens, 20, 10));
    ui.set(patch(json!({ "usageRange": { "kind": "all" }, "requestColumns": ["time", "cost"] }))).unwrap();
    std::fs::write(folder.join("ui.json"), std::fs::read_to_string(folder.join("ui.json")).unwrap().replace("\"usage\"", "\"elsewhere\"")).unwrap();
    let state = UiStore::open(&folder).get();
    assert_eq!((state.panel_page, state.usage_range, state.request_columns), (PanelPage::Sessions, UsageRange::All, vec![RequestColumn::Time, RequestColumn::Cost]));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn names_and_hours() {
    let patterns = |list: &[&str]| list.iter().map(|text| text.to_string()).collect::<Vec<_>>();
    assert!(matches("My Draft", &patterns(&["", " draft "])) && !matches("My Draft", &patterns(&["", "  "])) && !matches("草稿", &patterns(&["稿件"])));
    let at = |hour, minute| Local.with_ymd_and_hms(2026, 12, 1, hour, minute, 0).unwrap().timestamp_millis();
    let mut alerts = Alerts { quiet_hours: true, ..defaults().alerts };
    assert!(in_quiet_hours(&alerts, at(23, 0)) && in_quiet_hours(&alerts, at(7, 59)) && !in_quiet_hours(&alerts, at(8, 0)) && !in_quiet_hours(&alerts, at(22, 59)));
    (alerts.quiet_from, alerts.quiet_to) = (60, 120);
    assert!(in_quiet_hours(&alerts, at(1, 0)) && !in_quiet_hours(&alerts, at(2, 0)));
    alerts.quiet_to = 60;
    assert!(!in_quiet_hours(&alerts, at(1, 0)));
}

#[test]
fn presets() {
    let mut watch = defaults().watch;
    assert_eq!(preset(&watch), Some(Preset::Notify));
    for each in Preset::ALL {
        each.apply(&mut watch);
        assert_eq!(preset(&watch), Some(each));
    }
    assert_eq!(watch.cpu, Response::Notify, "自动干预不涉及处理器空转");
    watch.leak = Response::Ignore;
    assert_eq!(preset(&watch), None);
    let older = json!({ "watch": { "leak": "pause", "leftover": "terminate", "sessionLimit": "pause", "shortage": "terminate", "cpu": "lowerPriority", "gpu": "lowerPriority" } });
    let older = merge(&older).unwrap().watch;
    assert_eq!((older.cpu, older.gpu), (Response::Notify, Response::Notify), "早先设为降低优先级的，改为仅提醒");
}
