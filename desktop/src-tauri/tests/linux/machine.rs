//! 以虚构的 `/proc` 核对由多处文字合成的结果：归属所需的上级、进程号重用、权限、打开的文件与监听的端口。

use super::contract::ProcessKey;
use super::linux::proc::{Nvidia, Outside, Proc};
use super::sys::{Processes, Read};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

/// 每次为一个空的临时文件夹
pub fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("sessions-helper-linux-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    // macOS 的临时文件夹本身是符号链接
    fs::canonicalize(folder).unwrap()
}

struct Fake {
    root: PathBuf,
    user: u32,
}

/// 省略的各项
struct Info<'a> {
    parent: u32,
    session: u32,
    state: char,
    started: u64,
    /// 与本用户相差多少
    other: u32,
    flags: u32,
    name: &'a str,
}

impl Default for Info<'_> {
    fn default() -> Self {
        Info { parent: 1, session: 0, state: 'S', started: 0, other: 0, flags: 0x400000, name: "node" }
    }
}

impl Fake {
    fn new(name: &str) -> Self {
        let root = folder(name);
        let user = fs::metadata(&root).unwrap().uid();
        fs::create_dir_all(root.join("net")).unwrap();
        fs::write(root.join("net/tcp"), "  sl  local_address rem_address   st\n").unwrap();
        fs::write(root.join("locks"), "").unwrap();
        fs::write(root.join("self"), "").unwrap();
        Fake { root, user }
    }

    fn outside(&self) -> Outside {
        Outside { user: self.user, own: 999, boot: Box::new(|| 1_000_000), domain: Some("linux:abc:pid:[4026531836]".into()), counters: Box::new(|| false), displays: Box::new(|| None), nvidia: None }
    }

    fn proc(&self) -> Proc {
        Proc::new(self.root.clone(), self.outside())
    }

    fn put(&self, pid: u32, info: Info<'_>) -> ProcessKey {
        let folder = self.root.join(pid.to_string());
        fs::create_dir_all(folder.join("fd")).unwrap();
        fs::create_dir_all(folder.join("fdinfo")).unwrap();
        let Info { parent, session, state, started, other, flags, name } = info;
        let (session, started) = (if session == 0 { pid } else { session }, if started == 0 { u64::from(pid) * 100 } else { started });
        fs::write(folder.join("stat"), format!("{pid} ({name}) {state} {parent} {session} {session} 0 -1 {flags} 0 0 0 0 100 50 20 5 20 0 4 0 {started} 0 0 0")).unwrap();
        let user = self.user + other;
        fs::write(folder.join("status"), format!("Name:\t{name}\nUid:\t{user}\t{user}\t{user}\t{user}\nVmRSS:\t  3000 kB\nRssAnon:\t  2048 kB\nVmSwap:\t  1024 kB\n")).unwrap();
        fs::write(folder.join("io"), format!("rchar: 90\nwchar: {pid}00\nsyscr: 1\nsyscw: 2\nread_bytes: 0\nwrite_bytes: 4096\ncancelled_write_bytes: 0\n")).unwrap();
        fs::write(folder.join("cmdline"), format!("/usr/bin/{name}\0")).unwrap();
        ProcessKey { pid, started }
    }

    fn open(&self, pid: u32, number: u32, target: impl AsRef<Path>, info: &str) {
        let folder = self.root.join(pid.to_string());
        symlink(target, folder.join("fd").join(number.to_string())).unwrap();
        fs::write(folder.join("fdinfo").join(number.to_string()), info).unwrap();
    }
}

