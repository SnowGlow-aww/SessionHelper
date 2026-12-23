//! 设置清单：桌面与手机的设置页都由它绘制，并按它核对、写回更改。移植自原版 `Web/PhoneForm.swift`，见 DESIGN.md 第 2.5 节。
//!
//! 清单的内容在 [`sections`]。本机做不到的不列出；导入的设置中有这样的值时原样保留，只显示实际生效的。

mod sections;
#[cfg(test)]
mod tests;

use crate::context::{App, Reply};
use crate::contract::*;
use crate::settings::{Preset, FONTS};
use crate::themes::{self, colors};
use crate::{icons, t};
use base64::prelude::{Engine, BASE64_STANDARD};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// 全部设置，另有文件夹与专用部件的位置
    Desktop,
    /// 不含手机访问自身的设置（以免手机把自己锁在外面）、文件夹、`slot` 与 `pinned`
    Phone,
}

/// 可能询问系统（提示音的列表），因此只在后台线程调用。section 为节的 id：appearance、menuBar、panel、sessions、alerts、watch、usage、phone、backups、general；`None` 为全部。没有此节时 sections 为空
pub fn form(app: &App, audience: Audience, section: Option<&str>) -> Form {
    Form { can_change: app.settings.get().app.phone.can_change, sections: sections::list(app, audience, section, &app.shell.info().borrow().clone()) }
}

/// 写入磁盘，因此同样只在后台线程调用。在清单中找到该项，核对是否可改、类型与范围，再写入。清单之外的一律为 `NotFound`；手机而 `phone.canChange` 为假时为 `Locked`
pub fn change(app: &App, audience: Audience, path: &str, value: FormValue) -> Reply<()> {
    if audience == Audience::Phone && !app.settings.get().app.phone.can_change {
        return Err(ErrorInfo::new(ErrorCode::Locked, t!("{0} 上已关闭“允许手机修改设置”", app.shell.info().borrow().device)));
    }
    let form = form(app, audience, None);
    let mut items = form.sections.iter().flat_map(|section| &section.groups).flat_map(|group| &group.items).filter(|item| !matches!(item.kind, FormKind::Slot { .. }));
    let item = items.find(|item| item.path == path).ok_or_else(|| ErrorInfo::new(ErrorCode::NotFound, t!("没有此项设置，请刷新页面后再试")))?;
    if !item.enabled {
        return Err(ErrorInfo::new(ErrorCode::Disabled, t!("此项目前不可更改")));
    }
    let value = accept(&item.kind, value, &app.paths.home).ok_or_else(invalid)?;
    let mut written = false;
    let saved = app.settings.update(|settings, usage| written = write(settings, usage, path, value));
    if !written {
        return Err(invalid());
    }
    // 手机随即以新的样式重新载入，不等待转发状态的任务
    if path.starts_with("appearance.") {
        app.icons.refresh();
        app.themes.refresh();
    }
    saved
}

fn invalid() -> ErrorInfo {
    ErrorInfo::new(ErrorCode::Invalid, t!("填写的内容无效"))
}

/// 核对类型与取值，返回可写入的值。真假、数字与文字不互相代替
fn accept(kind: &FormKind, given: FormValue, home: &Path) -> Option<Value> {
    let known = |options: &[Choice], value: &str| options.iter().any(|option| option.value == value);
    // 12.0 与 12 相同
    let whole = |given: &FormValue| match given {
        FormValue::Whole(value) => Some(*value),
        FormValue::Real(value) if value.fract() == 0.0 && value.abs() < 1e15 => Some(*value as i64),
        _ => None,
    };
    let within = |given: &FormValue, min: i32, max: i32| whole(given).filter(|value| (i64::from(min)..=i64::from(max)).contains(value)).map(Value::from);
    match (kind, given) {
        (FormKind::Toggle, FormValue::Flag(value)) => Some(value.into()),
        (FormKind::Number { min, max, .. }, given) => within(&given, *min, *max),
        (FormKind::Time, given) => within(&given, 0, 1439),
        (FormKind::Choice { options }, FormValue::Text(value)) => known(options, &value).then(|| value.into()),
        (FormKind::Rate { .. }, FormValue::Whole(value)) => (1..1_000_000_000).contains(&value).then(|| json!(value as f64)),
        (FormKind::Rate { .. }, FormValue::Real(value)) => (value > 0.0 && value < 1e9).then(|| value.into()),
        (FormKind::Order { options, minimum, maximum }, FormValue::List(list)) => {
            let unique = list.iter().collect::<std::collections::HashSet<_>>().len() == list.len();
            let count = list.len() as u32;
            (unique && count >= *minimum && maximum.is_none_or(|maximum| count <= maximum) && list.iter().all(|value| known(options, value))).then(|| list.into())
        }
        (FormKind::Names, FormValue::List(list)) => {
            (list.len() <= 200 && list.iter().all(|name| name.chars().count() <= 200)).then(|| list.into_iter().filter(|name| !name.trim().is_empty()).collect())
        }
        (FormKind::Color { .. }, FormValue::Empty(())) => Some(Value::Null),
        (FormKind::Color { .. }, FormValue::Text(value)) => colors::components(&value).map(|c| colors::hex([c[0], c[1], c[2]], c[3]).into()),
        (FormKind::Theme { options }, FormValue::Text(value)) => options.iter().any(|option| option.value == value).then(|| value.into()),
        (FormKind::Icon { .. }, FormValue::Text(value)) => icon(&value),
        (FormKind::Folder { .. }, FormValue::Text(value)) => {
            let value = value.trim();
            (value.is_empty() || value.chars().count() <= 1024 && !value.contains('\0') && crate::files::expand(value, home).is_absolute()).then(|| value.into())
        }
        _ => None,
    }
}

