use super::*;
use crate::i18n;
use crate::sys::demo::Machine;
use std::collections::{BTreeMap, BTreeSet};

fn demo() -> App {
    App::demo(crate::sys::demo::system())
}

fn items(app: &App, audience: Audience) -> Vec<FormItem> {
    let sections = form(app, audience, None).sections;
    sections.into_iter().flat_map(|section| section.groups).flat_map(|group| group.items).filter(|item| !matches!(item.kind, FormKind::Slot { .. })).collect()
}

/// 与实际一致：值先经 JSON 往返，不能识别的视为无效
fn change(app: &App, audience: Audience, path: &str, value: Value) -> Option<ErrorCode> {
    match serde_json::from_value::<FormValue>(value) {
        Ok(value) => super::change(app, audience, path, value).err().map(|error| error.code),
        Err(_) => Some(ErrorCode::Invalid),
    }
}

fn phone(app: &App, path: &str, value: Value) -> Option<ErrorCode> {
    change(app, Audience::Phone, path, value)
}

/// 每一项的有效取值都能写入，且只影响自身；无效的一律拒绝
#[test]
fn every_item_can_be_written() {
    for audience in [Audience::Desktop, Audience::Phone] {
        let app = demo();
        app.settings.update(|settings, usage| {
            settings.watch.session_limit_gb = 8;
            settings.watch.shortage = Response::Terminate;
            settings.watch.gpu = Response::Notify;
            settings.alerts.quiet_hours = true;
            (usage.currency, usage.rate_source) = (Currency::Cny, RateSource::Manual);
        }).unwrap();
        let before = app.settings.get();
        let restore = || app.settings.update(|settings, usage| (*settings, *usage) = (before.app.clone(), before.usage.clone())).unwrap();
        let all = items(&app, audience);
        assert!(all.len() > 80);
        assert_eq!(all.iter().map(|item| &item.path).collect::<BTreeSet<_>>().len(), all.len(), "各项的路径不重复");
        let odd = [("watch.protectedProcesses", json!([" "]))];
        for item in all.iter().filter(|item| item.enabled) {
            let path = item.path.as_str();
            let (good, bad): (Vec<Value>, Vec<Value>) = match &item.kind {
                FormKind::Toggle => (vec![json!(item.value != FormValue::Flag(true))], vec![json!(0), json!(1), json!(null)]),
                FormKind::Number { min, max, .. } => (vec![json!(min), json!(max), json!(f64::from(*max))], vec![json!(min - 1), json!(max + 1), json!(12.5), json!(true)]),
                FormKind::Rate { .. } => (vec![json!(7.1), json!(7)], vec![json!(0), json!(-1), json!(true)]),
                FormKind::Choice { options } => (options.iter().filter(|option| option.value != "custom").map(|option| json!(option.value)).collect(), vec![json!(1), json!(true)]),
                FormKind::Order { options, minimum, maximum } => {
                    let values: Vec<&str> = options.iter().map(|option| option.value.as_str()).collect();
                    let reversed: Vec<&str> = values.iter().rev().take(maximum.unwrap_or(99) as usize).copied().collect();
                    let (mut good, mut bad) = (vec![json!(reversed)], vec![json!([values[0], values[0]]), json!(["无"])]);
                    if *minimum == 0 { good.push(json!([])) } else { bad.push(json!([])) }
                    if maximum.is_some() {
                        bad.push(json!(values));
                    }
                    (good, bad)
                }
                FormKind::Names => (vec![json!(["甲", "乙 丙"]), json!([])], vec![json!([1]), json!(vec!["x"; 201]), json!(["x".repeat(201)])]),
                FormKind::Time => (vec![json!(0), json!(1439)], vec![json!(-1), json!(1440), json!(true)]),
                FormKind::Color { .. } => (vec![json!("#123456"), json!(null)], vec![json!(12)]),
                FormKind::Theme { .. } => (vec![json!("cool"), json!("mint")], vec![json!(null)]),
                FormKind::Icon { .. } => (vec![json!("app"), json!("builtin")], vec![json!("data:image/png;base64,AAAA"), json!(3)]),
                FormKind::Folder { .. } => (vec![json!(""), json!(std::env::temp_dir()), json!("~/x")], vec![json!("relative/x"), json!("/".to_string() + &"x".repeat(2000)), json!(1)]),
                FormKind::Slot { .. } => unreachable!(),
            };
            for value in good {
                assert_eq!(change(&app, audience, path, value.clone()), None, "{path} = {value}");
                let now = app.settings.get();
                let mut differing = BTreeSet::new();
                for (section, after) in json!(now.app).as_object().unwrap() {
                    if json!(before.app)[section] != *after {
                        differing.insert(section.clone());
                    }
                }
                if now.usage != before.usage {
                    differing.insert("usage".into());
                }
                assert!(differing.iter().all(|section| path.starts_with(section.as_str())), "{path} 只影响自身：{differing:?}");
                restore();
            }
            for value in bad.into_iter().chain([json!("不存在的值"), json!(1e300), json!({ "a": 1 })]) {
                // 名称列表之外的文字才是无效的；文件夹另作核对
                assert!(change(&app, audience, path, value.clone()).is_some(), "{path} = {value}");
                assert_eq!((&app.settings.get().app, &app.settings.get().usage), (&before.app, &before.usage), "{path} 被无效的值改动");
            }
        }
        for (path, value) in odd {
            assert_eq!(change(&app, audience, path, value), None);
            assert!(app.settings.get().app.watch.protected_processes.is_empty(), "空白的名称不保存");
        }
    }
}

