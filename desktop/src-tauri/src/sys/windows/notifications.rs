//! 系统通知。以安装包写入开始菜单的应用标识发出；从源码运行时没有登记，此时不发，并如实告知。

use super::rules;
use crate::contract::{Choice, NotifyState, Permission};
use crate::sys::{Note, Notifications};
use crate::t;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{DateTime, IReference, PropertyValue};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT, SND_SYSTEM};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::UI::Notifications::{NotificationSetting, ToastNotification, ToastNotificationManager, ToastNotificationPriority};

/// 各通知以标记区分，同一标记的取代先前的；分组只用于使标记完整
const GROUP: &str = "sessions";

pub struct Toasts {
    /// 应用标识，与安装包写入快捷方式的相同
    id: HSTRING,
    registered: AtomicBool,
}

impl Toasts {
    pub fn new(identifier: &str) -> Self {
        Toasts { id: identifier.into(), registered: AtomicBool::new(false) }
    }

    /// 没有登记时系统不显示通知，也不一定报错，因此自行核对
    fn is_registered(&self) -> bool {
        if !self.registered.load(Ordering::Relaxed) {
            self.registered.store(super::apps::is_registered(&self.id.to_string_lossy()), Ordering::Relaxed);
        }
        self.registered.load(Ordering::Relaxed)
    }

    fn show(&self, note: &Note) -> windows::core::Result<()> {
        let content = XmlDocument::new()?;
        content.LoadXml(&rules::toast(note).into())?;
        let toast = ToastNotification::CreateToastNotification(&content)?;
        toast.SetTag(&rules::tag(&note.id).into())?;
        toast.SetGroup(&GROUP.into())?;
        // token 在 24 小时后失效，通知也不再保留
        if let Ok(expiry) = expiry() {
            toast.SetExpirationTime(&expiry)?;
        }
        if note.urgent {
            toast.SetPriority(ToastNotificationPriority::High)?;
        }
        ToastNotificationManager::CreateToastNotifierWithId(&self.id)?.Show(&toast)
    }
}

fn expiry() -> windows::core::Result<IReference<DateTime>> {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    PropertyValue::CreateDateTime(DateTime { UniversalTime: (unix + super::table::EPOCH + 86_400) * 10_000_000 })?.cast()
}

impl Notifications for Toasts {
    fn state(&self) -> NotifyState {
        let setting = || ToastNotificationManager::CreateToastNotifierWithId(&self.id)?.Setting();
        let permission = match self.is_registered().then(setting) {
            Some(Ok(NotificationSetting::Enabled)) => Permission::Granted,
            Some(Ok(_)) => Permission::Denied,
            _ => Permission::Unknown,
        };
        let sounds = [("im", t!("即时消息")), ("mail", t!("邮件")), ("reminder", t!("提醒")), ("sms", t!("短信"))];
        NotifyState { permission, can_open_settings: true, sounds: sounds.into_iter().map(|(value, title)| Choice { value: value.into(), title }).collect() }
    }

    fn post(&self, note: Note) {
        if !self.is_registered() {
            return;
        }
        if let Err(error) = self.show(&note) {
            log::warn!("{error}");
        }
    }

    fn withdraw(&self, ids: &[String]) {
        let Ok(history) = ToastNotificationManager::History() else { return };
        for id in ids {
            // 已不在通知中心的返回错误，不必理会
            let _ = history.RemoveGroupedTagWithId(&rules::tag(id).into(), &GROUP.into(), &self.id);
        }
    }

    fn open_settings(&self) {
        // SAFETY: 各字符串都以零结尾
        unsafe { ShellExecuteW(None, w!("open"), w!("ms-settings:notifications"), None, None, SW_SHOWNORMAL) };
    }

    fn play(&self, sound: &str) {
        let Some(name) = rules::sound(sound) else { return };
        let name = super::handle::wide(name);
        // SAFETY: 名称以零结尾；异步播放时系统在返回之前已读取名称。没有设定声音时不出声
        let _ = unsafe { PlaySoundW(PCWSTR(name.as_ptr()), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM) };
    }
}