/// 图片由手机缩小后传来；在此重新绘制，不保留原文件
fn icon(given: &str) -> Option<Value> {
    match given {
        "app" => Some(Value::Null),
        icons::CHOSEN_BUILT_IN => Some(given.into()),
        _ => {
            let data = given.strip_prefix("data:image/")?.split_once(',')?.1;
            let picture = icons::from_phone(&BASE64_STANDARD.decode(data).ok()?)?;
            Some(BASE64_STANDARD.encode(picture).into())
        }
    }
}

/// 写入一项；无法写入时返回假，设置不变。另有含义的各项在前，其余按“节.键”写入
fn write(settings: &mut AppSettings, usage: &mut UsageSettings, path: &str, value: Value) -> bool {
    match (path, value.as_str()) {
        // “自定义”只表示目前的状态，选取它不作更改
        ("panel.textSize" | "watch.preset", Some("custom")) => true,
        ("panel.textSize", Some(size)) => FONTS.iter().find(|(name, _)| *name == size).map(|(_, fonts)| settings.panel.fonts = fonts.clone()).is_some(),
        ("watch.preset", Some(preset)) => Preset::ALL.into_iter().find(|item| item.key() == preset).map(|preset| preset.apply(&mut settings.watch)).is_some(),
        ("panel.openingPage", Some("")) => {
            settings.panel.opening_page = None;
            true
        }
        ("usage.rate", None) => value.as_f64().map(|rate| usage.exchange_rates.insert(usage.currency.code().into(), rate)).is_some(),
        _ => match path.strip_prefix("usage.") {
            Some(key) => set(usage, key, value),
            None => set(settings, path, value),
        },
    }
}

/// value 为 `Null` 时去掉该键，即恢复为没有
fn set<T: serde::Serialize + serde::de::DeserializeOwned>(settings: &mut T, path: &str, value: Value) -> bool {
    let Ok(mut plain) = serde_json::to_value(&*settings) else { return false };
    let (parents, key) = path.rsplit_once('.').unwrap_or(("", path));
    let parent = parents.split('.').filter(|key| !key.is_empty()).try_fold(&mut plain, |value, key| value.get_mut(key));
    let Some(parent) = parent.and_then(Value::as_object_mut) else { return false };
    if value.is_null() {
        parent.shift_remove(key);
    } else {
        parent.insert(key.into(), value);
    }
    match serde_json::from_value(plain) {
        Ok(next) => {
            *settings = next;
            true
        }
        Err(_) => false,
    }
}

/// 由系统对话框选取图片：读取、裁好后写入
pub fn choose_icon(app: &App, path: &str, file: &Path) -> Reply<()> {
    let key = path.strip_prefix("appearance.icons.").filter(|key| icons::TOOLS.iter().any(|(name, _)| name == key)).ok_or_else(ErrorInfo::not_found)?;
    let unreadable = || ErrorInfo::new(ErrorCode::Invalid, t!("无法读取这张图片"));
    if std::fs::metadata(file)?.len() > 64 << 20 {
        return Err(unreadable());
    }
    let picture = icons::trimmed(&std::fs::read(file)?).ok_or_else(unreadable)?;
    let saved = app.settings.update(|settings, _| drop(settings.appearance.icons.insert(key.into(), BASE64_STANDARD.encode(picture))));
    app.icons.refresh();
    saved
}

/// 主题在清单中的预览。颜色可自由填写，交给网页之前一律重新生成
fn swatch(palette: &Palette) -> Swatch {
    Swatch { ground: themes::safe(&palette.ground), surface: themes::safe(&palette.surface), text: themes::safe(&palette.text), secondary: themes::safe(&palette.secondary), accent: themes::safe(&palette.accent) }
}
