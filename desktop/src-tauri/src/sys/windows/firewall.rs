//! 防火墙：核对手机能否连入；被阻止时以管理员权限重新运行自身一次，只为本程序放行专用网络。
//!
//! 规则直接读注册表（一般用户即可读取，格式公开，见 [MS-GPFAS]），逐条由 COM 取得要慢得多；改动一律经由 COM。

use super::apps::Com;
use super::handle::{wide, Handle};
use super::rules::{reach, Reach, Rule, MDNS, PRIVATE};
use crate::sys::Firewall;
use crate::t;
use windows::core::{w, BSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, ERROR_MORE_DATA, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::{INetFwPolicy2, INetFwRule, INetFwRules, NetFwPolicy2, NetFwRule, NET_FW_ACTION_ALLOW, NET_FW_ACTION_BLOCK, NET_FW_PROFILE_TYPE2, NET_FW_RULE_DIR_IN};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

const TCP: i32 = 6;
const UDP: i32 = 17;
/// 由本应用写下的规则
const NAMES: [&str; 2] = ["Sessions Helper (TCP)", "Sessions Helper (mDNS)"];

/// `--firewall <端口> <端口>` 的入口，返回进程的退出码：0 为已放行，1 为没有权限或出错，2 为写入后仍被阻止
pub fn run(ports: [u16; 2]) -> i32 {
    let _com = Com::multithreaded();
    match allow(ports) {
        Ok(()) if permitted(ports) => 0,
        Ok(()) => 2,
        Err(_) => 1,
    }
}

/// 在页面上点按“修复”：等到用户作答并写入完毕
pub fn open(ports: [u16; 2]) -> Result<(), String> {
    if state(ports) == Firewall::Open {
        return Ok(());
    }
    if !permitted(ports) {
        elevate(ports)?;
    }
    match state(ports) {
        Firewall::Open => Ok(()),
        // 规则已经写入，却不适用于当前的网络
        _ if permitted(ports) && profiles().is_some_and(|profiles| profiles & PRIVATE == 0) => Err(t!("已放行专用网络，但当前连接的不是专用网络。请在 Windows 的网络设置中，把当前网络改为“专用网络”。")),
        _ => Err(t!("防火墙仍然阻止本应用，可能由管理员统一设定。请在“Windows 安全中心”中查看。")),
    }
}

pub fn state(ports: [u16; 2]) -> Firewall {
    let _com = Com::multithreaded();
    let Ok(policy) = policy() else { return Firewall::Unknown };
    // SAFETY: 接口有效
    let profiles = unsafe { policy.CurrentProfileTypes() }.unwrap_or(0);
    let each = |test: &dyn Fn(NET_FW_PROFILE_TYPE2) -> bool| [1, 2, 4].into_iter().any(|kind| profiles & kind != 0 && test(NET_FW_PROFILE_TYPE2(kind)));
    // 有一种在用的网络没有防护即可连入
    // SAFETY: 接口有效
    let unguarded = each(&|kind| unsafe { policy.get_FirewallEnabled(kind).is_ok_and(|on| !on.as_bool()) || policy.get_DefaultInboundAction(kind).is_ok_and(|action| action == NET_FW_ACTION_ALLOW) });
    if unguarded {
        return Firewall::Open;
    }
    // SAFETY: 接口有效
    let open = each(&|kind| unsafe { policy.get_BlockAllInboundTraffic(kind) }.is_ok_and(|all| !all.as_bool()));
    // SAFETY: 接口有效
    let asks = each(&|kind| unsafe { policy.get_NotificationsDisabled(kind) }.is_ok_and(|silent| !silent.as_bool()));
    match reach(&rules(), &program(), profiles, ports) {
        _ if profiles == 0 => Firewall::Unknown,
        _ if !open => Firewall::Blocked(None),
        Reach::Open => Firewall::Open,
        // 系统不会询问，直接阻止
        Reach::Unasked if !asks => Firewall::Blocked(None),
        Reach::Unasked => Firewall::Unknown,
        Reach::Blocked => Firewall::Blocked(None),
    }
}

/// 专用网络是否已放行，不论当前连接的是什么网络
fn permitted(ports: [u16; 2]) -> bool {
    reach(&rules(), &program(), PRIVATE, ports) == Reach::Open
}

fn profiles() -> Option<i32> {
    let _com = Com::multithreaded();
    // SAFETY: 接口有效
    unsafe { policy().ok()?.CurrentProfileTypes() }.ok()
}

fn policy() -> windows::core::Result<INetFwPolicy2> {
    // SAFETY: 本线程已初始化 COM；类与接口的标识相符
    unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) }
}