#[test]
fn values_reach_their_settings() {
    let app = demo();
    let now = || app.settings.get();
    assert_eq!(phone(&app, "alerts.waitingDelay", json!(45)), None);
    assert_eq!(now().app.alerts.waiting_delay, 45);
    assert_eq!(phone(&app, "watch.preset", json!("full")), None);
    assert_eq!(settings_preset(&app), Some(Preset::Full));
    assert_eq!(phone(&app, "watch.preset", json!("custom")), Some(ErrorCode::Invalid), "没有“自定义”可选时");
    assert_eq!((phone(&app, "watch.leakMinutes", json!(9)), phone(&app, "watch.leak", json!("ignore")), settings_preset(&app)), (None, None, None));
    assert_eq!((phone(&app, "watch.preset", json!("custom")), now().app.watch.leak), (None, Response::Ignore));
    assert_eq!(phone(&app, "panel.textSize", json!("large")), None);
    assert_eq!(now().app.panel.fonts, FONTS[2].1);
    assert_eq!((phone(&app, "panel.openingPage", json!("usage")), now().app.panel.opening_page), (None, Some(PanelPage::Usage)));
    assert_eq!((phone(&app, "panel.openingPage", json!("")), now().app.panel.opening_page), (None, None));
    assert_eq!(phone(&app, "usage.currency", json!("CNY")), None);
    assert_eq!(phone(&app, "usage.rateSource", json!("manual")), None);
    assert_eq!((phone(&app, "usage.rate", json!(7.25)), now().usage.exchange_rates.get("CNY")), (None, Some(&7.25)));
    assert_eq!((phone(&app, "sessions.hidden", json!(["  ", "演示"])), now().app.sessions.hidden.clone()), (None, vec!["演示".to_string()]));
    assert_eq!((phone(&app, "appearance.accent", json!("#AABBCC")), now().app.appearance.accent.as_deref()), (None, Some("#aabbcc")));
    assert_eq!(app.themes.state().borrow().light["accent"], now().app.appearance.accent.as_deref().map(|accent| themes::accented(&themes::standard().light, accent, false).accent).unwrap());
    assert_eq!((phone(&app, "appearance.accent", json!(null)), now().app.appearance.accent.as_deref()), (None, None));
}

fn settings_preset(app: &App) -> Option<Preset> {
    crate::settings::preset(&app.settings.get().app.watch)
}

