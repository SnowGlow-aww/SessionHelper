//! 设置清单：桌面与手机的设置页都由它绘制，并按它核对、写回更改。移植自原版 `Web/PhoneForm.swift`，由“phone”部分实现，见 DESIGN.md 第 2.5 节。

use crate::context::{App, Reply};
use crate::contract::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// 全部设置，另有文件夹与专用部件的位置
    Desktop,
    /// 不含手机访问自身的设置（以免手机把自己锁在外面）、文件夹、`slot` 与 `pinned`
    Phone,
}

/// section 为节的 id：appearance、menuBar、panel、sessions、alerts、watch、usage、phone、backups、general；`None` 为全部。没有此节时 sections 为空
pub fn form(app: &App, audience: Audience, section: Option<&str>) -> Form {
    let mut form = crate::demo::form();
    form.can_change = app.settings.get().app.phone.can_change;
    form.sections.retain(|item| section.is_none_or(|section| item.id == section));
    if audience == Audience::Phone {
        form.sections.retain(|item| !["phone", "general"].contains(&item.id.as_str()));
        for group in form.sections.iter_mut().flat_map(|section| &mut section.groups) {
            group.items.retain(|item| !matches!(item.kind, FormKind::Slot { .. } | FormKind::Folder { .. }));
        }
        form.sections.iter_mut().for_each(|section| section.groups.retain(|group| !group.items.is_empty()));
    }
    form
}

/// 在清单中找到该项，核对是否可改、类型与范围，再写入。清单之外的一律为 `NotFound`；手机而 `phone.canChange` 为假时为 `Locked`
pub fn change(app: &App, audience: Audience, path: &str, value: FormValue) -> Reply<()> {
    if audience == Audience::Phone && !app.settings.get().app.phone.can_change {
        return Err(ErrorInfo::new(ErrorCode::Locked, crate::t!("{0} 上已关闭“允许手机修改设置”", app.system.host.device())));
    }
    let form = form(app, audience, None);
    let item = form.sections.iter().flat_map(|section| &section.groups).flat_map(|group| &group.items).find(|item| item.path == path).ok_or_else(ErrorInfo::not_found)?;
    // 空实现：只处理可以直接按路径写入的开关与数值
    match (&item.kind, value) {
        (FormKind::Toggle, FormValue::Flag(value)) => write(app, path, value.into()),
        (FormKind::Number { min, max, .. }, FormValue::Whole(value)) if (i64::from(*min)..=i64::from(*max)).contains(&value) => write(app, path, value.into()),
        (FormKind::Choice { options }, FormValue::Text(value)) if options.iter().any(|option| option.value == value) => write(app, path, value.into()),
        _ => Err(ErrorInfo::new(ErrorCode::Invalid, crate::t!("填写的内容无效"))),
    }
}

/// 按“节.键”写入一项
fn write(app: &App, path: &str, value: serde_json::Value) -> Reply<()> {
    let mut result = Ok(());
    app.settings.update(|settings, _| {
        let mut plain = serde_json::to_value(&*settings).unwrap_or_default();
        let slot = path.split('.').try_fold(&mut plain, |value, key| value.get_mut(key));
        match slot.map(|slot| *slot = value).and_then(|()| serde_json::from_value(plain).ok()) {
            Some(next) => *settings = next,
            None => result = Err(ErrorInfo::unsupported()),
        }
    })?;
    result
}