fn program() -> String {
    std::env::current_exe().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 本机与组策略设定的全部规则
fn rules() -> Vec<Rule> {
    const KEYS: [&str; 2] = [r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules", r"SOFTWARE\Policies\Microsoft\WindowsFirewall\FirewallRules"];
    KEYS.iter().flat_map(|key| values(key)).filter_map(|text| Rule::parse(&text)).collect()
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: 由 RegOpenKeyExW 打开，只在此处关闭一次
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// 一个键下全部文字值的内容
fn values(key: &str) -> Vec<String> {
    let (key, mut opened) = (wide(key), HKEY::default());
    // SAFETY: 名称以零结尾，指针指向可写的局部变量
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(key.as_ptr()), None, KEY_READ, &mut opened) }.is_err() {
        return vec![];
    }
    let key = Key(opened);
    let (mut found, mut name, mut data) = (vec![], vec![0u16; 16_384], vec![0u16; 32_768]);
    for index in 0.. {
        let (mut name_length, mut length, mut kind) = (name.len() as u32, (data.len() * 2) as u32, 0);
        // SAFETY: 键已打开；两个缓冲区可写，长度如实给出（名称以字符计，内容以字节计）
        let result = unsafe { RegEnumValueW(key.0, index, Some(PWSTR(name.as_mut_ptr())), &mut name_length, None, Some(&mut kind), Some(data.as_mut_ptr().cast()), Some(&mut length)) };
        if result.is_err() && result != ERROR_MORE_DATA {
            break;
        }
        // 1 为文字。过长的不会是与本应用有关的规则
        if result.is_ok() && kind == 1 {
            found.push(super::handle::narrow(&data[..length as usize / 2]));
        }
    }
    found
}

/// 去掉针对本程序的阻止规则与先前写下的，再放行 TCP 的两个端口与名称的应答
fn allow(ports: [u16; 2]) -> windows::core::Result<()> {
    let (policy, app) = (policy()?, program());
    // SAFETY: 接口有效
    let list = unsafe { policy.Rules() }?;
    clear(&list, &app)?;
    for (name, protocol, ports) in [(NAMES[0], TCP, format!("{},{}", ports[0], ports[1])), (NAMES[1], UDP, MDNS.to_string())] {
        // SAFETY: 本线程已初始化 COM；各项都为合法的取值。端口须在协议之后设定
        unsafe {
            let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
            rule.SetName(&name.into())?;
            rule.SetGrouping(&"Sessions Helper".into())?;
            rule.SetApplicationName(&app.as_str().into())?;
            rule.SetProtocol(protocol)?;
            rule.SetLocalPorts(&ports.into())?;
            rule.SetDirection(NET_FW_RULE_DIR_IN)?;
            rule.SetProfiles(PRIVATE)?;
            rule.SetAction(NET_FW_ACTION_ALLOW)?;
            rule.SetEnabled(VARIANT_TRUE)?;
            list.Add(&rule)?;
        }
    }
    Ok(())
}

/// 系统只能按名称取得与删除规则，而同名的可能有数条，且不一定都是本程序的。
/// 因此逐条取出，改为唯一的名称后再删除；应当保留的，最后改回原名。遇到其他程序的同名规则即停下，不触动它
fn clear(list: &INetFwRules, app: &str) -> windows::core::Result<()> {
    let mut names: Vec<String> = rules().into_iter().filter(|rule| rule.is_about(app) && !rule.allows).map(|rule| rule.name).chain(NAMES.map(String::from)).collect();
    names.sort();
    names.dedup();
    for name in names {
        let (name, mut kept) = (BSTR::from(name), vec![]);
        // SAFETY: 接口有效；循环中的各调用同
        unsafe {
            while let Ok(rule) = list.Item(&name) {
                if !rule.ApplicationName().unwrap_or_default().to_string().eq_ignore_ascii_case(app) || kept.len() >= 16 {
                    break;
                }
                let unique = BSTR::from(format!("Sessions Helper {}", uuid::Uuid::new_v4()));
                let unwanted = rule.Action()? == NET_FW_ACTION_BLOCK || NAMES.contains(&name.to_string().as_str());
                rule.SetName(&unique)?;
                if unwanted {
                    list.Remove(&unique)?;
                } else {
                    kept.push(rule);
                }
            }
            for rule in kept {
                rule.SetName(&name)?;
            }
        }
    }
    Ok(())
}

/// 请求管理员权限，以 `--firewall` 运行自身并等待结束
fn elevate(ports: [u16; 2]) -> Result<(), String> {
    let (program, arguments) = (wide(&program()), wide(&format!("--firewall {} {}", ports[0], ports[1])));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let _com = Com::multithreaded();
    // SAFETY: 各字符串以零结尾，在调用期间有效；成功时得到的进程句柄归调用方，由 Handle 关闭
    let process = unsafe {
        ShellExecuteExW(&mut info).map_err(|error| if error.code() == ERROR_CANCELLED.to_hresult() { t!("没有取得管理员权限，防火墙未更改。") } else { error.message() })?;
        if info.hProcess.is_invalid() {
            return Err(t!("防火墙未能更改。"));
        }
        Handle::own(info.hProcess)
    };
    let mut code = 1;
    // SAFETY: 句柄有效，指针指向可写的局部变量
    unsafe {
        // 用户已经作答，写入只需片刻
        WaitForSingleObject(process.raw(), 60_000);
        let _ = GetExitCodeProcess(process.raw(), &mut code);
    }
    // 为 2 时另由调用方说明原因
    if code == 1 { Err(t!("防火墙未能更改。")) } else { Ok(()) }
}
