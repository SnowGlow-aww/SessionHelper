//! 接收系统广播的隐藏窗口：锁定与解锁、关机与注销、外观与语言的改变。在单独的线程中建立并处理消息。

use crate::sys::{Ending, ShellEvent};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use windows::core::{w, PWSTR};
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{WTSFreeMemory, WTSQuerySessionInformationW, WTSRegisterSessionNotification, WTSSessionInfoEx, NOTIFY_FOR_THIS_SESSION, WTSINFOEXW, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, KillTimer, PostMessageW, RegisterClassW, SetTimer, MSG, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENDSESSION, WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE,
    WM_THEMECHANGED, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPED, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};
use windows::UI::ViewManagement::UISettings;

const UNKNOWN: u8 = 0;
const UNLOCKED: u8 = 1;
const LOCKED: u8 = 2;

/// 改变往往接连发出数条，静止片刻后再处理一次
const SETTLE: u32 = 300;
const TIMER: usize = 1;

pub struct Station {
    locked: AtomicU8,
}

impl Station {
    pub fn locked(&self) -> Option<bool> {
        match self.locked.load(Ordering::Relaxed) {
            UNKNOWN => None,
            state => Some(state == LOCKED),
        }
    }
}

struct Window {
    station: Arc<Station>,
    events: UnboundedSender<ShellEvent>,
    changed: Box<dyn FnMut()>,
}

thread_local! {
    /// 只由窗口所在的线程使用
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

/// changed 在外观、语言或显示器改变之后调用，与窗口在同一线程，不可长时间阻塞
pub fn start(events: UnboundedSender<ShellEvent>, changed: impl FnMut() + Send + 'static) -> Arc<Station> {
    let station = Arc::new(Station { locked: AtomicU8::new(session_state()) });
    let shared = station.clone();
    let run = move || {
        WINDOW.set(Some(Window { station: shared, events, changed: Box::new(changed) }));
        if let Err(error) = listen() {
            log::warn!("{error}");
        }
    };
    if let Err(error) = std::thread::Builder::new().name("station".into()).spawn(run) {
        log::warn!("{error}");
    }
    station
}

/// 启动时是否已锁定
fn session_state() -> u8 {
    let (mut buffer, mut length) = (PWSTR::null(), 0);
    // SAFETY: 成功时系统分配缓冲区并写回其长度；内容为 WTSINFOEXW，只在长度足够且层级为 1 时读取，随后以 WTSFreeMemory 释放一次
    unsafe {
        if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut buffer, &mut length).is_err() || buffer.is_null() {
            return UNKNOWN;
        }
        let info = buffer.0.cast::<WTSINFOEXW>();
        let flags = (length as usize >= size_of::<WTSINFOEXW>() && (*info).Level == 1).then(|| (*info).Data.WTSInfoExLevel1.SessionFlags as u32);
        WTSFreeMemory(buffer.0.cast());
        match flags {
            Some(WTS_SESSIONSTATE_LOCK) => LOCKED,
            Some(WTS_SESSIONSTATE_UNLOCK) => UNLOCKED,
            _ => UNKNOWN,
        }
    }
}

fn listen() -> windows::core::Result<()> {
    // SAFETY: 类名为静态字符串；窗口过程的签名符合约定，且只在本线程中执行。窗口随线程存在，直至进程结束
    let window = unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW { lpfnWndProc: Some(handle), hInstance: instance, lpszClassName: w!("SessionsHelperStation"), ..Default::default() };
        RegisterClassW(&class);
        // 须为普通的顶层窗口而不显示：只收消息的窗口收不到关机与外观改变的广播
        let window = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.lpszClassName, w!("Sessions Helper"), WS_OVERLAPPED, 0, 0, 0, 0, None, None, Some(instance), None)?;
        if let Err(error) = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) {
            log::warn!("{error}");
        }
        window
    };
    // “透明效果”另有通知，在其他线程中发出，因此转交本窗口。对象须一直保留
    let address = window.0 as usize;
    let _effects = UISettings::new().and_then(|settings| {
        settings.AdvancedEffectsEnabledChanged(&TypedEventHandler::new(move |_, _| {
            // SAFETY: 窗口随进程存在；此函数可在任何线程调用
            unsafe { PostMessageW(Some(HWND(address as *mut core::ffi::c_void)), WM_APP, WPARAM(0), LPARAM(0)) }
        }))?;
        Ok(settings)
    });
    let mut message = MSG::default();
    // SAFETY: 指针指向可写的局部变量；返回 0 为退出，-1 为出错
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // SAFETY: 消息由上一行取得
        unsafe { DispatchMessageW(&message) };
    }
    Ok(())
}

unsafe extern "system" fn handle(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_WTSSESSION_CHANGE => {
            let state = match wparam.0 as u32 {
                WTS_SESSION_LOCK => LOCKED,
                WTS_SESSION_UNLOCK => UNLOCKED,
                _ => return LRESULT(0),
            };
            with(|own| own.station.locked.store(state, Ordering::Relaxed));
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED | WM_APP => {
            // SAFETY: 窗口属于本线程；同一编号的计时器重新开始计时
            unsafe { SetTimer(Some(window), TIMER, SETTLE, None) };
        }
        WM_TIMER if wparam.0 == TIMER => {
            // SAFETY: 同上
            let _ = unsafe { KillTimer(Some(window), TIMER) };
            with(|own| (own.changed)());
        }
        WM_QUERYENDSESSION => return LRESULT(1),
        // wparam 为零时是关机已取消。
        // tao 的窗口收到此消息便立即结束进程，可能先于此处完成；暂停中的进程届时由系统恢复，不会一直停着
        WM_ENDSESSION if wparam.0 != 0 => with(|own| {
            let ending = Ending::default();
            if own.events.send(ShellEvent::Ending(ending.clone())).is_ok() {
                // 系统约给五秒
                ending.wait(Duration::from_secs(4));
            }
        }),
        // SAFETY: 参数原样转交
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// 处理期间又收到消息（重入）时略过
fn with(work: impl FnOnce(&mut Window)) {
    WINDOW.with(|own| {
        if let Some(own) = own.try_borrow_mut().ok().as_mut().and_then(|own| own.as_mut()) {
            work(own);
        }
    });
}
