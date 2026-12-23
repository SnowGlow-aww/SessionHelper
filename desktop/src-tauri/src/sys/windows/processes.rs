//! 进程信息。全部进程由一次系统调用取得；其余各项按需逐个打开进程读取，都先在同一句柄上核对启动时间。

use super::handle::{is_elevated, is_mine, open, open_pid, started, Handle, Allocated};
use super::memory::{Block, Memory};
use super::{gpu, holders, rules, table};
use crate::contract::ProcessKey;
use crate::sys::{ProcessInfo, Processes, Read};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use windows::core::{link, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, HANDLE, HWND, LPARAM, NTSTATUS, RECT, WIN32_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, PROCESS_VM_READ,
};
use windows::Win32::UI::Shell::CommandLineToArgvW;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE};

link!("ntdll.dll" "system" fn NtQuerySystemInformation(class: i32, buffer: *mut core::ffi::c_void, length: u32, needed: *mut u32) -> NTSTATUS);
link!("ntdll.dll" "system" fn NtQueryInformationProcess(process: HANDLE, class: i32, buffer: *mut core::ffi::c_void, length: u32, needed: *mut u32) -> NTSTATUS);
link!("kernel32.dll" "system" fn GetPackageFamilyName(process: HANDLE, length: *mut u32, name: PWSTR) -> WIN32_ERROR);

const SYSTEM_PROCESS_INFORMATION: i32 = 5;
const PROCESS_BASIC_INFORMATION: i32 = 0;
const PROCESS_WOW64_INFORMATION: i32 = 26;
const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;
/// 缓冲区不够大。各类信息所用的不同
const TOO_SMALL: [i32; 3] = [0xC000_0004u32 as i32, 0xC000_0023u32 as i32, 0x8000_0005u32 as i32];

/// 本机的进程。[`super::control`] 在同一对象上实现操作
pub struct Native {
    /// 正由本应用暂停的进程，及保持其暂停的状态对象
    pub held: Mutex<HashMap<ProcessKey, Handle>>,
    /// 是否属于本用户。每个进程只核对一次，因此平时列出进程只有一次系统调用
    owners: Mutex<HashMap<ProcessKey, bool>>,
    holders: holders::Finder,
    gpu: Mutex<gpu::Meter>,
    /// 所在的登录会话
    session: Option<u32>,
    machine: String,
}

/// 按 8 字节对齐的缓冲区。attempt 填写并返回所需的字节数；不够大时照此加大再试
fn filled(mut length: usize, mut attempt: impl FnMut(&mut [u64], u32) -> (NTSTATUS, u32)) -> Option<Vec<u64>> {
    for _ in 0..8 {
        let mut buffer = vec![0u64; length.div_ceil(8)];
        let size = (buffer.len() * 8) as u32;
        let (status, needed) = attempt(&mut buffer, size);
        if status.is_ok() {
            return Some(buffer);
        }
        if !TOO_SMALL.contains(&status.0) {
            return None;
        }
        // 两次调用之间可能又增加了，因此多留一些
        length = (needed as usize).max(length) * 5 / 4 + 64;
    }
    None
}

fn bytes(buffer: &[u64]) -> &[u8] {
    // SAFETY: u64 的内存可以当作字节读取，长度为其八倍，借用期限相同
    unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast(), buffer.len() * 8) }
}

/// 全部进程，不分用户
pub fn entries() -> Vec<table::Entry> {
    // 上次够用的大小
    static LENGTH: AtomicUsize = AtomicUsize::new(1 << 20);
    let buffer = filled(LENGTH.load(Ordering::Relaxed), |buffer, length| {
        let mut needed = 0;
        // SAFETY: 缓冲区可写且按 8 字节对齐，长度如实给出
        let status = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buffer.as_mut_ptr().cast(), length, &mut needed) };
        (status, needed)
    });
    let Some(buffer) = buffer else {
        log::warn!("NtQuerySystemInformation");
        return vec![];
    };
    LENGTH.store(buffer.len() * 8, Ordering::Relaxed);
    table::parse(bytes(&buffer), buffer.as_ptr() as u64)
}

