//! 通知：以 D-Bus 调用 `org.freedesktop.Notifications`。连接一直保持——GNOME 在发出者断开后会收回通知。
//!
//! 发出、撤回与点按都在同一个任务中依次处理，因此点按不会早于编号的登记。

use super::bus::{self, Service, Signals};
use super::{activation, desktop, escaped, host};
use crate::contract::{Choice, NotifyState, Permission};
use crate::sys::{Note, Notifications, ShellEvent};
use crate::{t, tc};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use zbus::zvariant::Value;
use zbus::Connection;

const SERVER: Service = Service("org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications");
const PROGRAM: &str = "sessions-helper";
/// 设置中“默认”所用的声音，见 freedesktop 的声音命名规范
const DEFAULT_SOUND: &str = "message-new-instant";

enum Order {
    Post(Box<Note>),
    Withdraw(Vec<String>),
}

pub struct Notifier {
    orders: UnboundedSender<Order>,
}

impl Notifier {
    pub fn new(events: UnboundedSender<ShellEvent>) -> Self {
        let (orders, received) = unbounded_channel();
        bus::spawn(serve(received, events));
        Notifier { orders }
    }
}

/// 已发出的各条
#[derive(Default)]
struct Sent {
    /// 本应用的标识 → 服务给出的编号
    numbers: HashMap<String, u32>,
    /// 编号 → 点按正文与各按钮的 token
    tokens: HashMap<u32, (Option<String>, Vec<String>)>,
}

impl Sent {
    fn forget(&mut self, number: u32) {
        self.numbers.retain(|_, known| *known != number);
        self.tokens.remove(&number);
    }

    /// 动作的含义。default 为点按正文；按钮以 token 为名。每条只能用一次
    fn token(&self, number: u32, action: &str) -> Option<String> {
        let (open, buttons) = self.tokens.get(&number)?;
        if action == "default" { open.clone() } else { buttons.iter().find(|token| *token == action).cloned() }
    }
}

async fn serve(mut orders: UnboundedReceiver<Order>, events: UnboundedSender<ShellEvent>) {
    // 首次发出之前不连接
    let Some(mut order) = orders.recv().await else { return };
    let (session, mut signals) = loop {
        // 没有会话总线时丢弃，下一条再试
        if let Some(session) = bus::session().await {
            if let Some(signals) = Signals::listen(&session, "type='signal',sender='org.freedesktop.Notifications',interface='org.freedesktop.Notifications'").await {
                break (session, signals);
            }
        }
        match orders.recv().await {
            Some(next) => order = next,
            None => return,
        }
    };
    let look = Look::find();
    let mut sent = Sent::default();
    loop {
        match order {
            Order::Post(note) => post(&session, &look, &mut sent, *note).await,
            Order::Withdraw(ids) => {
                for id in ids {
                    if let Some(number) = sent.numbers.get(&id).copied() {
                        SERVER.call::<()>(&session, "CloseNotification", &(number,)).await;
                        sent.forget(number);
                    }
                }
            }
        }
        order = loop {
            tokio::select! {
                next = orders.recv() => match next {
                    Some(next) => break next,
                    None => return,
                },
                Some(message) = signals.next() => {
                    let header = message.header();
                    let member = header.member().map(|member| member.as_str()).unwrap_or_default();
                    let body = message.body();
                    match member {
                        "ActionInvoked" => if let Ok((number, action)) = body.deserialize::<(u32, String)>() {
                            if let Some(token) = sent.token(number, &action) {
                                let _ = events.send(ShellEvent::Activated(token));
                                sent.forget(number);
                            }
                        },
                        // 先于 ActionInvoked 到达
                        "ActivationToken" => if let Ok((number, token)) = body.deserialize::<(u32, String)>() {
                            if sent.tokens.contains_key(&number) {
                                activation::keep(Some(token));
                            }
                        },
                        "NotificationClosed" => if let Ok((number, _)) = body.deserialize::<(u32, u32)>() {
                            sent.forget(number);
                        },
                        _ => {}
                    }
                }
            }
        };
    }
}

/// 通知所用的图标与应用标识。安装后由登记文件得出；没有安装时直接附上图片
struct Look {
    entry: Option<String>,
    image: Option<(i32, i32, Vec<u8>)>,
}

impl Look {
    fn find() -> Self {
        let folders = desktop::data_folders(&host::home(), host::variable);
        // 供处理链接而另行登记的不算
        let entry = desktop::entries(&folders).into_iter().find(|entry| entry.program == PROGRAM && !entry.id.ends_with("-handler"));
        let installed = entry.as_ref().is_some_and(|entry| desktop::icon(&entry.icon, &folders).is_some());
        let image = (!installed).then(|| image::load_from_memory(include_bytes!("../../../icons/128x128.png")).ok()).flatten().map(|image| image.into_rgba8());
        Look { entry: entry.map(|entry| entry.id), image: image.map(|image| (image.width() as i32, image.height() as i32, image.into_raw())) }
    }
}

