//! 托盘：以 `ksni` 直接实现 StatusNotifierItem，不用 Tauri 自带的（它不设置图标旁的文字，也不提供图标位置）。
//!
//! 桌面环境没有 `org.kde.StatusNotifierWatcher` 时没有托盘；扩展稍后启用时图标随即出现，`kind` 随之改变。

use super::bus::{self, Service};
use super::{activation, draw, host};
use crate::contract::{Language, TrayKind};
use crate::i18n;
use crate::sys::{Area, ShellEvent, Tray, TrayContent};
use crate::t;
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Handle, Icon, ToolTip, TrayMethods};
use std::sync::{Arc, OnceLock};
use tokio::sync::{mpsc::UnboundedSender, watch};

const WATCHER: Service = Service("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher");
const NAME: &str = "Sessions Helper";

/// 图标可点按的面板。GNOME 的扩展与由 Ayatana 得来的几种只在点按时弹出菜单
fn clickable() -> bool {
    !["GNOME", "Unity", "Budgie", "Pantheon"].iter().any(|name| host::is_desktop(name))
}

fn kind_when(present: bool) -> TrayKind {
    match present {
        false => TrayKind::None,
        true if clickable() => TrayKind::Click,
        true => TrayKind::Menu,
    }
}

struct Item {
    content: TrayContent,
    language: Language,
    events: UnboundedSender<ShellEvent>,
}

impl Item {
    fn send(&self, event: ShellEvent) {
        // Wayland 只允许凭此次点按得到的凭据取得焦点
        activation::keep(ksni::current_xdg_activation_token());
        let _ = self.events.send(event);
    }
}

/// 菜单文字中的下划线表示快捷键，须写成两个
fn label(text: &str) -> String {
    text.replace('_', "__")
}

fn entry(text: String, event: ShellEvent) -> MenuItem<Item> {
    StandardItem { label: label(&text), activate: Box::new(move |item: &mut Item| item.send(event.clone())), ..StandardItem::default() }.into()
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "sessions-helper".into()
    }

    fn title(&self) -> String {
        NAME.into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let sizes = draw::SIZES.iter().filter_map(|size| draw::draw(self.content.mark, self.content.count, *size));
        sizes.map(|image| Icon { width: image.width() as i32, height: image.height() as i32, data: draw::argb(&image) }).collect()
    }

    /// 首行为应用名，作为标题；其余作为说明，其中可以有标记，因此须转义
    fn tool_tip(&self) -> ToolTip {
        let (title, description) = self.content.tooltip.split_once('\n').unwrap_or((&self.content.tooltip, ""));
        ToolTip { title: title.into(), description: super::escaped(description), ..ToolTip::default() }
    }

    fn icon_accessible_desc(&self) -> String {
        self.content.tooltip.replace('\n', " ")
    }

    fn x_ayatana_label(&self) -> String {
        self.content.label.clone()
    }

    /// 坐标由面板给出：X11 为物理像素，Wayland 为逻辑坐标，后者只由 `layer::attach` 使用
    fn activate(&mut self, x: i32, y: i32) {
        self.send(ShellEvent::TogglePanel { near: (x != 0 || y != 0).then(|| Area { x: x.into(), y: y.into(), width: 0.0, height: 0.0 }) });
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = Vec::new();
        for (session, text) in &self.content.lines {
            items.push(match session {
                Some(id) => entry(text.clone(), ShellEvent::OpenSession(id.clone())),
                None => StandardItem { label: label(text), enabled: false, ..StandardItem::default() }.into(),
            });
        }
        if !items.is_empty() {
            items.push(MenuItem::Separator);
        }
        items.push(entry(t!("打开面板"), ShellEvent::TogglePanel { near: None }));
        items.push(entry(t!("打开主窗口"), ShellEvent::OpenMain(None)));
        items.push(MenuItem::Separator);
        items.push(entry(t!("退出"), ShellEvent::Quit));
        items
    }
}

pub struct Icons {
    kind: Arc<OnceLock<watch::Receiver<TrayKind>>>,
    content: watch::Sender<Option<(TrayContent, Language)>>,
}

impl Icons {
    /// 只开始留意有无托盘；图标在首次 [`Tray::update`] 时出现
    pub fn new(events: UnboundedSender<ShellEvent>) -> Self {
        let (content, updates) = watch::channel(None);
        let kind = Arc::new(OnceLock::new());
        bus::spawn(follow(kind.clone(), events.clone()));
        bus::spawn(show(updates, events));
        Icons { kind, content }
    }
}

