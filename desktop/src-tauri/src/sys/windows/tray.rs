//! 托盘图标。首次更新内容时建立；之后只更改有变化的部分。建立与更改都在主线程进行。

use super::handle::wide;
use super::{host, mark, rules};
use crate::contract::TrayKind;
use crate::sys::{Area, ShellEvent, Tray, TrayContent, TrayMark};
use crate::t;
use ab_glyph::FontVec;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Rect};
use tokio::sync::mpsc::UnboundedSender;
use windows::core::{link, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetGUIThreadInfo, GUITHREADINFO, GUI_INMENUMODE, GUI_POPUPMENUMODE};

link!("user32.dll" "system" fn GetDpiForWindow(window: HWND) -> u32);

/// 菜单各项的标识。会话另附其 id
const SESSION: &str = "tray:session:";
const PANEL: &str = "tray:panel";
const MAIN: &str = "tray:main";
const QUIT: &str = "tray:quit";

/// 图标的样子；相同时不必重画
#[derive(Clone, Copy, PartialEq)]
struct Look {
    side: u32,
    light: bool,
    mark: TrayMark,
    count: u32,
}

#[derive(Clone, PartialEq)]
struct Lines {
    lines: Vec<(Option<String>, String)>,
    /// 语言改变后随之改变
    commands: [String; 3],
}

struct Shown {
    icon: TrayIcon,
    look: Look,
    tooltip: String,
    lines: Lines,
}

struct Inner {
    app: AppHandle,
    events: UnboundedSender<ShellEvent>,
    wanted: Mutex<Option<TrayContent>>,
    /// 只在主线程使用
    shown: Mutex<Option<Shown>>,
    /// 正等待菜单关闭
    waiting: AtomicBool,
}

impl Inner {
    fn apply(self: &Arc<Self>) {
        let Some(content) = self.wanted.lock().unwrap().clone() else { return };
        let look = Look { side: mark::side(taskbar_dpi()), light: host::light_taskbar(), mark: content.mark, count: content.count };
        let tooltip = rules::fit(&content.tooltip, 127);
        let lines = Lines { lines: content.lines, commands: [t!("打开面板"), t!("打开主窗口"), t!("退出")] };
        let mut shown = self.shown.lock().unwrap();
        let result = match shown.as_mut() {
            None => self.build(look, &tooltip, &lines).map(|icon| *shown = Some(Shown { icon, look, tooltip, lines })),
            Some(shown) => self.change(shown, look, tooltip, lines),
        };
        if let Err(error) = result {
            log::warn!("{error}");
        }
    }