#[test]
fn listing() {
    let fake = Fake::new("listing");
    let proc = fake.proc();
    fake.put(1, Info { parent: 0, other: 7, name: "systemd", ..Info::default() });
    fake.put(20, Info { name: "systemd", ..Info::default() });
    let claude = fake.put(100, Info { parent: 90, session: 90, name: "claude", ..Info::default() });
    fake.put(90, Info { parent: 20, name: "bash", ..Info::default() });
    fake.put(110, Info { parent: 100, state: 'T', ..Info::default() });
    fake.put(111, Info { parent: 110, session: 110, state: 't', ..Info::default() });
    // 上级已退出，由其他程序（而非 systemd）接管
    fake.put(120, Info { parent: 90, session: 777, ..Info::default() });
    fake.put(130, Info { state: 'Z', ..Info::default() });
    fake.put(140, Info { parent: 2, flags: 0x208040, ..Info::default() });
    fake.put(150, Info { other: 1, ..Info::default() });
    fake.put(999, Info::default());
    let list = |proc: &Proc| proc.list().into_iter().map(|info| (info.key.pid, info)).collect::<HashMap<_, _>>();
    let found = list(&proc);
    // 不含其他用户的、僵尸、内核线程与自身
    assert_eq!(found.keys().copied().collect::<HashSet<_>>(), HashSet::from([20, 90, 100, 110, 111, 120]));
    let one = &found[&100];
    assert_eq!((one.key, one.parent, one.group, one.name.as_str()), (claude, Some(90), Some(90), "claude"));
    // 滴答数换算为毫秒与纳秒；内存含已换出的
    assert_eq!((one.started_at, one.cpu, one.cpu_total), (1_000_000 + 100_000, 1_500_000_000, 1_750_000_000));
    assert_eq!((one.memory, one.committed), (3072 << 10, 3072 << 10));
    assert_eq!((one.written, one.paused, found[&110].paused, found[&111].paused), (Some(10000), false, true, false));
    let orphans = |found: &HashMap<u32, super::sys::ProcessInfo>| found.values().filter(|info| info.orphaned).map(|info| info.key.pid).collect::<HashSet<_>>();
    assert_eq!(orphans(&found), HashSet::from([20, 90, 120]));

    // 命令的外层退出：110 改由 90 接管，自成一个会话，只能由先前的上级得知；此后一直视为脱离
    fake.put(110, Info { parent: 90, state: 'S', ..Info::default() });
    assert_eq!(orphans(&list(&proc)), HashSet::from([20, 90, 110, 120]));
    // 另一次启动后才见到的，无从得知
    assert_eq!(orphans(&list(&fake.proc())), HashSet::from([20, 90, 120]));
    // 进程号重用后重新判断
    fake.put(110, Info { parent: 90, started: 5, ..Info::default() });
    assert_eq!(orphans(&list(&proc)), HashSet::from([20, 90, 120]));
    // 原属其他用户的进程号，改由本用户使用
    fake.put(150, Info { parent: 90, started: 6, ..Info::default() });
    assert!(list(&proc).contains_key(&150));
}

#[test]
fn long_names_and_boot_time() {
    let fake = Fake::new("names");
    let now = Arc::new(AtomicI64::new(5000));
    let clock = now.clone();
    let proc = Proc::new(fake.root.clone(), Outside { boot: Box::new(move || clock.load(Ordering::Relaxed)), ..fake.outside() });
    let first = |proc: &Proc| proc.list().into_iter().next().unwrap();
    fake.put(100, Info { name: "a-very-long-pro", started: 1, ..Info::default() });
    fs::write(fake.root.join("100/cmdline"), "/opt/bin/a-very-long-program-name\0--x\0").unwrap();
    assert_eq!((first(&proc).name.as_str(), first(&proc).started_at), ("a-very-long-program-name", 5010));
    symlink("/opt/a-very-long-program (deleted)", fake.root.join("100/exe")).unwrap();
    assert_eq!(first(&proc).name, "a-very-long-program");
    // 改写过自己名称的，以改写后的为准
    fake.put(100, Info { name: "exactly-fifteen", started: 1, ..Info::default() });
    fs::write(fake.root.join("100/cmdline"), "node\0").unwrap();
    assert_eq!(first(&proc).name, "exactly-fifteen");
    // 对时引起的微小变动不使启动时间跳动；用户改动时间后随之改变
    now.store(5120, Ordering::Relaxed);
    assert_eq!(first(&proc).started_at, 5010);
    now.store(9000, Ordering::Relaxed);
    assert_eq!(first(&proc).started_at, 9010);
}