fn query(process: &Handle, class: i32, length: usize) -> Option<Vec<u64>> {
    filled(length, |buffer, length| {
        let mut needed = 0;
        // SAFETY: 句柄有效；缓冲区可写且按 8 字节对齐，长度如实给出
        let status = unsafe { NtQueryInformationProcess(process.raw(), class, buffer.as_mut_ptr().cast(), length, &mut needed) };
        (status, needed)
    })
}

impl Memory for Handle {
    fn read(&self, at: u64, length: usize) -> Read<Vec<u8>> {
        let mut buffer = vec![0u8; length];
        // SAFETY: 句柄以 PROCESS_VM_READ 打开；目标地址只由系统在对方的进程中解释，不可读时返回错误；写入的缓冲区长度如实给出
        match unsafe { ReadProcessMemory(self.raw(), at as *const core::ffi::c_void, buffer.as_mut_ptr().cast(), length, None) } {
            Ok(()) => Read::Value(buffer),
            Err(error) if error.code() == ERROR_ACCESS_DENIED.to_hresult() => Read::Denied,
            Err(_) => Read::Missing,
        }
    }
}

/// 进程环境块的位置
fn block(process: &Handle) -> Option<Block> {
    // 32 位程序另有一份，其中的当前文件夹才会更新
    match query(process, PROCESS_WOW64_INFORMATION, 8)?.first() {
        Some(0) | None => {}
        Some(address) => return Some(Block { address: *address, is_32_bit: true }),
    }
    let address = *query(process, PROCESS_BASIC_INFORMATION, 48)?.get(1)?;
    (address != 0).then_some(Block { address, is_32_bit: false })
}

impl Native {
    pub fn new(machine: String) -> Self {
        let mut session = 0;
        // SAFETY: 指针指向可写的局部变量
        let session = unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }.is_ok().then_some(session);
        Native { held: Mutex::default(), owners: Mutex::default(), holders: holders::Finder::default(), gpu: Mutex::default(), session, machine }
    }

    /// 同一用户以管理员身份运行的，本应用无权得知其所有者；与本应用在同一登录会话中、一般用户也能打开的，即视为这样的进程，
    /// 只计入、不操作。本应用自己以管理员身份运行时没有这种情形，得不到所有者的是系统的进程
    fn is_mine(&self, entry: &table::Entry) -> bool {
        match open_pid(entry.key.pid, PROCESS_ACCESS_RIGHTS(0)) {
            Ok(process) if started(&process) == Some(entry.key.started) => is_mine(&process).unwrap_or(!is_elevated() && self.session == Some(entry.session)),
            _ => false,
        }
    }

    fn with<T>(&self, key: ProcessKey, access: PROCESS_ACCESS_RIGHTS, work: impl FnOnce(&Handle) -> Read<T>) -> Read<T> {
        match open(key, access) {
            Read::Value(process) => work(&process),
            Read::Missing => Read::Missing,
            Read::Denied => Read::Denied,
        }
    }
}

impl Processes for Native {
    fn list(&self) -> Vec<ProcessInfo> {
        // 先取得锁再列出：否则其间由另一线程暂停的新进程会被当作已经退出，随即恢复
        let mut held = self.held.lock().unwrap();
        let entries = entries();
        if entries.is_empty() {
            return vec![];
        }
        let alive: HashSet<ProcessKey> = entries.iter().filter(|entry| entry.threads > 0).map(|entry| entry.key).collect();
        held.retain(|key, _| alive.contains(key));
        let paused = held.keys().copied().collect();
        drop(held);
        let mut owners = self.owners.lock().unwrap();
        owners.retain(|key, _| alive.contains(key));
        table::infos(&entries, std::process::id(), &paused, |entry| *owners.entry(entry.key).or_insert_with(|| self.is_mine(entry)))
    }

    fn arguments(&self, key: ProcessKey) -> Read<Vec<String>> {
        self.with(key, PROCESS_ACCESS_RIGHTS(0), arguments)
    }

