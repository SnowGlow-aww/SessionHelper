//! 由 `/proc` 得知各进程的情况。根目录与各项时刻由外部给出，因此可在任何系统上以虚构的目录测试（`tests/linux/main.rs`）。

use super::{gpu, parse};
use crate::contract::{Millis, ProcessKey};
use crate::sys::{ProcessInfo, Processes, Read};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, ErrorKind, Read as _};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// NVIDIA 的驱动不写 fdinfo，另由 NVML 得知
pub trait Nvidia: Send + Sync {
    fn present(&self) -> bool;
    /// 自上次调用以来各进程的占用。users 为打开着显卡的进程，为空时不去打扰显卡
    fn usage(&self, users: &HashSet<u32>) -> Option<HashMap<u32, f64>>;
}

/// `/proc` 之外的条件
pub struct Outside {
    pub user: u32,
    /// 本应用自己的进程号
    pub own: u32,
    /// 开机的时刻，即现在的时刻减去开机后的时间（含休眠）
    pub boot: Box<dyn Fn() -> Millis + Send + Sync>,
    /// Claude Code 记录中的 pidDomain：`linux:<machine-id>:pid:[…]`
    pub domain: Option<String>,
    /// 显卡驱动是否写出占用；只在没有进程打开着显卡、因而无从得知时询问一次
    pub counters: Box<dyn Fn() -> bool + Send + Sync>,
    /// 与桌面的显示服务相连的套接字；无法得知时为 `None`
    pub displays: Box<dyn Fn() -> Option<HashSet<u64>> + Send + Sync>,
    pub nvidia: Option<Box<dyn Nvidia>>,
}

/// 逐个查看打开的文件较慢（五百个进程约三十毫秒），因此沿用一段时间
const FILES_LAST: Duration = Duration::from_secs(10);

pub struct Proc {
    root: PathBuf,
    outside: Outside,
    /// 开机时刻随对时略有变动，相差不大时沿用，以免启动时间来回跳动
    boot: Mutex<Option<Millis>>,
    origins: Mutex<Origins>,
    files: Mutex<Files>,
    held: Mutex<HashMap<PathBuf, (Instant, Vec<ProcessKey>)>>,
    engines: Mutex<Engines>,
}

/// 由连续几次读取才能得知的
#[derive(Default)]
struct Origins {
    /// 其他用户的进程，不必再读
    foreign: HashSet<ProcessKey>,
    /// 首次见到时的上级，以及上级是否已退出。换过上级的不会再换回来
    parents: HashMap<ProcessKey, (u32, bool)>,
}

/// 各进程打开的套接字与显卡
#[derive(Default)]
struct Files {
    at: Option<Instant>,
    sockets: HashMap<u64, Vec<u32>>,
    /// 找过而没有持有者的，例如属于无权查看的进程；不因此反复查看
    unknown: HashSet<u64>,
    cards: Vec<(u32, Vec<PathBuf>)>,
    nvidia: HashSet<u32>,
}

#[derive(Default)]
struct Engines {
    last: Option<(Instant, gpu::Readings)>,
    counted: Option<bool>,
}