#[test]
fn details() {
    let fake = Fake::new("details");
    let proc = fake.proc();
    let key = fake.put(100, Info { name: "claude", ..Info::default() });
    let gone = ProcessKey { started: 1, ..key };
    let folder = fake.root.join("100");
    fs::write(folder.join("environ"), "A=1\0CLAUDE_PID=7\0").unwrap();
    fs::write(folder.join("cgroup"), "0::/user.slice/app-foot-1.scope\n").unwrap();
    symlink("/home/a/project", folder.join("cwd")).unwrap();
    symlink("/opt/claude/2.1.0/claude (deleted)", folder.join("exe")).unwrap();
    assert_eq!(proc.arguments(key), Read::Value(vec!["/usr/bin/claude".into()]));
    assert_eq!(proc.environment(key, &["CLAUDE_PID"]), Read::Value(HashMap::from([("CLAUDE_PID".into(), "7".into())])));
    assert_eq!((proc.folder(key), proc.executable(key)), (Read::Value("/home/a/project".into()), Read::Value("/opt/claude/2.1.0/claude".into())));
    assert_eq!(proc.application(key), Read::Value("app-foot-1.scope".into()));
    // 进程号已重新使用，或进程已退出
    assert_eq!((proc.arguments(gone), proc.environment(gone, &[]), proc.folder(gone), proc.writable(gone)), (Read::Missing, Read::Missing, Read::Missing, Read::Missing));
    assert_eq!(proc.arguments(ProcessKey { pid: 5, started: 5 }), Read::Missing);
    // 以 root 运行时不受权限限制
    if fake.user != 0 {
        fs::set_permissions(folder.join("environ"), fs::Permissions::from_mode(0o0)).unwrap();
        fs::set_permissions(folder.join("fd"), fs::Permissions::from_mode(0o0)).unwrap();
        assert_eq!((proc.environment(key, &[]), proc.writable(key), proc.environment(gone, &[])), (Read::Denied, Read::Denied, Read::Missing));
        fs::set_permissions(folder.join("fd"), fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(proc.matches(key) && !proc.matches(gone) && !proc.matches(ProcessKey { pid: 999, started: 99900 }));

    let start = key.started.to_string();
    let domain = "linux:abc:pid:[4026531836]";
    assert_eq!(proc.matches_record(key, Some(&start), Some(domain)), Some(true));
    assert_eq!(proc.matches_record(key, Some(&start), None), Some(true));
    assert_eq!(proc.matches_record(key, Some("12"), Some(domain)), Some(false));
    assert_eq!(proc.matches_record(key, Some(&start), Some("linux:abc:pid:[4026532999]")), Some(false));
    assert_eq!((proc.matches_record(key, None, Some(domain)), proc.matches_record(key, None, None)), (None, None));
}

#[test]
fn open_files() {
    let fake = Fake::new("files");
    let proc = fake.proc();
    let (one, two) = (fake.put(100, Info::default()), fake.put(200, Info::default()));
    fake.put(300, Info::default());
    let file = |name: &str| {
        let path = fake.root.join(name);
        fs::write(&path, "x").unwrap();
        path
    };
    let (log, read, gone, locked) = (file("log.jsonl"), file("read"), file("gone"), file("a.lock"));
    fake.open(100, 0, "/dev/null", "flags:\t0100002\n");
    fake.open(100, 1, &log, "pos:\t0\nflags:\t0102001\n");
    fake.open(100, 2, &log, "pos:\t0\nflags:\t0102001\n");
    fake.open(100, 3, &read, "pos:\t0\nflags:\t0100000\n");
    fake.open(100, 4, format!("{} (deleted)", gone.display()), "pos:\t0\nflags:\t0102002\n");
    fake.open(100, 5, "socket:[77]", "flags:\t02\n");
    fake.open(100, 6, &fake.root, "flags:\t0200002\n");
    fake.open(100, 7, "pipe:[5]", "flags:\t01\n");
    assert_eq!(proc.writable(one), Read::Value(vec![log.clone()]));

    // 有锁的由 /proc/locks 得知，并核对确实打开着；没有锁而打开着的逐个查看
    let link = fake.root.join("link.lock");
    symlink(&locked, &link).unwrap();
    fake.open(200, 3, &locked, "flags:\t0100002\n");
    fake.open(300, 3, &log, "flags:\t0100000\n");
    let inode = fs::metadata(&locked).unwrap().ino();
    fs::write(fake.root.join("locks"), format!("1: FLOCK  ADVISORY  WRITE 200 00:2d:{inode} 0 EOF\n2: FLOCK  ADVISORY  WRITE 300 00:2e:{inode} 0 EOF\n")).unwrap();
    let three = ProcessKey { pid: 300, started: 30000 };
    let missing = fake.root.join("missing.lock");
    let found = proc.holders(&[link.clone(), log.clone(), read.clone(), missing.clone()]);
    assert_eq!(found.get(&link), Some(&vec![two]));
    let mut owners = found[&log].clone();
    owners.sort();
    assert_eq!((owners, found.get(&read), found.get(&missing), found.len()), (vec![one, three], Some(&vec![one]), None, 3));
    // 退出后不再列出，即使沿用着先前的结果
    fs::remove_dir_all(fake.root.join("300")).unwrap();
    assert_eq!(proc.holders(std::slice::from_ref(&log)).get(&log), Some(&vec![one]));
    fs::remove_dir_all(fake.root.join("200")).unwrap();
    assert!(proc.holders(&[link]).is_empty());
}

#[test]
fn ports() {
    let fake = Fake::new("ports");
    let proc = fake.proc();
    fake.put(100, Info::default());
    fake.put(200, Info::default());
    fake.open(100, 3, "socket:[7712034]", "flags:\t02\n");
    fake.open(200, 3, "socket:[7712099]", "flags:\t02\n");
    let table = |rows: &[(&str, u32, u64)]| {
        let rows = rows.iter().enumerate().map(|(at, (state, other, inode))| format!("   {at}: 0100007F:1F90 00000000:0000 {state} 00000000:00000000 00:00000000 00000000  {}        0 {inode} 1 0000 100 0 0 10 0\n", fake.user + other));
        format!("  sl  local_address rem_address   st\n{}", rows.collect::<String>())
    };
    assert_eq!(proc.listening(), Some(HashSet::new()));
    // 已连接的、其他用户的不算；找不到持有者的略过
    fs::write(fake.root.join("net/tcp"), table(&[("0A", 0, 7712034), ("01", 0, 7712099), ("0A", 1, 21433), ("0A", 0, 5)])).unwrap();
    assert_eq!(proc.listening(), Some(HashSet::from([100])));
    // 新开始监听的立即得知，不受沿用的时间限制
    fs::write(fake.root.join("net/tcp6"), table(&[("0A", 0, 7712099)])).unwrap();
    assert_eq!(proc.listening(), Some(HashSet::from([100, 200])));
    fake.open(100, 4, "socket:[8000000]", "flags:\t02\n");
    fs::write(fake.root.join("net/tcp"), table(&[("0A", 0, 8000000)])).unwrap();
    assert_eq!(proc.listening(), Some(HashSet::from([100, 200])));
    fs::remove_file(fake.root.join("net/tcp6")).unwrap();
    assert_eq!(proc.listening(), Some(HashSet::from([100])));
    // 无法得知时为 None，由调用方一律视为正在监听
    fs::remove_file(fake.root.join("net/tcp")).unwrap();
    assert_eq!(proc.listening(), None);
}

/// 与显示服务相连的进程；与监听的端口共用一份打开的文件，互不影响
#[test]
fn windows() {
    let fake = Fake::new("windows");
    fake.put(100, Info::default());
    fake.put(200, Info::default());
    fake.open(100, 3, "socket:[71]", "flags:\t02\n");
    fake.open(200, 3, "socket:[72]", "flags:\t02\n");
    let clients = Arc::new(Mutex::new(Some(HashSet::new())));
    let given = clients.clone();
    let proc = Proc::new(fake.root.clone(), Outside { displays: Box::new(move || given.lock().unwrap().clone()), ..fake.outside() });
    assert_eq!(proc.windowed(), Some(HashSet::new()));
    // 71 为 100 所持；5 找不到持有者
    *clients.lock().unwrap() = Some(HashSet::from([71, 5]));
    assert_eq!((proc.windowed(), proc.listening()), (Some(HashSet::from([100])), Some(HashSet::new())));
    fake.open(200, 4, "socket:[73]", "flags:\t02\n");
    *clients.lock().unwrap() = Some(HashSet::from([71, 73]));
    assert_eq!(proc.windowed(), Some(HashSet::from([100, 200])), "新打开的立即得知");
    *clients.lock().unwrap() = None;
    assert_eq!(proc.windowed(), None);
}

/// 每次给出固定的占用，并记下问过的进程
struct Card(Arc<AtomicBool>, Arc<Mutex<Vec<HashSet<u32>>>>);

impl Nvidia for Card {
    fn present(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
    fn usage(&self, users: &HashSet<u32>) -> Option<HashMap<u32, f64>> {
        self.1.lock().unwrap().push(users.clone());
        Some(users.iter().map(|pid| (*pid, 40.0)).collect())
    }
}

#[test]
fn gpus() {
    let fake = Fake::new("gpus");
    fake.put(100, Info::default());
    // 没有显卡，或驱动不写占用
    assert_eq!(fake.proc().gpu(), None);
    let supported = Proc::new(fake.root.clone(), Outside { counters: Box::new(|| true), ..fake.outside() });
    assert_eq!((supported.gpu(), supported.gpu()), (Some(HashMap::new()), Some(HashMap::new())));

    let text = include_str!("data/amdgpu");
    fake.open(100, 8, "/dev/dri/renderD128", text);
    fake.put(200, Info::default());
    fake.open(200, 4, "/dev/nvidia0", "flags:\t02\n");
    fake.open(200, 5, "/dev/nvidiactl", "flags:\t02\n");
    let (present, asked) = (Arc::new(AtomicBool::new(false)), Arc::<Mutex<Vec<_>>>::default());
    let proc = Proc::new(fake.root.clone(), Outside { nvidia: Some(Box::new(Card(present.clone(), asked.clone()))), ..fake.outside() });
    assert_eq!(proc.gpu(), Some(HashMap::new()));
    fs::write(fake.root.join("100/fdinfo/8"), text.replace("50215412398", "99915412398")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    // 间隔极短而用量很大，至多为 100
    assert_eq!(proc.gpu(), Some(HashMap::from([(100, 100.0)])));
    assert!(asked.lock().unwrap().is_empty());
    present.store(true, Ordering::Relaxed);
    assert_eq!(proc.gpu(), Some(HashMap::from([(100, 0.0), (200, 40.0)])));
    assert_eq!(*asked.lock().unwrap(), [HashSet::from([200])]);
}