    fn environment(&self, key: ProcessKey, names: &[&str]) -> Read<HashMap<String, String>> {
        self.with(key, PROCESS_VM_READ, |process| block(process).map_or(Read::Missing, |block| block.environment(process, names)))
    }

    fn folder(&self, key: ProcessKey) -> Read<PathBuf> {
        self.with(key, PROCESS_VM_READ, |process| match block(process).map_or(Read::Missing, |block| block.folder(process)) {
            Read::Value(folder) => Read::Value(folder.into()),
            Read::Missing => Read::Missing,
            Read::Denied => Read::Denied,
        })
    }

    fn executable(&self, key: ProcessKey) -> Read<PathBuf> {
        self.with(key, PROCESS_ACCESS_RIGHTS(0), |process| image(process).map_or(Read::Missing, |path| Read::Value(path.into())))
    }

    fn application(&self, key: ProcessKey) -> Read<String> {
        self.with(key, PROCESS_ACCESS_RIGHTS(0), |process| {
            // 至多 64 个字符
            let (mut buffer, mut length) = ([0u16; 128], 128);
            // SAFETY: 句柄有效；缓冲区可写，长度（字符）如实给出
            let result = unsafe { GetPackageFamilyName(process.raw(), &mut length, PWSTR(buffer.as_mut_ptr())) };
            if result.is_ok() { Read::Value(super::handle::narrow(&buffer)) } else { Read::Missing }
        })
    }

    fn writable(&self, _key: ProcessKey) -> Read<Vec<PathBuf>> {
        Read::Missing
    }

    fn holders(&self, files: &[PathBuf]) -> HashMap<PathBuf, Vec<ProcessKey>> {
        self.holders.find(files)
    }

    fn listening(&self) -> Option<HashSet<u32>> {
        // 各行的长度与其中进程号的位置：IPv4 为 24 与 20，IPv6 为 56 与 52
        let mut found = listeners(u32::from(AF_INET.0), 24, 20)?;
        found.extend(listeners(u32::from(AF_INET6.0), 56, 52)?);
        Some(found)
    }

    fn windowed(&self) -> Option<HashSet<u32>> {
        let mut found = HashSet::new();
        // SAFETY: found 在调用期间一直有效；EnumWindows 只在本线程、返回之前调用 owner
        unsafe { EnumWindows(Some(owner), LPARAM(&raw mut found as isize)) }.ok()?;
        Some(found)
    }

    fn gpu(&self) -> Option<HashMap<u32, f64>> {
        self.gpu.lock().unwrap().read()
    }

    fn matches_record(&self, key: ProcessKey, start: Option<&str>, domain: Option<&str>) -> Option<bool> {
        if domain.is_some_and(|domain| rules::is_elsewhere(domain, &self.machine)) {
            return Some(false);
        }
        rules::same_start(key.started, start?, &chrono::Local)
    }
}

/// 逐个顶层窗口调用：记下可见窗口所属的进程。控制台的窗口归入最先使用它的程序，也在其中
unsafe extern "system" fn owner(window: HWND, found: LPARAM) -> BOOL {
    // SAFETY: found 为 windowed 中的集合；窗口可能恰好关闭，此时各函数返回失败
    unsafe {
        let mut area = RECT::default();
        if IsWindowVisible(window).as_bool() && GetWindowRect(window, &mut area).is_ok() && rules::is_shown(GetWindowLongPtrW(window, GWL_EXSTYLE) as u32, area.right - area.left, area.bottom - area.top) {
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            (*(found.0 as *mut HashSet<u32>)).insert(pid);
        }
    }
    true.into()
}

