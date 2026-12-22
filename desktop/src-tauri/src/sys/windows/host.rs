//! 本机的状况：内存压力、空闲与锁定、前台应用、语言、外观与防火墙。

use super::handle::{narrow, open_pid, registry_number, registry_text, wide, Handle};
use super::station::Station;
use super::{apps, firewall, processes, rules};
use crate::contract::{GlassBlock, PressureLevel, Tool};
use crate::sys::{Firewall, Host, Load};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{link, w, BOOL, PCWSTR, PWSTR};
use windows::Win32::System::Memory::{CreateMemoryResourceNotification, LowMemoryResourceNotification, QueryMemoryResourceNotification};
use windows::Win32::System::ProcessStatus::{EnumPageFilesW, GetPerformanceInfo, ENUM_PAGE_FILE_INFORMATION, PERFORMANCE_INFORMATION};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_ANY};
use windows::Win32::System::SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW, GetTickCount, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_IS_PROTOCOL, ASSOCSTR_APPID, ASSOCSTR_COMMAND};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
use windows::UI::ViewManagement::UISettings;

link!("kernel32.dll" "system" fn GetUserPreferredUILanguages(flags: u32, count: *mut u32, buffer: PWSTR, length: *mut u32) -> BOOL);

/// 以“zh-CN”一类的名称书写
const MUI_LANGUAGE_NAME: u32 = 8;

pub struct Computer {
    station: Arc<Station>,
    apps: apps::Icons,
    /// 上次的内存压力，降级时另有余地
    level: Mutex<PressureLevel>,
    /// 系统在可用的物理内存很少时发出的通知
    low: Option<Handle>,
}

impl Computer {
    pub fn new(station: Arc<Station>) -> Self {
        // SAFETY: 成功时返回的句柄由此处独有
        let low = unsafe { CreateMemoryResourceNotification(LowMemoryResourceNotification).map(|handle| Handle::own(handle)) }.ok();
        Computer { station, apps: apps::Icons::default(), level: Mutex::new(PressureLevel::Normal), low }
    }

    fn is_low(&self) -> bool {
        let mut low = BOOL(0);
        // SAFETY: 句柄有效，指针指向可写的局部变量
        self.low.as_ref().is_some_and(|handle| unsafe { QueryMemoryResourceNotification(handle.raw(), &mut low) }.is_ok()) && low.as_bool()
    }
}

/// 页面文件的使用量，以页计
fn paged() -> usize {
    unsafe extern "system" fn add(total: *mut core::ffi::c_void, info: *mut ENUM_PAGE_FILE_INFORMATION, _: PCWSTR) -> BOOL {
        // SAFETY: total 即下方传入的局部变量；info 由系统给出，在回调期间有效
        unsafe { *total.cast::<usize>() += (*info).TotalInUse };
        BOOL(1)
    }
    let mut total = 0usize;
    // SAFETY: 回调只在此调用期间执行，因此局部变量一直有效
    let _ = unsafe { EnumPageFilesW(Some(add), (&raw mut total).cast()) };
    total
}

impl Host for Computer {
    fn load(&self) -> Load {
        let mut physical = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let mut commit = PERFORMANCE_INFORMATION::default();
        // SAFETY: 两个结构都可写，大小如实给出
        unsafe {
            let _ = GlobalMemoryStatusEx(&mut physical);
            let _ = GetPerformanceInfo(&mut commit, size_of::<PERFORMANCE_INFORMATION>() as u32);
        }
        let page = commit.PageSize as u64;
        let committed = if commit.CommitLimit > 0 { commit.CommitTotal as f64 / commit.CommitLimit as f64 * 100.0 } else { 0.0 };
        let memory = rules::Memory { used: f64::from(physical.dwMemoryLoad), commit: committed, low: self.is_low() };
        let mut level = self.level.lock().unwrap();
        *level = rules::pressure(memory, *level);
        Load {
            memory: physical.ullTotalPhys,
            available: commit.CommitLimit.saturating_sub(commit.CommitTotal) as u64 * page,
            swap: paged() as u64 * page,
            percent: rules::pressure_percent(memory),
            level: *level,
        }
    }

    fn uptime(&self) -> Duration {
        let mut time = 0;
        // SAFETY: 指针指向可写的局部变量。此项不计休眠，以 100 纳秒计
        let _ = unsafe { QueryUnbiasedInterruptTime(&mut time) };
        Duration::from_micros(time / 10)
    }

    fn idle(&self) -> Option<Duration> {
        let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: 结构可写，大小如实给出
        unsafe { GetLastInputInfo(&mut info).as_bool().then(|| Duration::from_millis(u64::from(GetTickCount().wrapping_sub(info.dwTime)))) }
    }