#[test]
fn pictures_are_drawn_again() {
    let app = demo();
    let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let path = "appearance.icons.claude";
    assert_eq!(phone(&app, path, json!(format!("data:image/png;base64,{dot}"))), None);
    let saved = app.settings.get().app.appearance.icons["claude"].clone();
    assert!(saved != dot && BASE64_STANDARD.decode(&saved).is_ok() && app.icons.look("claude") == IconLook::Picture);
    assert!(items(&app, Audience::Phone).iter().any(|item| item.path == path && item.value == FormValue::Text("custom".into())));
    assert_eq!(phone(&app, "appearance.icons.other", json!("builtin")), Some(ErrorCode::NotFound), "不能写入清单之外的图标");
    // 由电脑选取
    let file = std::env::temp_dir().join(format!("sessions-helper-icon-{}", uuid::Uuid::new_v4()));
    std::fs::write(&file, BASE64_STANDARD.decode(dot).unwrap()).unwrap();
    assert!(choose_icon(&app, "appearance.icons.codex", &file).is_ok() && app.icons.look("codex") == IconLook::Picture);
    assert_eq!(choose_icon(&app, "appearance.icons.other", &file).unwrap_err().code, ErrorCode::NotFound);
    std::fs::write(&file, "text").unwrap();
    assert_eq!(choose_icon(&app, "appearance.icons.codex", &file).unwrap_err().code, ErrorCode::Invalid);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn what_is_not_listed_is_refused() {
    let app = demo();
    for path in ["phone.enabled", "phone.port", "phone.canChange", "tools.claudeFolder", "backups.folder", "appearance.themes", "", ".", "alerts", "watch..leak", "usage", "usage.exchangeRates", "menuBar.symbols"] {
        assert_eq!(phone(&app, path, json!(true)), Some(ErrorCode::NotFound), "{path}");
    }
    app.settings.update(|settings, _| settings.watch.leak = Response::Ignore).unwrap();
    assert_eq!(phone(&app, "watch.leakMinutes", json!(9)), Some(ErrorCode::Disabled));
    assert_eq!(change(&app, Audience::Desktop, "phone.canChange", json!(false)), None);
    assert_eq!(phone(&app, "alerts.waitingDelay", json!(5)), Some(ErrorCode::Locked));
    assert!(!form(&app, Audience::Phone, None).can_change);
    assert_eq!(change(&app, Audience::Desktop, "alerts.waitingDelay", json!(5)), None, "电脑上不受此限制");
    assert_eq!(change(&app, Audience::Desktop, "", json!(null)), Some(ErrorCode::NotFound), "专用部件没有值");
}

/// 与原版相同的清单：除已知的不同之外，逐项比较。由 fixtures/phone/ 核对，中英文各一次
#[test]
fn the_phone_form_is_the_same_as_the_original() {
    for (language, text) in [(Language::Chinese, include_str!("../../../fixtures/phone/settings.json")), (Language::English, include_str!("../../../fixtures/phone/settings.en.json"))] {
        i18n::with(language, || {
            let app = demo();
            // 原版的菜单栏能在图标旁写字，与 GNOME 相当
            let mut info = (**app.shell.info().borrow()).clone();
            info.abilities.tray = TrayKind::Menu;
            app.settings.update(|settings, _| {
                settings.appearance.language = if language == Language::Chinese { LanguageChoice::Chinese } else { LanguageChoice::English };
                settings.backups.folder = "/backups".into();
            }).unwrap();
            let ours = json!(Form { can_change: true, sections: sections::list(&app, Audience::Phone, None, &info) });
            let mut theirs: Value = serde_json::from_str(text).unwrap();
            // 称呼为设备名称；没有菜单栏；单位为像素；演示的电脑没有桌面应用
            let whole: &[(&str, &str)] = &[("菜单栏", "托盘"), ("Menu Bar", "Tray"), ("点", "像素"), ("pt", "px"), ("桌面应用的图标", "桌面应用（未安装）"), ("Desktop App Icon", "App (Not Installed)")];
            let parts: &[(&str, &str)] = &[("显示在菜单栏面板的标题旁", "显示在面板的标题旁"), ("the title of the menu bar panel", "the panel title"), ("this Mac", "this computer"), ("This Mac", "This computer"), ("the Mac", "Demo PC"), ("Mac", "Demo PC")];
            type Pairs<'a> = &'a [(&'a str, &'a str)];
            fn replace(value: &mut Value, whole: Pairs, parts: Pairs) {
                match value {
                    Value::String(text) => *text = match whole.iter().find(|(old, _)| old == text) {
                        Some((_, new)) => new.to_string(),
                        None => parts.iter().fold(std::mem::take(text), |text, (old, new)| text.replace(old, new)),
                    },
                    Value::Array(list) => list.iter_mut().for_each(|value| replace(value, whole, parts)),
                    Value::Object(map) => map.values_mut().for_each(|value| replace(value, whole, parts)),
                    _ => {}
                }
            }
            replace(&mut theirs, whole, parts);
            let mut different = vec![];
            let sections = |value: &Value| value["sections"].as_array().unwrap().clone();
            assert_eq!(sections(&ours).len(), sections(&theirs).len());
            for (a, b) in sections(&ours).iter().zip(&sections(&theirs)) {
                let head = |value: &Value| (value["id"].clone(), value["title"].clone(), value["summary"].clone(), value["groups"].as_array().unwrap().len());
                assert_eq!(head(a), head(b));
                for (a, b) in a["groups"].as_array().unwrap().iter().zip(b["groups"].as_array().unwrap()) {
                    if (&a["title"], &a["note"]) != (&b["title"], &b["note"]) {
                        different.push(format!("{} ≠ {}", a["note"], b["note"]));
                    }
                    let (a, b) = (a["items"].as_array().unwrap(), b["items"].as_array().unwrap());
                    assert_eq!(a.iter().map(|item| &item["path"]).collect::<Vec<_>>(), b.iter().map(|item| &item["path"]).collect::<Vec<_>>());
                    for (a, b) in a.iter().zip(b) {
                        // 提示音因系统而异
                        let (mut a, mut b) = (a.clone(), b.clone());
                        if a["path"].as_str().unwrap().ends_with("Sound") {
                            for item in [&mut a, &mut b] {
                                item["options"].as_array_mut().unwrap().truncate(2);
                            }
                        }
                        if a != b {
                            different.push(format!("{a}\n≠ {b}"));
                        }
                    }
                }
            }
            assert!(different.is_empty(), "{}", different.join("\n"));
        });
    }
}

/// 本机做不到的不列出，也不能写入；已有的值原样保留
#[test]
fn abilities_decide_what_is_offered() {
    let app = demo();
    app.settings.update(|settings, _| {
        Preset::Full.apply(&mut settings.watch);
        settings.watch.session_limit_gb = 4;
    }).unwrap();
    let mut info = (**app.shell.info().borrow()).clone();
    let all = |info: &AppInfo| sections::list(&app, Audience::Desktop, None, info).into_iter().flat_map(|section| section.groups).flat_map(|group| group.items).collect::<Vec<_>>();
    let has = |items: &[FormItem], path: &str| items.iter().any(|item| item.path == path);
    let whole = all(&info);
    assert!(["sessions.showCloud", "sessions.openOnClick", "alerts.skipWhenFrontmost", "watch.gpu", "watch.graceSeconds", "watch.sessionLimit"].iter().all(|path| has(&whole, path)));

    info.abilities = Abilities { tray: TrayKind::Click, pause: false, intervene: false, graceful: false, gpu: false, frontmost: false, cloud: false, links: vec![] };
    let less = all(&info);
    for path in ["menuBar.style", "sessions.showCloud", "sessions.openOnClick", "alerts.skipWhenFrontmost", "watch.gpu", "watch.graceSeconds", "watch.protectedProcesses", "watch.sessionLimit", "watch.leakOnlyWhenTight"] {
        assert!(!has(&less, path), "{path}");
    }
    for item in less.iter().filter(|item| ["watch.leak", "watch.leftover", "watch.shortage", "watch.cpu"].contains(&item.path.as_str())) {
        let FormKind::Choice { options } = &item.kind else { panic!() };
        assert_eq!((options.iter().map(|option| option.value.as_str()).collect::<Vec<_>>(), &item.value), (vec!["ignore", "notify"], &FormValue::Text("notify".into())), "{}", item.path);
    }
    let preset = less.iter().find(|item| item.path == "watch.preset").unwrap();
    assert!(!preset.enabled && preset.pinned && preset.value == FormValue::Text("notify".into()));
    assert_eq!(app.settings.get().app.watch.leftover, Response::Terminate);
    let gpu = |items: &[FormItem]| items.iter().any(|item| matches!(&item.kind, FormKind::Order { options, .. } if options.iter().any(|option| option.value == "gpu")));
    assert!(gpu(&whole) && !gpu(&less));
}

/// 桌面的一份：各节与主窗口的页对应，专用部件各出现一次（通知的提示在两页）
#[test]
fn the_desktop_form_has_every_slot() {
    let app = demo();
    app.settings.update(|settings, usage| {
        settings.phone.enabled = true;
        (usage.currency, usage.rate_source) = (Currency::Cny, RateSource::Auto);
    }).unwrap();
    let whole = form(&app, Audience::Desktop, None);
    assert_eq!(whole.sections.iter().map(|section| section.id.as_str()).collect::<Vec<_>>(), ["appearance", "menuBar", "panel", "sessions", "alerts", "watch", "usage", "backups", "phone", "general"]);
    let slots: Vec<FormSlot> = whole.sections.iter().flat_map(|section| &section.groups).flat_map(|group| &group.items).filter_map(|item| match item.kind { FormKind::Slot { slot } => Some(slot), _ => None }).collect();
    use FormSlot::*;
    assert_eq!(slots, [ThemeActions, ThemeEditor, NotifyStatus, NotifyStatus, UsageActions, RateStatus, BackupActions, BackupItems, PhoneStatus, PhoneDevices, LoginItem, Updates, SettingsFile, DataFolder, About]);
    for section in &whole.sections {
        assert_eq!(form(&app, Audience::Desktop, Some(&section.id)).sections, std::slice::from_ref(section));
    }
    assert!(form(&app, Audience::Desktop, Some("none")).sections.is_empty());
    let texts = serde_json::to_string(&whole).unwrap();
    assert!(!texts.contains("Mac") && !texts.contains("菜单栏"));
    // 手机上没有专用部件、文件夹与手机访问自身的设置
    let phone = form(&app, Audience::Phone, None);
    let text = serde_json::to_string(&phone).unwrap();
    assert!(phone.sections.len() == 8 && !text.contains("\"slot\"") && !text.contains("pinned") && !text.contains("\"folder\"") && !text.contains("\"phone."));
}

#[test]
fn everything_is_translated() {
    i18n::with(Language::English, || {
        for (tray, intervene, platform) in [(TrayKind::Click, true, Platform::Windows), (TrayKind::Menu, false, Platform::Linux), (TrayKind::None, true, Platform::Linux)] {
            let app = App::demo(Machine::new().system());
            app.settings.update(|settings, usage| {
                settings.phone.enabled = true;
                settings.alerts.quiet_hours = true;
                settings.panel.fonts.body = 12;
                (usage.currency, usage.rate_source, usage.auto_sync) = (Currency::Cny, RateSource::Manual, intervene);
            }).unwrap();
            let mut info = (**app.shell.info().borrow()).clone();
            (info.abilities.tray, info.abilities.intervene, info.platform) = (tray, intervene, platform);
            for audience in [Audience::Desktop, Audience::Phone] {
                let text = serde_json::to_string(&sections::list(&app, audience, None, &info)).unwrap();
                let left: String = text.chars().filter(|c| ('\u{3000}'..='\u{9fff}').contains(c) || ('\u{ff00}'..='\u{ffef}').contains(c)).collect();
                assert_eq!(left, "简体中文");
            }
        }
    });
}

/// 浏览器中演示所用的桌面清单与其译文。清单改变后以环境变量 UPDATE_FIXTURES=1 运行一次，重新写出
#[test]
fn demo_form_is_current() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/demo/");
    let write = |name: &str, text: String| std::fs::write(format!("{folder}{name}"), text).unwrap();
    let read = |name: &str| serde_json::from_str::<Value>(&std::fs::read_to_string(format!("{folder}{name}")).unwrap()).unwrap();
    let shown = |language| i18n::with(language, || json!(form(&demo(), Audience::Desktop, None)));
    fn pairs(a: &Value, b: &Value, map: &mut BTreeMap<String, String>) {
        match (a, b) {
            (Value::Object(a), Value::Object(b)) => a.iter().for_each(|(key, value)| pairs(value, &b[key], map)),
            (Value::Array(a), Value::Array(b)) => a.iter().zip(b).for_each(|(a, b)| pairs(a, b, map)),
            (Value::String(a), Value::String(b)) if a != b => drop(map.insert(a.clone(), b.clone())),
            _ => {}
        }
    }
    let (chinese, mut translated) = (shown(Language::Chinese), BTreeMap::new());
    pairs(&chinese, &shown(Language::English), &mut translated);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        write("form.json", serde_json::to_string_pretty(&chinese).unwrap() + "\n");
        // 其余由 scripts/fixtures.swift 写出，次序与写法不变
        let mut all = read("en.json").as_object().unwrap().clone();
        all.extend(translated.iter().map(|(text, translation)| (text.clone(), json!(translation))));
        let lines: Vec<String> = all.iter().map(|(text, translation)| format!("  {} : {translation}", json!(text))).collect();
        write("en.json", format!("{{\n{}\n}}", lines.join(",\n")));
    }
    assert_eq!(read("form.json"), chinese);
    let english = read("en.json");
    for (text, translation) in translated {
        assert_eq!(english[&text], translation.as_str(), "{text}");
    }
}
