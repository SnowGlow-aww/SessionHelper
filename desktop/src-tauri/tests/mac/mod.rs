//! 只供在 macOS 上开发时运行 `processes.rs`：以真实的进程核对看护，不随应用发布。
//! 只列出、也只操作测试程序自己启动的进程（以可执行文件判断），因此不会触及电脑上的其他进程。

use sessions_helper::contract::{Millis, ProcessKey};
use sessions_helper::sys::demo::Machine;
use sessions_helper::sys::{Control, ControlAbilities, Paused, ProcessInfo, Processes, Read, System};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

extern "C" {
    fn proc_listallpids(buffer: *mut c_void, size: c_int) -> c_int;
    fn proc_pidinfo(pid: c_int, flavor: c_int, argument: u64, buffer: *mut c_void, size: c_int) -> c_int;
    fn proc_pidpath(pid: c_int, buffer: *mut c_void, size: u32) -> c_int;
    fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut c_void) -> c_int;
    fn mach_timebase_info(info: *mut [u32; 2]) -> c_int;
    fn sysctl(name: *mut c_int, count: u32, old: *mut c_void, length: *mut usize, new: *mut c_void, size: usize) -> c_int;
    fn getsid(pid: c_int) -> c_int;
    fn getuid() -> u32;
    fn kill(pid: c_int, signal: c_int) -> c_int;
    fn setpriority(which: c_int, who: u32, priority: c_int) -> c_int;
}

const TERM: c_int = 15;
const KILL: c_int = 9;
const STOP: c_int = 17;
const CONT: c_int = 19;

/// 系统头文件中的 `proc_bsdinfo`
#[repr(C)]
#[derive(Default)]
struct Basic {
    flags: u32,
    status: u32,
    exit: u32,
    pid: u32,
    parent: u32,
    user: u32,
    others: [u32; 6],
    short: [u8; 16],
    name: [u8; 32],
    rest: [u32; 5],
    nice: i32,
    seconds: u64,
    micros: u64,
}

fn basic(pid: u32) -> Option<Basic> {
    let mut info = Basic::default();
    let size = size_of::<Basic>() as c_int;
    // SAFETY: 缓冲区与所给的大小相符。3 为 PROC_PIDTBSDINFO
    let read = unsafe { proc_pidinfo(pid as c_int, 3, 0, (&raw mut info).cast(), size) };
    // SAFETY: 没有参数，总能成功
    (read == size && info.user == unsafe { getuid() } && info.status != 5).then_some(info)
}

fn started(info: &Basic) -> u64 {
    info.seconds * 1_000_000 + info.micros
}

fn program(pid: u32) -> Option<PathBuf> {
    let mut buffer = [0u8; 4096];
    // SAFETY: 缓冲区与所给的大小相符
    let length = unsafe { proc_pidpath(pid as c_int, buffer.as_mut_ptr().cast(), 4096) };
    (length > 0).then(|| PathBuf::from(String::from_utf8_lossy(&buffer[..length as usize]).into_owned()))
}

/// 由测试程序启动、且启动时间相符
fn ours(key: ProcessKey) -> bool {
    key.pid != std::process::id() && basic(key.pid).is_some_and(|info| started(&info) == key.started) && program(key.pid) == std::env::current_exe().ok().and_then(|path| std::fs::canonicalize(path).ok())
}

fn signal(keys: &[ProcessKey], signals: &[c_int]) -> Vec<ProcessKey> {
    // SAFETY: 已核对该进程由测试启动；进程号在核对与发出之间被重用的可能，在测试中可忽略
    keys.iter().filter(|key| ours(**key) && signals.iter().all(|number| unsafe { kill(key.pid as c_int, *number) } == 0)).copied().collect()
}

/// 参数与环境变量，都以零结尾
fn texts(pid: u32) -> Option<(Vec<String>, Vec<String>)> {
    let (mut name, mut length) = ([1, 49, pid as c_int], 1 << 20);
    let mut buffer = vec![0u8; length];
    // SAFETY: 缓冲区与所给的大小相符。1、49 为 CTL_KERN、KERN_PROCARGS2
    if unsafe { sysctl(name.as_mut_ptr(), 3, buffer.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0) } != 0 || length < 4 {
        return None;
    }
    let count = u32::from_ne_bytes(buffer[..4].try_into().unwrap()) as usize;
    let rest = &buffer[4..length];
    let after = rest.iter().position(|byte| *byte == 0)?;
    let first = after + rest[after..].iter().position(|byte| *byte != 0)?;
    let mut all = rest[first..].split(|byte| *byte == 0).map(|text| String::from_utf8_lossy(text).into_owned());
    let arguments = all.by_ref().take(count).collect();
    Some((arguments, all.take_while(|text| !text.is_empty()).collect()))
}

struct Mac;