/// 留意托盘的出现与消失
async fn follow(kind: Arc<OnceLock<watch::Receiver<TrayKind>>>, events: UnboundedSender<ShellEvent>) {
    let (sender, receiver) = watch::channel(TrayKind::None);
    let Some(session) = bus::session().await else {
        let _ = kind.set(receiver);
        return;
    };
    let signals = bus::Signals::owner_of(&session, WATCHER.0).await;
    sender.send_replace(kind_when(WATCHER.running(&session).await));
    let _ = kind.set(receiver);
    let Some(mut signals) = signals else { return };
    while signals.next().await.is_some() {
        let now = kind_when(WATCHER.running(&session).await);
        if sender.send_replace(now) != now {
            let _ = events.send(ShellEvent::Changed);
        }
    }
}

/// 依次显示各次内容。内容更新得很快时只取最后一次
async fn show(mut updates: watch::Receiver<Option<(TrayContent, Language)>>, events: UnboundedSender<ShellEvent>) {
    let mut handle: Option<Handle<Item>> = None;
    while updates.changed().await.is_ok() {
        let Some((content, language)) = updates.borrow_and_update().clone() else { continue };
        match &handle {
            Some(handle) if !handle.is_closed() => {
                handle.update(|item| (item.content, item.language) = (content, language)).await;
            }
            _ => {
                // 没有托盘时也照常建立，待扩展启用后自行出现
                match (Item { content, language, events: events.clone() }).assume_sni_available(true).spawn().await {
                    Ok(started) => handle = Some(started),
                    Err(error) => log::info!("{error}"),
                }
            }
        }
    }
}

impl Tray for Icons {
    fn kind(&self) -> TrayKind {
        if let Some(kind) = self.kind.get() {
            return *kind.borrow();
        }
        // 刚启动时稍等片刻，以免先当作没有托盘
        let kind = self.kind.clone();
        let known = bus::ask(async move {
            while kind.get().is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            kind.get().map(|kind| *kind.borrow())
        });
        known.unwrap_or(TrayKind::None)
    }

    fn update(&self, content: TrayContent) {
        // 菜单中的文字随语言改变，因此语言改变也算作更新
        let next = Some((content, i18n::application()));
        self.content.send_if_modified(|current| if *current == next { false } else { *current = next; true });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::TrayMark;
    use ksni::Tray as _;

    #[test]
    fn menus_follow_the_content() {
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        let lines = vec![(None, "共 1 项".into()), (Some("a".into()), "my_app".into())];
        let content = TrayContent { mark: TrayMark::Waiting, count: 3, label: "3".into(), tooltip: "Sessions Helper\n<1> & 2".into(), lines };
        let mut item = Item { content, language: Language::Chinese, events };
        let menu = item.menu();
        let texts: Vec<&str> = menu.iter().map(|item| if let MenuItem::Standard(item) = item { item.label.as_str() } else { "-" }).collect();
        assert_eq!(texts, ["共 1 项", "my__app", "-", "打开面板", "打开主窗口", "-", "退出"]);
        for entry in &menu {
            if let MenuItem::Standard(entry) = entry {
                (entry.activate)(&mut item);
            }
        }
        // 不可点按的状态行不发出任何事
        assert_eq!(received.try_recv().unwrap(), ShellEvent::OpenSession("a".into()));
        assert_eq!(received.try_recv().unwrap(), ShellEvent::TogglePanel { near: None });
        assert_eq!(received.try_recv().unwrap(), ShellEvent::OpenMain(None));
        assert_eq!(received.try_recv().unwrap(), ShellEvent::Quit);
        assert_eq!((item.tool_tip().title.as_str(), item.tool_tip().description.as_str()), ("Sessions Helper", "&lt;1&gt; &amp; 2"));
        assert_eq!((item.x_ayatana_label(), item.icon_pixmap().len()), ("3".into(), draw::SIZES.len()));
        item.activate(0, 0);
        item.activate(1200, 8);
        assert_eq!(received.try_recv().unwrap(), ShellEvent::TogglePanel { near: None });
        assert_eq!(received.try_recv().unwrap(), ShellEvent::TogglePanel { near: Some(Area { x: 1200.0, y: 8.0, width: 0.0, height: 0.0 }) });
    }
}