    fn change(self: &Arc<Self>, shown: &mut Shown, look: Look, tooltip: String, lines: Lines) -> tauri::Result<()> {
        if shown.look != look {
            shown.icon.set_icon(Some(picture(look)))?;
            shown.look = look;
        }
        if shown.tooltip != tooltip {
            shown.icon.set_tooltip(Some(&tooltip))?;
            shown.tooltip = tooltip;
        }
        if shown.lines != lines {
            // 不替换正打开着的菜单，稍后再试
            if menu_is_open() {
                if !self.waiting.swap(true, Ordering::Relaxed) {
                    let this = self.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        this.waiting.store(false, Ordering::Relaxed);
                        this.schedule();
                    });
                }
                return Ok(());
            }
            shown.icon.set_menu(Some(self.menu(&lines)?))?;
            shown.lines = lines;
        }
        Ok(())
    }

    fn schedule(self: &Arc<Self>) {
        let this = self.clone();
        if let Err(error) = self.app.run_on_main_thread(move || this.apply()) {
            log::warn!("{error}");
        }
    }

    fn build(&self, look: Look, tooltip: &str, lines: &Lines) -> tauri::Result<TrayIcon> {
        let (clicks, choices) = (self.events.clone(), self.events.clone());
        TrayIconBuilder::with_id("tray")
            .icon(picture(look))
            .tooltip(tooltip)
            .menu(&self.menu(lines)?)
            .show_menu_on_left_click(false)
            .on_tray_icon_event(move |_, event| {
                if let TrayIconEvent::Click { rect, button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                    let _ = clicks.send(ShellEvent::TogglePanel { near: Some(area(rect)) });
                }
            })
            .on_menu_event(move |app, event| {
                let id = event.id().as_ref();
                let event = match id {
                    PANEL => ShellEvent::TogglePanel { near: app.tray_by_id("tray").and_then(|icon| icon.rect().ok().flatten()).map(area) },
                    MAIN => ShellEvent::OpenMain(None),
                    QUIT => ShellEvent::Quit,
                    _ => match id.strip_prefix(SESSION) {
                        Some(session) => ShellEvent::OpenSession(session.into()),
                        None => return,
                    },
                };
                let _ = choices.send(event);
            })
            .build(&self.app)
    }

    fn menu(&self, lines: &Lines) -> tauri::Result<Menu<tauri::Wry>> {
        let menu = Menu::new(&self.app)?;
        for (index, (session, text)) in lines.lines.iter().enumerate() {
            let id = session.as_ref().map_or_else(|| format!("tray:line:{index}"), |session| format!("{SESSION}{session}"));
            menu.append(&MenuItem::with_id(&self.app, id, rules::menu_text(text), session.is_some(), None::<&str>)?)?;
        }
        if !lines.lines.is_empty() {
            menu.append(&PredefinedMenuItem::separator(&self.app)?)?;
        }
        for (id, text) in [PANEL, MAIN].into_iter().zip(&lines.commands) {
            menu.append(&MenuItem::with_id(&self.app, id, text, true, None::<&str>)?)?;
        }
        menu.append(&PredefinedMenuItem::separator(&self.app)?)?;
        menu.append(&MenuItem::with_id(&self.app, QUIT, &lines.commands[2], true, None::<&str>)?)?;
        Ok(menu)
    }
}

pub struct Icon(Arc<Inner>);

impl Icon {
    pub fn new(app: AppHandle, events: UnboundedSender<ShellEvent>) -> Self {
        Icon(Arc::new(Inner { app, events, wanted: Mutex::default(), shown: Mutex::default(), waiting: AtomicBool::new(false) }))
    }

    /// 任务栏的深浅或缩放改变后调用
    pub fn refresh(&self) {
        self.0.schedule();
    }
}

impl Tray for Icon {
    fn kind(&self) -> TrayKind {
        TrayKind::Click
    }

    fn update(&self, content: TrayContent) {
        let mut wanted = self.0.wanted.lock().unwrap();
        if wanted.as_ref() != Some(&content) {
            *wanted = Some(content);
            drop(wanted);
            self.0.schedule();
        }
    }
}

fn picture(look: Look) -> Image<'static> {
    // 数字在 16 像素下须较粗才清楚
    static FONT: LazyLock<Option<FontVec>> = LazyLock::new(|| {
        let folder = std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), std::path::PathBuf::from).join("Fonts");
        ["seguisb.ttf", "segoeuib.ttf", "segoeui.ttf", "arialbd.ttf"].iter().find_map(|name| FontVec::try_from_vec(std::fs::read(folder.join(name)).ok()?).ok())
    });
    Image::new_owned(mark::draw(look.side, look.light, look.mark, look.count, FONT.as_ref()), look.side, look.side)
}

fn area(rect: Rect) -> Area {
    // Windows 上给出的已是物理像素
    let (position, size) = (rect.position.to_physical::<f64>(1.0), rect.size.to_physical::<f64>(1.0));
    Area { x: position.x, y: position.y, width: size.width, height: size.height }
}

/// 任务栏所在显示器的缩放
fn taskbar_dpi() -> u32 {
    let class = wide("Shell_TrayWnd");
    // SAFETY: 类名以零结尾；窗口不存在时不再调用后者，窗口恰在此间消失时后者返回零
    unsafe { FindWindowW(PCWSTR(class.as_ptr()), None).map_or(96, |window| GetDpiForWindow(window)) }.max(96)
}

/// 主线程正显示着菜单
fn menu_is_open() -> bool {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: 结构可写，大小如实给出
    let known = unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut info) }.is_ok();
    known && (info.flags.contains(GUI_INMENUMODE) || info.flags.contains(GUI_POPUPMENUMODE))
}