fn arguments(process: &Handle) -> Read<Vec<String>> {
    let Some(buffer) = query(process, PROCESS_COMMAND_LINE_INFORMATION, 1024) else { return Read::Missing };
    // 内容为 UNICODE_STRING，其文字紧随其后
    let Some(mut line) = table::text_at(bytes(&buffer), 0, buffer.as_ptr() as u64) else { return Read::Missing };
    // 空的命令行交给系统拆分，会得到本应用自己的路径
    if line.is_empty() {
        return Read::Value(vec![]);
    }
    line.push(0);
    let mut count = 0;
    // SAFETY: 命令行以零结尾；成功时得到 count 个以零结尾的字符串，与指针数组同在一块内存中，读完之前由 Allocated 保持
    unsafe {
        let list = CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut count);
        if list.is_null() {
            return Read::Missing;
        }
        let _owner = Allocated(list.cast());
        Read::Value(std::slice::from_raw_parts(list, count as usize).iter().map(|text| String::from_utf16_lossy(text.as_wide())).collect())
    }
}

/// 可执行文件的完整路径
pub fn image(process: &Handle) -> Option<String> {
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    // SAFETY: 句柄有效；缓冲区可写，长度（字符）如实给出，成功后改为实际的长度
    unsafe { QueryFullProcessImageNameW(process.raw(), PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length) }.ok()?;
    Some(String::from_utf16_lossy(buffer.get(..length as usize)?))
}

/// 其中以此程序运行的，本进程除外
fn instances(entries: &[table::Entry], program: &Path, access: PROCESS_ACCESS_RIGHTS) -> Vec<Handle> {
    // 路径的写法可能不同，如短的 8.3 名称，因此都换为完整的再比较。在别处的同名程序不算
    let Ok(program) = std::fs::canonicalize(program) else { return vec![] };
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let named = entries.iter().filter(|entry| entry.threads > 0 && entry.key.pid != std::process::id() && entry.name.eq_ignore_ascii_case(&name));
    let opened = named.filter_map(|entry| open_pid(entry.key.pid, access).ok());
    opened.filter(|process| image(process).and_then(|image| std::fs::canonicalize(image).ok()).is_some_and(|image| image == program)).collect()
}

/// 结束以此程序运行的全部进程：更新后的版本没有起来时，换回原来的程序之前调用
pub fn end(program: &Path) {
    for process in instances(&entries(), program, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) {
        // SAFETY: 句柄有效，具有结束与等待的权限。退出之后，其程序文件才可以替换
        unsafe {
            let _ = TerminateProcess(process.raw(), 1);
            WaitForSingleObject(process.raw(), 5000);
        }
    }
}

/// 更新所启动的安装程序，或它装好的程序，是否正在运行。msiexec 另有一个常驻的系统服务，因此只看本登录会话中的
pub fn installing(program: &Path) -> bool {
    let mut entries = entries();
    let own = entries.iter().find(|entry| entry.key.pid == std::process::id()).map(|entry| entry.session);
    entries.retain(|entry| entry.threads > 0 && Some(entry.session) == own);
    let given = |key| match open(key, PROCESS_ACCESS_RIGHTS(0)) {
        Read::Value(process) => arguments(&process),
        Read::Missing => Read::Missing,
        Read::Denied => Read::Denied,
    };
    entries.iter().any(|entry| rules::is_installer(&entry.name, || given(entry.key))) || !instances(&entries, program, PROCESS_ACCESS_RIGHTS(0)).is_empty()
}

/// 表的开头为行数，其后各行长 row 字节，进程号在行内 pid 处
fn listeners(family: u32, row: usize, pid: usize) -> Option<HashSet<u32>> {
    let mut length = 16 << 10;
    for _ in 0..8 {
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        length = (buffer.len() * 8) as u32;
        // SAFETY: 缓冲区可写且对齐，长度如实给出；不够大时系统写回所需的长度
        let result = WIN32_ERROR(unsafe { GetExtendedTcpTable(Some(buffer.as_mut_ptr().cast()), &mut length, false, family, TCP_TABLE_OWNER_PID_LISTENER, 0) });
        if result.is_ok() {
            let data = bytes(&buffer);
            return (0..table::u32_at(data, 0)? as usize).map(|index| table::u32_at(data, 4 + index * row + pid)).collect();
        }
        if result != ERROR_INSUFFICIENT_BUFFER {
            // 没有安装 IPv6 时没有这张表
            return (family == u32::from(AF_INET6.0)).then(HashSet::new);
        }
        length += 4 << 10;
    }
    None
}
