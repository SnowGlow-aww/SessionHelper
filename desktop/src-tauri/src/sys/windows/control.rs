//! 操作进程。每次都在同一句柄上先核对启动时间与所有者，再执行。

use super::handle::{is_mine, open, Handle};
use super::processes::{entries, Native};
use crate::contract::ProcessKey;
use crate::sys::{Control, ControlAbilities, Paused, Read};
use std::path::Path;
use std::sync::LazyLock;
use windows::core::{s, w};
use windows::Win32::Foundation::{HANDLE, NTSTATUS};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::{
    GetPriorityClass, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation, TerminateProcess, BELOW_NORMAL_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, PROCESS_ACCESS_RIGHTS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, PROCESS_SET_INFORMATION, PROCESS_SUSPEND_RESUME, PROCESS_TERMINATE,
};

/// `tests/processes.rs` 在 Windows 11 上通过之后改为真：识别命令、暂停、核对启动时间三项没有通过真实进程的测试之前，
/// 不提供暂停与自动干预（DESIGN.md 第 1.1、5.2 节）。测试时视为已通过，否则测不到
const VERIFIED: bool = cfg!(feature = "process-tests");

type CreateStateChange = unsafe extern "system" fn(state: *mut HANDLE, access: u32, attributes: *const core::ffi::c_void, process: HANDLE, reserved: u64) -> NTSTATUS;
type ChangeState = unsafe extern "system" fn(state: HANDLE, process: HANDLE, action: i32, extended: *const core::ffi::c_void, length: usize, reserved: u64) -> NTSTATUS;

const PROCESS_STATE_CHANGE_STATE: u32 = 1;
const PROCESS_STATE_CHANGE_SUSPEND: i32 = 0;

/// 以状态对象暂停进程的两个函数，自 Windows 11 起才有。Windows 10 上没有可靠的做法：
/// `NtSuspendProcess` 不会随本应用退出而撤销，应用崩溃后进程便一直停着
static STATE_CHANGE: LazyLock<Option<(CreateStateChange, ChangeState)>> = LazyLock::new(|| {
    // SAFETY: ntdll 总已载入且不会卸载；两个名称以零结尾。函数的签名取自公开的头文件（phnt），自首次出现起没有变过
    unsafe {
        let module = GetModuleHandleW(w!("ntdll.dll")).ok()?;
        let create = GetProcAddress(module, s!("NtCreateProcessStateChange"))?;
        let change = GetProcAddress(module, s!("NtChangeProcessState"))?;
        Some((std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateStateChange>(create), std::mem::transmute::<unsafe extern "system" fn() -> isize, ChangeState>(change)))
    }
});

/// 属于本用户的进程。本应用自己不可操作
fn own(key: ProcessKey, access: PROCESS_ACCESS_RIGHTS) -> Option<Handle> {
    match open(key, access) {
        Read::Value(process) if key.pid != std::process::id() && is_mine(&process) == Some(true) => Some(process),
        _ => None,
    }
}

/// 暂停进程，返回保持其暂停的状态对象；关闭该对象时由系统恢复，因此本应用无论怎样退出，进程都不会一直停着
fn suspend(key: ProcessKey) -> Option<Handle> {
    let (create, change) = (*STATE_CHANGE)?;
    let process = own(key, PROCESS_SUSPEND_RESUME | PROCESS_SET_INFORMATION)?;
    let mut state = HANDLE::default();
    // SAFETY: 进程的句柄有效并具有所需的权限；成功时得到的状态对象由此处独有。其余参数按约定为空或零
    unsafe {
        create(&mut state, PROCESS_STATE_CHANGE_STATE, std::ptr::null(), process.raw(), 0).ok().ok()?;
        let state = Handle::own(state);
        change(state.raw(), process.raw(), PROCESS_STATE_CHANGE_SUSPEND, std::ptr::null(), 0, 0).ok().ok()?;
        Some(state)
    }
}

impl Native {
    fn is_suspended(&self, key: ProcessKey) -> bool {
        entries().iter().any(|entry| entry.key == key && entry.suspended)
    }
}

impl Control for Native {
    fn exists(&self, key: ProcessKey) -> bool {
        matches!(open(key, PROCESS_ACCESS_RIGHTS(0)), Read::Value(_))
    }

    fn is_paused(&self, key: ProcessKey) -> bool {
        self.exists(key) && (self.held.lock().unwrap().contains_key(&key) || self.is_suspended(key))
    }

    /// 上级 shell 只等待进程退出，察觉不到暂停，因此不必一并停下
    fn pause(&self, keys: &[ProcessKey]) -> Paused {
        let mut held = self.held.lock().unwrap();
        // 上级先于下级启动，按启动时间依次停下
        let mut keys = keys.to_vec();
        keys.sort_by_key(|key| (key.started, key.pid));
        keys.retain(|key| {
            if held.contains_key(key) {
                return self.exists(*key);
            }
            suspend(*key).map(|state| held.insert(*key, state)).is_some()
        });
        Paused { keys, holders: Default::default() }
    }

    /// 只恢复由本应用暂停的；本就在运行的视为已恢复。由他人（如调试器）暂停的不触动
    fn resume(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        let resumed = |key: &ProcessKey| {
            let state = self.held.lock().unwrap().remove(key);
            let was_held = state.is_some();
            // 关闭状态对象，由系统恢复。与本应用意外退出时是同一途径
            drop(state);
            self.exists(*key) && (was_held || !self.is_suspended(*key))
        };
        keys.iter().filter(|key| resumed(key)).copied().collect()
    }

    fn terminate(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        let ended = |key: &ProcessKey| {
            // 不使用 GenerateConsoleCtrlEvent：它会波及同一控制台中的 Claude Code
            // SAFETY: 句柄有效，具有结束的权限
            let done = own(*key, PROCESS_TERMINATE).is_some_and(|process| unsafe { TerminateProcess(process.raw(), 1) }.is_ok());
            if done {
                self.held.lock().unwrap().remove(key);
            }
            done
        };
        keys.iter().filter(|key| ended(key)).copied().collect()
    }

    /// terminate 已是直接结束
    fn force_quit(&self, _keys: &[ProcessKey]) {}

    fn lower_priority(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        keys.iter().filter(|key| own(**key, PROCESS_SET_INFORMATION).is_some_and(|process| lower(&process))).copied().collect()
    }

    /// 暂停由状态对象保持，本应用退出时由系统撤销，不需要守护进程
    fn guard(&self, _list: &Path) -> bool {
        STATE_CHANGE.is_some()
    }

    fn abilities(&self) -> ControlAbilities {
        let pause = VERIFIED && STATE_CHANGE.is_some();
        ControlAbilities { pause, intervene: pause, graceful: false }
    }
}

fn lower(process: &Handle) -> bool {
    // SAFETY: 句柄有效，具有设定与查询的权限；结构的大小如实给出
    unsafe {
        // 已经更低的不提高
        if GetPriorityClass(process.raw()) != IDLE_PRIORITY_CLASS.0 && SetPriorityClass(process.raw(), BELOW_NORMAL_PRIORITY_CLASS).is_err() {
            return false;
        }
        // 另请系统以较省电的方式运行（EcoQoS）。在 Windows 10 上含义不同，因此只在 Windows 11 上设定；不成功也无妨
        if STATE_CHANGE.is_some() {
            let throttling = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED, StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED };
            let _ = SetProcessInformation(process.raw(), ProcessPowerThrottling, (&raw const throttling).cast(), size_of_val(&throttling) as u32);
        }
        true
    }
}