/// 读完 stat 或 status；buffer 重复使用。返回内容的长度。内核一次给出这两者的全部内容，没有读满即已结束，不必再读一次
fn load(path: &Path, buffer: &mut Vec<u8>) -> io::Result<usize> {
    let (mut file, mut length) = (fs::File::open(path)?, 0);
    if buffer.len() < 8192 {
        buffer.resize(8192, 0);
    }
    loop {
        if length == buffer.len() {
            buffer.resize(length * 2, 0);
        }
        match file.read(&mut buffer[length..]) {
            Ok(count) if length + count < buffer.len() => return Ok(length + count),
            Ok(count) => length += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// 已被删除或替换的文件，内核在其路径之后注明
fn undeleted(path: PathBuf) -> (PathBuf, bool) {
    const MARK: &[u8] = b" (deleted)";
    let mut bytes = path.into_os_string().into_vec();
    let deleted = bytes.ends_with(MARK);
    if deleted {
        bytes.truncate(bytes.len() - MARK.len());
    }
    (PathBuf::from(std::ffi::OsString::from_vec(bytes)), deleted)
}

impl Proc {
    pub fn new(root: PathBuf, outside: Outside) -> Self {
        Proc { root, outside, boot: Mutex::default(), origins: Mutex::default(), files: Mutex::default(), held: Mutex::default(), engines: Mutex::default() }
    }

    pub fn folder_of(&self, pid: u32) -> PathBuf {
        self.root.join(pid.to_string())
    }

    fn pids(&self) -> Vec<(u32, PathBuf)> {
        let entries = fs::read_dir(&self.root).into_iter().flatten().flatten();
        entries.filter_map(|entry| Some((entry.file_name().to_str()?.parse().ok()?, entry.path()))).collect()
    }

    /// 本用户的一个进程；不存在、已成为僵尸或属于其他用户时为 `None`
    pub fn find(&self, pid: u32) -> Option<parse::Stat> {
        let (folder, mut buffer) = (self.folder_of(pid), Vec::new());
        let length = load(&folder.join("stat"), &mut buffer).ok()?;
        let stat = parse::stat(&buffer[..length]).filter(|stat| !matches!(stat.state, b'Z' | b'X' | b'x'))?;
        let length = load(&folder.join("status"), &mut buffer).ok()?;
        (parse::status(&buffer[..length])?.user == self.outside.user).then_some(stat)
    }

    /// 进程号可能已重新使用，因此同时核对启动时间
    pub fn matches(&self, key: ProcessKey) -> bool {
        key.pid > 1 && key.pid != self.outside.own && self.find(key.pid).is_some_and(|stat| stat.started == key.started)
    }

    /// 读完之后才核对启动时间：退出的进程不会再现，此时仍是它，读取时便也是它
    fn read<T>(&self, key: ProcessKey, work: impl FnOnce(&Path) -> io::Result<Option<T>>) -> Read<T> {
        let result = work(&self.folder_of(key.pid));
        let mut buffer = Vec::new();
        let same = load(&self.folder_of(key.pid).join("stat"), &mut buffer).ok().and_then(|length| parse::stat(&buffer[..length])).is_some_and(|stat| stat.started == key.started);
        match result {
            _ if !same => Read::Missing,
            Ok(Some(value)) => Read::Value(value),
            Err(error) if error.kind() == ErrorKind::PermissionDenied => Read::Denied,
            _ => Read::Missing,
        }
    }

    fn boot(&self) -> Millis {
        let (now, mut last) = ((self.outside.boot)(), self.boot.lock().unwrap());
        match *last {
            Some(last) if (last - now).abs() < 500 => last,
            _ => *last.insert(now),
        }
    }

    /// 内核只保留名称的前 15 个字节；其余的由可执行文件或首个参数补全
    fn full_name(&self, pid: u32, name: String) -> String {
        let folder = self.folder_of(pid);
        let program = fs::read_link(folder.join("exe")).ok().and_then(|path| Some(undeleted(path).0.file_name()?.to_string_lossy().into_owned()));
        let first = || {
            let text = fs::read(folder.join("cmdline")).ok()?;
            let first = parse::arguments(&text).into_iter().next()?;
            Some(first.rsplit('/').next()?.to_string())
        };
        program.filter(|full| full.starts_with(&name)).or_else(|| first().filter(|full| full.starts_with(&name))).unwrap_or(name)
    }

    /// 本用户各进程打开的文件：进程号、描述符与其所指。其他用户的无权查看
    fn each_file(&self, mut see: impl FnMut(u32, &Path, &Path)) {
        for (pid, folder) in self.pids() {
            if pid == self.outside.own || fs::metadata(&folder).map_or(true, |data| data.uid() != self.outside.user) {
                continue;
            }
            for file in fs::read_dir(folder.join("fd")).into_iter().flatten().flatten() {
                if let Ok(target) = fs::read_link(file.path()) {
                    see(pid, &file.path(), &target);
                }
            }
        }
    }

    /// 陈旧时重新查看
    fn refresh(&self, files: &mut Files, now: Instant, wanted: bool) {
        if !wanted && files.at.is_some_and(|at| now.duration_since(at) < FILES_LAST) {
            return;
        }
        let mut found = Files { at: Some(now), unknown: if wanted { std::mem::take(&mut files.unknown) } else { HashSet::new() }, ..Files::default() };
        self.each_file(|pid, file, target| {
            let target = target.as_os_str().as_bytes();
            if let Some(inode) = target.strip_prefix(b"socket:[").and_then(|rest| std::str::from_utf8(rest.strip_suffix(b"]")?).ok()?.parse().ok()) {
                let owners = found.sockets.entry(inode).or_default();
                if owners.last() != Some(&pid) {
                    owners.push(pid);
                }
            } else if target.starts_with(b"/dev/dri/") {
                match found.cards.last_mut() {
                    Some((last, files)) if *last == pid => files.push(file.to_path_buf()),
                    _ => found.cards.push((pid, vec![file.to_path_buf()])),
                }
            } else if target.strip_prefix(b"/dev/nvidia").is_some_and(|rest| rest.first().is_some_and(u8::is_ascii_digit)) {
                found.nvidia.insert(pid);
            }
        });
        // 同一客户由多个进程共用时，计入最先建立的一个
        found.cards.sort_by_key(|(pid, _)| *pid);
        *files = found;
    }

    /// 各套接字的持有者。其中有没有见过的，立即重新查看
    fn owners(&self, inodes: &HashSet<u64>) -> HashSet<u32> {
        if inodes.is_empty() {
            return HashSet::new();
        }
        let (now, mut files) = (Instant::now(), self.files.lock().unwrap());
        let fresh = inodes.iter().any(|inode| !files.sockets.contains_key(inode) && !files.unknown.contains(inode));
        self.refresh(&mut files, now, fresh);
        let missing: Vec<u64> = inodes.iter().filter(|inode| !files.sockets.contains_key(inode)).copied().collect();
        files.unknown.extend(missing);
        inodes.iter().filter_map(|inode| files.sockets.get(inode)).flatten().copied().collect()
    }

    /// 正在监听的套接字；无法读取时为 `None`
    fn listeners(&self) -> Option<HashSet<u64>> {
        // 没有开启 IPv6 时没有 tcp6
        let texts = [Some(fs::read_to_string(self.root.join("net/tcp")).ok()?), fs::read_to_string(self.root.join("net/tcp6")).ok()];
        Some(texts.iter().flatten().flat_map(|text| parse::listeners(text)).filter(|(user, _)| *user == self.outside.user).map(|(_, inode)| inode).collect())
    }
}

impl Processes for Proc {
    fn list(&self) -> Vec<ProcessInfo> {
        struct Seen {
            pid: u32,
            stat: parse::Stat,
            /// 不是本用户的只用来判断上级
            memory: Option<u64>,
            written: Option<u64>,
        }
        let mut origins = self.origins.lock().unwrap();
        let (mut buffer, mut seen, mut alive) = (Vec::new(), Vec::new(), HashSet::new());
        for (pid, folder) in self.pids() {
            let Ok(owner) = fs::metadata(&folder).map(|data| data.uid()) else { continue };
            // 本用户的进程不允许他人查看时，其文件夹属于 root，因此这两种都要读
            if pid == self.outside.own || owner != self.outside.user && owner != 0 {
                continue;
            }
            let Some(stat) = load(&folder.join("stat"), &mut buffer).ok().and_then(|length| parse::stat(&buffer[..length])) else { continue };
            if stat.kernel || matches!(stat.state, b'Z' | b'X' | b'x') {
                continue;
            }
            let key = ProcessKey { pid, started: stat.started };
            let (mut memory, mut written) = (None, None);
            if !origins.foreign.contains(&key) {
                let Some(status) = load(&folder.join("status"), &mut buffer).ok().and_then(|length| parse::status(&buffer[..length])) else { continue };
                if status.user == self.outside.user {
                    memory = Some(status.memory);
                    written = load(&folder.join("io"), &mut buffer).ok().and_then(|length| parse::written(&buffer[..length]));
                } else {
                    origins.foreign.insert(key);
                }
            }
            alive.insert(key);
            seen.push(Seen { pid, stat, memory, written });
        }
        origins.foreign.retain(|key| alive.contains(key));
        origins.parents.retain(|key, _| alive.contains(key));

        let index: HashMap<u32, usize> = seen.iter().enumerate().map(|(at, one)| (one.pid, at)).collect();
        // 接管孤儿的进程：用户级的 systemd 直接在 1 号之下
        let adopts = |pid: u32| pid <= 1 || index.get(&pid).is_some_and(|at| seen[*at].stat.name == "systemd" && seen[*at].stat.parent <= 1);
        let boot = self.boot();
        let mut list = Vec::with_capacity(seen.len());
        for Seen { pid, stat, memory, written } in &seen {
            let Some(memory) = *memory else { continue };
            let key = ProcessKey { pid: *pid, started: stat.started };
            // 其他程序也可以接管孤儿（subreaper），内核不写明是谁。子进程生来与上级同属一个进程会话，除非自成一个：
            // 不是自成一个而又与上级不同的，上级必已换过。另以首次见到时的上级比较
            let moved = stat.session != *pid as i32 && index.get(&stat.parent).is_some_and(|at| seen[*at].stat.session != stat.session);
            let (first, orphaned) = origins.parents.entry(key).or_insert((stat.parent, false));
            *orphaned |= adopts(stat.parent) || moved || *first != stat.parent;
            list.push(ProcessInfo {
                key,
                parent: Some(stat.parent).filter(|parent| *parent > 0),
                group: Some(stat.session),
                name: if stat.cut { self.full_name(*pid, stat.name.clone()) } else { stat.name.clone() },
                started_at: boot + (stat.started * 1000 / parse::TICKS) as Millis,
                cpu: stat.own * (1_000_000_000 / parse::TICKS),
                cpu_total: stat.total * (1_000_000_000 / parse::TICKS),
                memory,
                committed: memory,
                paused: stat.state == b'T',
                written: *written,
                orphaned: *orphaned,
            });
        }
        list
    }

    fn arguments(&self, key: ProcessKey) -> Read<Vec<String>> {
        self.read(key, |folder| Ok(Some(parse::arguments(&fs::read(folder.join("cmdline"))?)).filter(|arguments| !arguments.is_empty())))
    }

    fn environment(&self, key: ProcessKey, names: &[&str]) -> Read<HashMap<String, String>> {
        self.read(key, |folder| Ok(Some(parse::environment(&fs::read(folder.join("environ"))?, names))))
    }

    fn folder(&self, key: ProcessKey) -> Read<PathBuf> {
        self.read(key, |folder| Ok(Some(undeleted(fs::read_link(folder.join("cwd"))?).0)))
    }

    /// 程序更新后，原来的文件已被替换；仍在运行的给出原来的路径
    fn executable(&self, key: ProcessKey) -> Read<PathBuf> {
        self.read(key, |folder| Ok(Some(undeleted(fs::read_link(folder.join("exe"))?).0)))
    }

    fn application(&self, key: ProcessKey) -> Read<String> {
        self.read(key, |folder| Ok(parse::application(&fs::read_to_string(folder.join("cgroup"))?)))
    }

    fn writable(&self, key: ProcessKey) -> Read<Vec<PathBuf>> {
        self.read(key, |folder| {
            let mut found = Vec::new();
            for file in fs::read_dir(folder.join("fd"))?.flatten() {
                let Ok(target) = fs::read_link(file.path()) else { continue };
                let target = undeleted(target);
                // 其余为套接字、管道等
                if target.1 || !target.0.is_absolute() || target.0.starts_with("/dev") || found.contains(&target.0) {
                    continue;
                }
                let writable = fs::read_to_string(folder.join("fdinfo").join(file.file_name())).is_ok_and(|text| parse::writable(&text));
                if writable && fs::metadata(file.path()).is_ok_and(|data| data.is_file()) {
                    found.push(target.0);
                }
            }
            Ok(Some(found))
        })
    }

    /// 多数由 `/proc/locks` 直接得知；其中没有的再逐个查看各进程打开的文件，同一文件至多每十秒一次
    fn holders(&self, files: &[PathBuf]) -> HashMap<PathBuf, Vec<ProcessKey>> {
        let (now, mut held) = (Instant::now(), self.held.lock().unwrap());
        held.retain(|_, (at, _)| now.duration_since(*at) < 6 * FILES_LAST);
        // 内核记录的路径不含符号链接
        let wanted: Vec<(&PathBuf, PathBuf, u64)> = files.iter().filter_map(|file| Some((file, fs::canonicalize(file).ok()?, fs::metadata(file).ok()?.ino()))).collect();
        let locks = if wanted.is_empty() { vec![] } else { parse::locks(&fs::read_to_string(self.root.join("locks")).unwrap_or_default()) };
        let key = |pid: u32| self.find(pid).map(|stat| ProcessKey { pid, started: stat.started });
        let (mut result, mut rest) = (HashMap::new(), Vec::new());
        for (file, real, inode) in wanted {
            // 编号在不同的文件系统之间可能相同，因此再核对该进程是否打开着它
            let opens = |pid: u32| fs::read_dir(self.folder_of(pid).join("fd")).into_iter().flatten().flatten().any(|open| fs::read_link(open.path()).is_ok_and(|target| target == real));
            let mut owners: Vec<u32> = locks.iter().filter(|(locked, _)| *locked == inode).filter_map(|(_, owner)| u32::try_from(*owner).ok()).filter(|pid| *pid > 0 && opens(*pid)).collect();
            owners.sort_unstable();
            owners.dedup();
            let keys: Vec<ProcessKey> = owners.into_iter().filter_map(key).collect();
            if !keys.is_empty() {
                result.insert(file.clone(), keys);
                continue;
            }
            match held.get(file) {
                Some((at, known)) if now.duration_since(*at) < FILES_LAST => {
                    let known: Vec<ProcessKey> = known.iter().copied().filter(|key| self.matches(*key)).collect();
                    if !known.is_empty() {
                        result.insert(file.clone(), known);
                    }
                }
                _ => rest.push((file, real)),
            }
        }
        if !rest.is_empty() {
            let mut found: HashMap<&PathBuf, Vec<u32>> = HashMap::new();
            self.each_file(|pid, _, target| {
                for (file, _) in rest.iter().filter(|(_, real)| real == target) {
                    let owners = found.entry(file).or_default();
                    if owners.last() != Some(&pid) {
                        owners.push(pid);
                    }
                }
            });
            for (file, _) in &rest {
                let keys: Vec<ProcessKey> = found.remove(file).unwrap_or_default().into_iter().filter_map(key).collect();
                if !keys.is_empty() {
                    result.insert((*file).clone(), keys.clone());
                }
                held.insert((*file).clone(), (now, keys));
            }
        }
        result
    }

    fn listening(&self) -> Option<HashSet<u32>> {
        Some(self.owners(&self.listeners()?))
    }

    fn windowed(&self) -> Option<HashSet<u32>> {
        Some(self.owners(&(self.outside.displays)()?))
    }

    fn gpu(&self) -> Option<HashMap<u32, f64>> {
        let now = Instant::now();
        let mut files = self.files.lock().unwrap();
        self.refresh(&mut files, now, false);
        let mut readings = gpu::Readings::default();
        for (pid, cards) in &files.cards {
            for file in cards {
                // fd/7 → fdinfo/7
                let info = file.parent().and_then(Path::parent).zip(file.file_name()).map(|(folder, name)| folder.join("fdinfo").join(name));
                if let Some(client) = info.and_then(|info| fs::read_to_string(info).ok()).as_deref().and_then(gpu::client) {
                    readings.add(*pid, client);
                }
            }
        }
        let users = files.nvidia.clone();
        drop(files);

        let mut engines = self.engines.lock().unwrap();
        let counted = !readings.is_empty() || *engines.counted.get_or_insert_with(|| (self.outside.counters)());
        if counted {
            engines.counted = Some(true);
        }
        let nvidia = self.outside.nvidia.as_ref().filter(|nvidia| nvidia.present()).and_then(|nvidia| nvidia.usage(&users));
        if !counted && nvidia.is_none() {
            return None;
        }
        let mut result = match &engines.last {
            Some((at, last)) => readings.since(last, now.duration_since(*at)),
            None => HashMap::new(),
        };
        engines.last = Some((now, readings));
        for (pid, percent) in nvidia.unwrap_or_default() {
            let busiest = result.entry(pid).or_insert(0.0);
            *busiest = busiest.max(percent);
        }
        Some(result)
    }

    fn matches_record(&self, key: ProcessKey, start: Option<&str>, domain: Option<&str>) -> Option<bool> {
        if domain.is_some_and(|domain| self.outside.domain.as_deref() != Some(domain)) {
            return Some(false);
        }
        start.map(|start| start.trim() == key.started.to_string())
    }
}
