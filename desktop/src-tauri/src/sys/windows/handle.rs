//! 句柄、令牌与注册表的安全包装。句柄一律由 [`Handle`] 持有，离开作用域即关闭。

use crate::contract::ProcessKey;
use crate::sys::Read;
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, HLOCAL};
use windows::Win32::Security::{GetLengthSid, GetTokenInformation, TokenElevation, TokenUser, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::Registry::{RegGetValueW, HKEY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_ACCESS_RIGHTS, PROCESS_QUERY_LIMITED_INFORMATION};

pub struct Handle(HANDLE);

// SAFETY: 内核句柄只是本进程内的一个编号，可在任何线程使用与关闭；此类型不可复制，因此只关闭一次
unsafe impl Send for Handle {}
// SAFETY: 同上；经由共享引用只能取得编号，各系统调用自行同步
unsafe impl Sync for Handle {}

impl Handle {
    /// # Safety
    /// handle 须为有效、由调用方独有、应以 `CloseHandle` 关闭的句柄
    pub unsafe fn own(handle: HANDLE) -> Self {
        Handle(handle)
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: 由 own 的前提，句柄有效且归此处独有，此后不再使用
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// 由系统以 LocalAlloc 分配、须由调用方释放的内存
pub struct Allocated(pub *mut core::ffi::c_void);

impl Drop for Allocated {
    fn drop(&mut self) {
        // SAFETY: 指针由系统以 LocalAlloc 分配并交给调用方，只在此处释放一次；为空时系统不做任何事
        unsafe { LocalFree(Some(HLOCAL(self.0))) };
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// 至第一个零为止
pub fn narrow(text: &[u16]) -> String {
    String::from_utf16_lossy(text.split(|unit| *unit == 0).next().unwrap_or_default())
}

pub fn filetime(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// 启动时间；已经退出的为 `None`。能够打开不代表仍在运行：只要还有句柄没有关闭，进程对象就一直存在
pub fn started(process: &Handle) -> Option<u64> {
    let (mut created, mut ended, mut kernel, mut user) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
    // SAFETY: 句柄有效；四个指针都指向可写的局部变量
    unsafe { GetProcessTimes(process.raw(), &mut created, &mut ended, &mut kernel, &mut user) }.ok()?;
    (filetime(ended) == 0).then(|| filetime(created))
}

/// 打开进程并在同一句柄上核对启动时间，此后的操作都针对该进程，不受进程号重用的影响。
/// access 之外另加查询权限；已退出或进程号已归他人的为 `Missing`
pub fn open(key: ProcessKey, access: PROCESS_ACCESS_RIGHTS) -> Read<Handle> {
    let handle = match open_pid(key.pid, access) {
        Ok(handle) => handle,
        Err(error) if error.code() == ERROR_ACCESS_DENIED.to_hresult() => return Read::Denied,
        Err(_) => return Read::Missing,
    };
    if started(&handle) == Some(key.started) { Read::Value(handle) } else { Read::Missing }
}

pub fn open_pid(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> windows::core::Result<Handle> {
    // SAFETY: 不传入指针；成功时返回的句柄由此处独有
    unsafe { OpenProcess(access | PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map(|handle| Handle::own(handle)) }
}

fn token(process: HANDLE) -> windows::core::Result<Handle> {
    let mut token = HANDLE::default();
    // SAFETY: process 由调用方保证有效；成功时得到的句柄由此处独有
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        Ok(Handle::own(token))
    }
}

/// 进程所属用户的标识（SID）
fn user(process: HANDLE) -> windows::core::Result<Vec<u8>> {
    let token = token(process)?;
    let mut length = 0;
    // SAFETY: 长度为零、没有缓冲区，只用来取得所需的长度
    if let Err(error) = unsafe { GetTokenInformation(token.raw(), TokenUser, None, 0, &mut length) } {
        if error.code() != ERROR_INSUFFICIENT_BUFFER.to_hresult() {
            return Err(error);
        }
    }
    // 其中含指针，因此按 8 字节对齐
    let mut buffer = vec![0u64; (length as usize).div_ceil(8).max(size_of::<TOKEN_USER>().div_ceil(8))];
    // SAFETY: 缓冲区可写，长度如实给出；成功后开头为 TOKEN_USER，其中的 Sid 指向同一缓冲区，在读取期间有效
    unsafe {
        GetTokenInformation(token.raw(), TokenUser, Some(buffer.as_mut_ptr().cast()), (buffer.len() * 8) as u32, &mut length)?;
        let sid = (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        Ok(std::slice::from_raw_parts(sid.0.cast::<u8>(), GetLengthSid(sid) as usize).to_vec())
    }
}

/// 本应用是否以管理员身份运行
pub fn is_elevated() -> bool {
    static ELEVATED: OnceLock<bool> = OnceLock::new();
    *ELEVATED.get_or_init(|| {
        let (mut elevation, mut length) = (TOKEN_ELEVATION::default(), 0);
        // SAFETY: 本进程的伪句柄总是有效；结构可写，大小如实给出
        let known = token(unsafe { GetCurrentProcess() }).and_then(|token| unsafe { GetTokenInformation(token.raw(), TokenElevation, Some((&raw mut elevation).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut length) });
        known.is_ok() && elevation.TokenIsElevated != 0
    })
}

/// 是否属于本用户；`None` 为无权得知
pub fn is_mine(process: &Handle) -> Option<bool> {
    static OWN: OnceLock<Vec<u8>> = OnceLock::new();
    let own = match OWN.get() {
        Some(own) => own,
        // SAFETY: 本进程的伪句柄总是有效，也不需要关闭
        None => OWN.get_or_init(|| user(unsafe { GetCurrentProcess() }).unwrap_or_default()),
    };
    match user(process.raw()) {
        Ok(user) => Some(!own.is_empty() && user == *own),
        Err(_) => None,
    }
}

/// 注册表中的数字；没有或类型不符时为 `None`
pub fn registry_number(root: HKEY, key: &str, name: &str) -> Option<u32> {
    let (key, name, mut value, mut size) = (wide(key), wide(name), 0u32, 4u32);
    // SAFETY: 两个字符串以零结尾；缓冲区为四字节的局部变量，长度如实给出
    let result = unsafe { RegGetValueW(root, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_DWORD, None, Some((&raw mut value).cast()), Some(&mut size)) };
    result.is_ok().then_some(value)
}

pub fn registry_text(root: HKEY, key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut buffer = [0u16; 512];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: 两个字符串以零结尾；缓冲区可写，长度（字节）如实给出，系统保证结果以零结尾
    let result = unsafe { RegGetValueW(root, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size)) };
    result.is_ok().then(|| narrow(&buffer))
}
