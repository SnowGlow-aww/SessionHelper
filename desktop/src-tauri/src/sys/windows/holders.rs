//! 正打开着某个文件的进程：先直接向文件系统查询；不支持时改用 Restart Manager，它较慢，因此至多每 30 秒一次。
//!
//! 只用于锁文件。不试图加锁，否则对方会打不开；也绝不调用 `RmShutdown`。

use super::handle::{open_pid, started};
use super::rules;
use crate::contract::ProcessKey;
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::{link, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_MORE_DATA, HANDLE, NTSTATUS};
use windows::Win32::Storage::FileSystem::{FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
use windows::Win32::System::RestartManager::{RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY, RM_PROCESS_INFO};
use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;

link!("ntdll.dll" "system" fn NtQueryInformationFile(file: HANDLE, status: *mut [usize; 2], buffer: *mut core::ffi::c_void, length: u32, class: i32) -> NTSTATUS);

const FILE_PROCESS_IDS_USING_FILE_INFORMATION: i32 = 47;
const MISMATCH: NTSTATUS = NTSTATUS(0xC000_0004u32 as i32);

type Holders = HashMap<PathBuf, Vec<ProcessKey>>;

#[derive(Default)]
pub struct Finder {
    /// 上次以 Restart Manager 查询的时间与结果
    slow: Mutex<Option<(Instant, Holders)>>,
}

impl Finder {
    pub fn find(&self, files: &[PathBuf]) -> Holders {
        let (mut found, mut rest) = (HashMap::new(), vec![]);
        for file in files {
            match users(file) {
                Some(pids) => drop(found.insert(file.clone(), pids.into_iter().filter_map(key).collect::<Vec<_>>())),
                None if file.exists() => rest.push(file.clone()),
                None => {}
            }
        }
        if !rest.is_empty() {
            let mut slow = self.slow.lock().unwrap();
            if slow.as_ref().is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(30)) {
                *slow = Some((Instant::now(), managed(&rest)));
            }
            let known = slow.iter().flat_map(|(_, known)| known);
            found.extend(known.filter(|(file, _)| rest.contains(file)).map(|(file, keys)| (file.clone(), keys.clone())));
        }
        found.retain(|_, keys| !keys.is_empty());
        found
    }
}

fn key(pid: u32) -> Option<ProcessKey> {
    if pid == std::process::id() {
        return None;
    }
    Some(ProcessKey { pid, started: started(&open_pid(pid, PROCESS_ACCESS_RIGHTS(0)).ok()?)? })
}

/// 直接查询；不支持（如网络位置、较早的文件系统）或文件不存在时为 `None`
pub fn users(file: &Path) -> Option<Vec<u32>> {
    // 只取属性，因此不受对方独占的影响，也不妨碍对方删除或改名
    let file = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0).share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0).open(file).ok()?;
    let mut count = 62;
    loop {
        // 开头为数量，其后逐个为进程号，都占 8 字节
        let mut buffer = vec![0u64; count + 1];
        let mut outcome = [0usize; 2];
        // SAFETY: 句柄在 file 存续期间有效；IO_STATUS_BLOCK 为两个指针大小；缓冲区可写且对齐，长度如实给出。以同步方式打开，返回时已写完
        let status = unsafe { NtQueryInformationFile(HANDLE(file.as_raw_handle()), &mut outcome, buffer.as_mut_ptr().cast(), (buffer.len() * 8) as u32, FILE_PROCESS_IDS_USING_FILE_INFORMATION) };
        if status.is_ok() {
            let found = buffer[0] as u32 as usize;
            return Some(buffer[1..].iter().take(found).map(|pid| *pid as u32).collect());
        }
        if status != MISMATCH || count > 8192 {
            return None;
        }
        count *= 4;
    }
}

/// Restart Manager 只给出一组文件合计的持有者，因此先查全部，有持有者时再逐步细分
pub fn managed(files: &[PathBuf]) -> Holders {
    let names: Vec<Vec<u16>> = files.iter().map(|file| file.as_os_str().encode_wide().chain([0]).collect()).collect();
    let found = rules::separate(files.len(), &mut |range| session(&names[range]).unwrap_or_default());
    found.into_iter().map(|(index, keys)| (files[index].clone(), keys)).collect()
}

struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: 编号由 RmStartSession 给出，只在此处结束一次
        let _ = unsafe { RmEndSession(self.0) };
    }
}

fn session(names: &[Vec<u16>]) -> Option<Vec<ProcessKey>> {
    let (mut id, mut name) = (0, [0u16; CCH_RM_SESSION_KEY as usize + 1]);
    // SAFETY: 名称的缓冲区长度为文档所要求的 CCH_RM_SESSION_KEY + 1
    unsafe { RmStartSession(&mut id, None, PWSTR(name.as_mut_ptr())) }.ok().ok()?;
    let session = Session(id);
    let files: Vec<PCWSTR> = names.iter().map(|name| PCWSTR(name.as_ptr())).collect();
    // SAFETY: 各名称以零结尾，在调用期间有效
    unsafe { RmRegisterResources(session.0, Some(&files), None, None) }.ok().ok()?;
    let mut capacity = 16;
    for _ in 0..6 {
        let mut list = vec![RM_PROCESS_INFO::default(); capacity as usize];
        let (mut needed, mut count, mut reasons) = (0, capacity, 0);
        // SAFETY: 数组可写，其中的项数如实给出；成功后 count 为实际写入的项数
        let result = unsafe { RmGetList(session.0, &mut needed, &mut count, Some(list.as_mut_ptr()), &mut reasons) };
        if result.is_ok() {
            list.truncate(count as usize);
            let keys = list.iter().map(|item| ProcessKey { pid: item.Process.dwProcessId, started: super::handle::filetime(item.Process.ProcessStartTime) });
            return Some(keys.filter(|key| key.pid != std::process::id()).collect());
        }
        if result != ERROR_MORE_DATA {
            return None;
        }
        capacity = needed + 8;
    }
    None
}