async fn post(session: &Connection, look: &Look, sent: &mut Sent, note: Note) {
    let capabilities: Vec<String> = SERVER.call(session, "GetCapabilities", &()).await.unwrap_or_default();
    let can = |name: &str| capabilities.iter().any(|known| known == name);
    let mut actions: Vec<&str> = Vec::new();
    let open = t!("打开");
    if can("actions") {
        if note.open.is_some() {
            actions.extend(["default", &open]);
        }
        actions.extend(note.buttons.iter().flat_map(|(title, token)| [token.as_str(), title.as_str()]));
    }
    // 没有副标题一项，因此写在正文之前
    let body = [note.subtitle.as_deref().unwrap_or_default(), &note.body].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n");
    let body = if can("body-markup") { escaped(&body) } else { body };

    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("urgency", Value::U8(if note.urgent { 2 } else { 1 }));
    if let Some(entry) = &look.entry {
        hints.insert("desktop-entry", entry.as_str().into());
    }
    if let Some((width, height, data)) = &look.image {
        hints.insert("image-data", Value::from((*width, *height, width * 4, true, 8, 4, data.clone())));
    }
    match note.sound.as_str() {
        "" => _ = hints.insert("suppress-sound", true.into()),
        "default" => _ = hints.insert("sound-name", DEFAULT_SOUND.into()),
        name => _ = hints.insert("sound-name", name.into()),
    }
    let replaced = sent.numbers.get(&note.id).copied().unwrap_or(0);
    // 停留多久由服务决定；紧急的多会留到处理为止
    let request = ("Sessions Helper", replaced, if look.image.is_some() { "" } else { PROGRAM }, note.title.as_str(), body.as_str(), actions, hints, -1i32);
    let Some(number) = SERVER.call::<u32>(session, "Notify", &request).await else {
        log::warn!("通知未能发出"); // 不译
        return;
    };
    if replaced != 0 && replaced != number {
        sent.forget(replaced);
    }
    sent.numbers.insert(note.id, number);
    sent.tokens.insert(number, (note.open, note.buttons.into_iter().map(|(_, token)| token).collect()));
}

/// 各桌面环境中通知的设置
fn settings() -> Option<(PathBuf, &'static [&'static str])> {
    const PAGES: [(&str, &str, &[&str]); 5] = [
        ("GNOME", "gnome-control-center", &["notifications"]),
        ("KDE", "systemsettings", &["kcm_notifications"]),
        ("KDE", "systemsettings5", &["kcm_notifications"]),
        ("X-Cinnamon", "cinnamon-settings", &["notifications"]),
        ("XFCE", "xfce4-notifyd-config", &[]),
    ];
    PAGES.iter().filter(|(name, ..)| host::is_desktop(name)).find_map(|(_, program, arguments)| Some((find(program)?, *arguments)))
}

fn find(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|folder| folder.join(program)).find(|path| path.is_file())
}

/// 启动系统的程序，不等待其结束。以 AppImage 运行时，环境中有指向随附的库的变量，会使系统的程序出错，因此去掉
fn launch(program: &Path, arguments: &[&str]) {
    let mut command = Command::new(program);
    command.args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if std::env::var_os("APPDIR").is_some() {
        ["LD_LIBRARY_PATH", "LD_PRELOAD", "GTK_PATH", "GTK_EXE_PREFIX", "GTK_DATA_PREFIX", "GTK_THEME", "GIO_EXTRA_MODULES", "GDK_PIXBUF_MODULE_FILE", "GTK_IM_MODULE_FILE", "GSETTINGS_SCHEMA_DIR"].iter().for_each(|name| _ = command.env_remove(name));
    }
    match command.spawn() {
        // 结束后须收回，否则留下僵尸进程
        Ok(mut child) => _ = std::thread::spawn(move || child.wait()),
        Err(error) => log::warn!("{}: {error}", program.display()),
    }
}

impl Notifications for Notifier {
    /// 各桌面环境没有共同的办法得知用户是否关闭了通知，因此有服务即视为允许，没有服务为 `Unknown`
    fn state(&self) -> NotifyState {
        let served = bus::ask(async { Some(SERVER.available(&bus::session().await?).await) }).unwrap_or(false);
        let sounds = [(DEFAULT_SOUND, t!("即时消息")), ("complete", tc!("完成", "声音")), ("dialog-warning", tc!("警告", "声音")), ("bell", tc!("铃声", "声音"))];
        NotifyState {
            permission: if served { Permission::Granted } else { Permission::Unknown },
            can_open_settings: settings().is_some(),
            sounds: sounds.into_iter().map(|(value, title)| Choice { value: value.into(), title }).collect(),
        }
    }

    fn post(&self, note: Note) {
        let _ = self.orders.send(Order::Post(Box::new(note)));
    }

    fn withdraw(&self, ids: &[String]) {
        let _ = self.orders.send(Order::Withdraw(ids.to_vec()));
    }

    fn open_settings(&self) {
        if let Some((program, arguments)) = settings() {
            launch(&program, arguments);
        }
    }

    /// 试听。由 libcanberra 的程序按用户的声音主题播放；没有时直接播放 freedesktop 主题中的文件
    fn play(&self, sound: &str) {
        let name = match sound {
            "" => return,
            "default" => DEFAULT_SOUND,
            name => name,
        };
        // 名称来自页面，只接受声音命名规范所用的字符
        if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return;
        }
        if let Some(program) = find("canberra-gtk-play") {
            return launch(&program, &["--id", name]);
        }
        let folders = desktop::data_folders(&host::home(), host::variable);
        let file = folders.iter().map(|folder| folder.join("sounds/freedesktop/stereo").join(format!("{name}.oga"))).find(|path| path.is_file());
        let player = ["pw-play", "paplay"].iter().find_map(|name| find(name));
        if let Some((player, file)) = player.zip(file) {
            launch(&player, &[&file.to_string_lossy()]);
        }
    }
}