    fn locked(&self) -> Option<bool> {
        self.station.locked()
    }

    fn frontmost(&self) -> Option<Option<Tool>> {
        let mut pid = 0;
        // SAFETY: 指针指向可写的局部变量；没有前台窗口时句柄为空，进程号仍为零
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
        if pid == 0 {
            return Some(None);
        }
        let path = open_pid(pid, PROCESS_ACCESS_RIGHTS(0)).ok().and_then(|process| processes::image(&process));
        Some(path.and_then(|path| rules::desktop_tool(&path)))
    }

    fn languages(&self) -> Vec<String> {
        languages()
    }

    fn glass_block(&self) -> Option<GlassBlock> {
        glass_block()
    }

    fn device(&self) -> String {
        let (mut buffer, mut length) = ([0u16; 256], 256);
        // SAFETY: 缓冲区可写，长度（字符）如实给出
        let name = unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, Some(PWSTR(buffer.as_mut_ptr())), &mut length) }.ok().map(|()| narrow(&buffer));
        name.filter(|name| !name.is_empty()).unwrap_or_else(|| "Windows".into())
    }

    fn machine(&self) -> String {
        machine()
    }

    fn application_icon(&self, tool: Tool) -> Option<(String, Vec<u8>)> {
        self.apps.get(tool)
    }

    fn can_open(&self, scheme: &str) -> bool {
        let name = wide(scheme);
        // SAFETY: 字符串以零结尾；不取内容，只看是否存在
        let registered = unsafe { RegGetValueW(HKEY_CLASSES_ROOT, PCWSTR(name.as_ptr()), w!("URL Protocol"), RRF_RT_ANY, None, None, None) }.is_ok();
        // 商店应用不一定写入上述位置
        registered || [ASSOCSTR_COMMAND, ASSOCSTR_APPID].into_iter().any(|kind| {
            let (mut buffer, mut length) = ([0u16; 1024], 1024);
            // SAFETY: 名称以零结尾；缓冲区可写，长度（字符）如实给出
            unsafe { AssocQueryStringW(ASSOCF_IS_PROTOCOL, kind, PCWSTR(name.as_ptr()), None, Some(PWSTR(buffer.as_mut_ptr())), &mut length) }.is_ok()
        })
    }

    fn firewall(&self, ports: [u16; 2]) -> Firewall {
        firewall::state(ports)
    }

    fn open_firewall(&self, ports: [u16; 2]) -> Result<(), String> {
        firewall::open(ports)
    }
}

fn languages() -> Vec<String> {
    let (mut count, mut buffer, mut length) = (0, [0u16; 1024], 1024);
    // SAFETY: 缓冲区可写，长度（字符）如实给出
    if !unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, PWSTR(buffer.as_mut_ptr()), &mut length) }.as_bool() {
        return vec![];
    }
    // 各项以零结尾，空的一项表示结束
    buffer.split(|unit| *unit == 0).take_while(|item| !item.is_empty()).map(String::from_utf16_lossy).collect()
}

fn glass_block() -> Option<GlassBlock> {
    if high_contrast() {
        return Some(GlassBlock::Contrast);
    }
    let transparent = UISettings::new().and_then(|settings| settings.AdvancedEffectsEnabled()).unwrap_or(true);
    (!transparent).then_some(GlassBlock::Transparency)
}

/// 安装系统时生成的标识
pub fn machine() -> String {
    registry_text(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Cryptography", "MachineGuid").unwrap_or_default()
}

fn high_contrast() -> bool {
    /// 系统的 HIGHCONTRASTW
    #[repr(C)]
    struct HighContrast {
        size: u32,
        flags: u32,
        scheme: PWSTR,
    }
    let mut value = HighContrast { size: size_of::<HighContrast>() as u32, flags: 0, scheme: PWSTR::null() };
    // SAFETY: 结构与系统所定义的相同，大小如实给出；其中的指针由系统填写，此处不读取
    let known = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, value.size, Some((&raw mut value).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok();
    known && value.flags & 1 != 0
}

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// 任务栏为浅色。与应用的明暗是两项设置
pub fn light_taskbar() -> bool {
    registry_number(HKEY_CURRENT_USER, PERSONALIZE, "SystemUsesLightTheme").is_some_and(|value| value != 0)
}

/// 应用使用浅色；没有此项时系统默认为浅色
pub fn light_apps() -> bool {
    registry_number(HKEY_CURRENT_USER, PERSONALIZE, "AppsUseLightTheme").is_none_or(|value| value != 0)
}

/// 系统设置中会影响界面的各项；有一项改变即须重新读取
pub fn appearance() -> (Option<GlassBlock>, Vec<String>, bool) {
    (glass_block(), languages(), light_apps())
}