impl Processes for Mac {
    fn list(&self) -> Vec<ProcessInfo> {
        let mut pids = vec![0 as c_int; 16384];
        // SAFETY: 缓冲区与所给的大小相符
        let count = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * 4) as c_int) };
        let mut base = [0; 2];
        // SAFETY: 写入两个 32 位整数
        unsafe { mach_timebase_info(&mut base) };
        let nanoseconds = |ticks: u64| ticks * u64::from(base[0]) / u64::from(base[1]);
        pids.iter().take(count.max(0) as usize).filter_map(|pid| {
            let info = basic(*pid as u32)?;
            let key = ProcessKey { pid: info.pid, started: started(&info) };
            if !ours(key) {
                return None;
            }
            let mut usage = [0u64; 64];
            // SAFETY: rusage_info_v2 为 18 个 64 位整数，缓冲区足够
            if unsafe { proc_pid_rusage(*pid, 2, usage.as_mut_ptr().cast()) } != 0 {
                return None;
            }
            let own = usage[2] + usage[3];
            let name = String::from_utf8_lossy(&info.name).trim_end_matches('\0').to_string();
            Some(ProcessInfo {
                key,
                parent: Some(info.parent).filter(|parent| *parent > 1),
                // SAFETY: 只查询
                group: Some(unsafe { getsid(*pid) }),
                name,
                started_at: (key.started / 1000) as Millis,
                cpu: nanoseconds(own),
                cpu_total: nanoseconds(own + usage[12] + usage[13]),
                memory: usage[9],
                committed: usage[9],
                paused: info.status == 4,
                lowered: info.nice >= 10,
                orphaned: info.parent == 1,
            })
        }).collect()
    }
    fn arguments(&self, key: ProcessKey) -> Read<Vec<String>> {
        texts(key.pid).filter(|_| ours(key)).map_or(Read::Missing, |(arguments, _)| Read::Value(arguments))
    }
    fn environment(&self, key: ProcessKey, names: &[&str]) -> Read<HashMap<String, String>> {
        let Some((_, all)) = texts(key.pid).filter(|_| ours(key)) else { return Read::Missing };
        Read::Value(all.iter().filter_map(|text| text.split_once('=')).filter(|(name, _)| names.contains(name)).map(|(name, value)| (name.into(), value.into())).collect())
    }
    fn folder(&self, _key: ProcessKey) -> Read<PathBuf> {
        Read::Missing
    }
    fn executable(&self, key: ProcessKey) -> Read<PathBuf> {
        program(key.pid).map_or(Read::Missing, Read::Value)
    }
    fn application(&self, _key: ProcessKey) -> Read<String> {
        Read::Missing
    }
    fn writable(&self, _key: ProcessKey) -> Read<Vec<PathBuf>> {
        Read::Missing
    }
    fn holders(&self, _files: &[PathBuf]) -> HashMap<PathBuf, Vec<ProcessKey>> {
        HashMap::new()
    }
    fn listening(&self) -> Option<HashSet<u32>> {
        let pids = self.list().iter().map(|info| info.key.pid.to_string()).collect::<Vec<_>>().join(",");
        let output = Command::new("/usr/sbin/lsof").args(["-nP", "-a", "-iTCP", "-sTCP:LISTEN", "-Fp", "-p", &pids]).output().ok()?;
        Some(String::from_utf8_lossy(&output.stdout).lines().filter_map(|line| line.strip_prefix('p')?.parse().ok()).collect())
    }
    fn windowed(&self) -> Option<HashSet<u32>> {
        Some(HashSet::new())
    }
    fn gpu(&self) -> Option<HashMap<u32, f64>> {
        None
    }
    fn matches_record(&self, _key: ProcessKey, _start: Option<&str>, _domain: Option<&str>) -> Option<bool> {
        None
    }
}

impl Control for Mac {
    fn exists(&self, key: ProcessKey) -> bool {
        ours(key)
    }
    fn is_paused(&self, key: ProcessKey) -> bool {
        ours(key) && basic(key.pid).is_some_and(|info| info.status == 4)
    }
    fn pause(&self, keys: &[ProcessKey]) -> Paused {
        Paused { keys: signal(keys, &[STOP]), holders: HashMap::new() }
    }
    fn resume(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        signal(keys, &[CONT])
    }
    fn terminate(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        signal(keys, &[TERM, CONT])
    }
    fn force_quit(&self, keys: &[ProcessKey]) {
        signal(keys, &[KILL]);
    }
    fn lower_priority(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        // SAFETY: 已核对该进程由测试启动
        keys.iter().filter(|key| ours(**key) && unsafe { setpriority(0, key.pid, 10) } == 0).copied().collect()
    }
    /// 没有守护，因此不测试应用被强制结束的情形
    fn guard(&self, _list: &Path) -> bool {
        true
    }
    fn abilities(&self) -> ControlAbilities {
        ControlAbilities { pause: true, intervene: true, graceful: true }
    }
}

pub fn system() -> System {
    System { processes: Arc::new(Mac), control: Arc::new(Mac), ..Machine::new().system() }
}
