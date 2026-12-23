//! 更新时的守护进程（`--after-update`）：原来的应用退出之后，使应用重新运行；新版本没有起来的，换回原来的版本。
//!
//! 它是更新之前复制出的一份原来的程序，放在数据文件夹的 `update/` 中，因此安装程序可以替换原处的文件。应用是否在运行以数据文件夹的使用权判断；
//! 新版本运行片刻后清除记录中的 `pending`，据此确认。

use super::package::{self, Kind};
use super::record::{Pending, Problem, Record};
use crate::shell::instance;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime};

pub const COMMAND: &str = "--after-update";
/// 守护进程另用临时文件夹时，以此告知原来的 `TMPDIR`；没有写明的为空
const TEMPORARY: &str = "SESSIONS_HELPER_TMPDIR";
/// 启动应用时以此告知安装后的程序。以留下的一份运行的，凭它得知是否已重新安装
const INSTALLED: &str = "SESSIONS_HELPER_INSTALLED";

/// 应用启动后多久没有开始运行，即算作没有起来
const PATIENCE: Duration = Duration::from_secs(60);
/// 开始运行之后多久没有确认，即算作停在了途中。宜宽：更新后首次启动可能要整理数据库
const STUCK: Duration = Duration::from_secs(300);
/// 安装程序结束之后多久仍没有新版本在运行，即算作没有装上
const GRACE: Duration = Duration::from_secs(5);
const STEP: Duration = Duration::from_millis(300);

#[derive(Clone, Debug)]
pub struct Guard {
    data: PathBuf,
    /// 原来的程序的副本
    previous: PathBuf,
    /// 安装后的程序
    program: PathBuf,
    /// 等候安装程序启动新版本的时限
    wait: Duration,
    /// 启动应用时的参数
    pub(super) arguments: Vec<String>,
    patience: Duration,
    stuck: Duration,
    grace: Duration,
    step: Duration,
    /// 见 [`installing`]，测试时代替
    installing: fn(&Path) -> bool,
}

/// 等候的结果
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    /// 应用已确认能够运行
    Settled,
    /// 没有在运行
    Absent,
    /// 在运行，却一直没有确认
    Stuck,
}

/// 更新所用的文件夹：安装包与原来的程序。只有本用户可以进入
pub fn folder(data: &Path) -> std::io::Result<PathBuf> {
    let folder = data.join("update");
    #[allow(unused_mut)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(&folder)?;
    Ok(folder)
}

fn previous(data: &Path) -> PathBuf {
    data.join("update").join(if cfg!(windows) { "previous.exe" } else { "previous" })
}

/// 本进程是否以留下的一份运行：没有能换回原处，由守护进程启动。此时不可删去它，也不可由它更新
pub fn aside(data: &Path, program: Option<PathBuf>) -> bool {
    let whole = |path: PathBuf| fs::canonicalize(path).ok();
    program.and_then(whole).is_some_and(|program| Some(program) == whole(previous(data)))
}

/// 程序文件的标记，重新安装之后随之改变。大小与修改时间取自安装包，重新安装同一版本时不变，因此 Linux 上另看 ctime
pub type Mark = (u64, Option<SystemTime>, i64);

pub fn mark(program: &Path) -> Option<Mark> {
    let about = fs::metadata(program).ok()?;
    #[cfg(unix)]
    let changed = std::os::unix::fs::MetadataExt::ctime(&about);
    #[cfg(not(unix))]
    let changed = 0;
    Some((about.len(), about.modified().ok(), changed))
}

/// 以留下的一份运行时，安装后的程序与它此刻的标记
pub fn installed() -> Option<(PathBuf, Option<Mark>)> {
    let program = PathBuf::from(std::env::var_os(INSTALLED)?);
    let mark = mark(&program);
    Some((program, mark))
}

/// 安装程序，或它所启动的新版本，是否正在运行。Linux 上没有安装程序
fn installing(program: &Path) -> bool {
    #[cfg(windows)]
    return crate::sys::windows::processes::installing(program);
    #[cfg(not(windows))]
    {
        let _ = program;
        false
    }
}

/// 留下的手机页面
pub fn kept_pages(data: &Path) -> PathBuf {
    data.join("update").join("phone")
}

/// 随附的手机页面。Windows 上在程序旁边，安装时一并替换
fn pages(program: &Path) -> PathBuf {
    program.with_file_name("phone")
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// 留下原来的程序，连同手机页面（AppImage 的在其自身之中）。此后可以替换原处的文件
pub fn prepare(data: &Path, program: &Path, phone: &Path, kind: Kind, wait: Duration, arguments: Vec<String>) -> Result<Guard, Problem> {
    // 文件系统不支持加锁时，无从得知应用是否在运行
    if !instance::held(data) {
        return Err(Problem::Place);
    }
    let previous = previous(data);
    let copied = folder(data).and_then(|_| {
        let _ = fs::remove_file(&previous);
        fs::copy(program, &previous)?;
        // Windows 上须可写才能落盘
        File::options().read(true).write(cfg!(windows)).open(&previous)?.sync_all()?;
        if kind == Kind::AppImage { Ok(()) } else { copy_all(phone, &kept_pages(data)) }
    });
    copied.map_err(|error| {
        log::warn!("update: {error}");
        Problem::Disk
    })?;
    Ok(Guard::new(data, program, wait, arguments))
}

/// 删去原来的程序；whole 为连同已下载的安装包。守护进程仍在运行时，Windows 上删不掉，稍后再试
pub fn discard(data: &Path, whole: bool) {
    let _ = fs::remove_file(previous(data));
    let _ = fs::remove_dir_all(if whole { data.join("update") } else { kept_pages(data) });
}

/// 由应用自己启动的命令：数据文件夹、安装后的程序、等候安装程序的秒数，其余为启动应用时的参数
pub fn run(given: &[String]) -> i32 {
    let [data, program, wait, arguments @ ..] = given else { return 2 };
    let wait = Duration::from_secs(wait.parse().unwrap_or(0));
    i32::from(!Guard::new(Path::new(data), Path::new(program), wait, arguments.into()).attend())
}

impl Guard {
    /// 以已经留下的一份守护
    pub fn new(data: &Path, program: &Path, wait: Duration, arguments: Vec<String>) -> Self {
        Guard { data: data.into(), previous: previous(data), program: program.into(), wait, arguments, patience: PATIENCE, stuck: STUCK, grace: GRACE, step: STEP, installing }
    }

    /// 启动守护进程。须在记下 `pending` 之后
    pub fn start(&self) -> Result<(), Problem> {
        let mut command = Command::new(&self.previous);
        command.arg(COMMAND).arg(&self.data).arg(&self.program).arg(self.wait.as_secs().to_string()).args(&self.arguments);
        // 没有 FUSE 时 AppImage 先解开再运行，位置由其内容决定，退出时删去。守护进程与原来的应用内容相同，因此解开到另一处，以免被先退出的一方删去
        if std::env::var("APPDIR").is_ok_and(|folder| folder.contains("/appimage_extracted_")) {
            command.env("APPIMAGE_EXTRACT_AND_RUN", "1").env(TEMPORARY, std::env::var_os("TMPDIR").unwrap_or_default()).env("TMPDIR", self.data.join("update"));
        }
        launch(command).map(drop).ok_or(Problem::Place)
    }

    /// 读不到记录时视为尚未确认：可能正在改写
    fn pending(&self) -> Option<Pending> {
        Record::load(&self.data).map_or(Some(Pending { version: String::new(), problem: None }), |record| record.pending)
    }

    /// 等到应用确认能够运行；没有在运行，且已超过时限或 ended 的，以及运行了很久仍未确认的，不再等。
    /// 时长以等候的次数计：电脑休眠的时间不算在内，否则唤醒之后，刚启动的应用随即会被当作停在了途中
    fn settles(&self, limit: Duration, mut ended: impl FnMut() -> bool) -> Outcome {
        let (mut waited, mut running) = (Duration::ZERO, Duration::ZERO);
        while self.pending().is_some() {
            let outcome = if instance::held(&self.data) {
                running += self.step;
                (running > self.stuck).then_some(Outcome::Stuck)
            } else {
                running = Duration::ZERO;
                (ended() || waited >= limit).then_some(Outcome::Absent)
            };
            if let Some(outcome) = outcome {
                // 可能恰在读取记录之后确认，随即退出
                return if self.pending().is_some() { outcome } else { Outcome::Settled };
            }
            std::thread::sleep(self.step);
            waited += self.step;
        }
        Outcome::Settled
    }

    /// 返回应用是否已重新运行
    pub fn attend(&self) -> bool {
        // 原来的进程退出之前不作任何事
        let mut waited = Duration::ZERO;
        while instance::held(&self.data) && self.pending().is_some() {
            if waited > self.stuck * 2 {
                log::error!("原来的应用没有退出，更新没有完成"); // 不译
                return false;
            }
            std::thread::sleep(self.step);
            waited += self.step;
        }
        // Windows 上由安装程序启动新版本。已知没有成功的，以及安装程序已经结束而新版本没有随之启动的（如用户没有授权），不再等
        let mut gone = Duration::ZERO;
        let mut outcome = self.settles(self.wait, || {
            gone = if (self.installing)(&self.program) { Duration::ZERO } else { gone + self.step };
            gone > self.grace || self.pending().is_some_and(|pending| pending.problem.is_some())
        });
        let mut child: Option<Child> = None;
        for attempt in 0..3 {
            match outcome {
                Outcome::Settled => return true,
                // 停在了途中的，再启动一次多半依旧，直接换回
                Outcome::Stuck if attempt < 2 => continue,
                _ => {}
            }
            self.stop(child.take());
            let program = match attempt {
                0 => &self.program,
                // 先前的进程刚退出时，单实例的登记可能尚未撤销，新的进程会因此退出，所以再试一次
                1 => {
                    std::thread::sleep(self.step * 4);
                    &self.program
                }
                _ => self.restore(),
            };
            let mut command = Command::new(program);
            command.args(&self.arguments).env(INSTALLED, &self.program);
            match std::env::var_os(TEMPORARY) {
                Some(folder) if folder.is_empty() => drop(command.env_remove(TEMPORARY).env_remove("TMPDIR")),
                Some(folder) => drop(command.env_remove(TEMPORARY).env("TMPDIR", folder)),
                None => {}
            }
            child = launch(command);
            outcome = self.settles(self.patience, || child.as_mut().is_none_or(|child| !matches!(child.try_wait(), Ok(None))));
        }
        if outcome != Outcome::Settled {
            log::error!("更新之后没有能重新启动"); // 不译
        }
        outcome == Outcome::Settled
    }

    /// 结束没有起来的进程：它可能停在了途中，留着会与随后启动的争用数据文件夹；在 Windows 上，运行中的程序还不能替换
    fn stop(&self, child: Option<Child>) {
        // 由安装程序启动的不是子进程，因此按程序查找
        #[cfg(windows)]
        crate::sys::windows::processes::end(&self.program);
        let Some(mut child) = child else { return };
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        // AppImage 的运行环境与其中的应用可能是两个进程，因此结束整个进程组
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            // SAFETY：没有指针参数。子进程尚未回收，其编号仍属于它；启动时已使它自成一组
            unsafe { kill(-(child.id() as i32), 9) };
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    /// 换回原来的程序，返回此后所用的一份。没有权限替换的（deb、msi），以及磁盘已满等，直接以留下的一份运行，以免没有应用可用
    fn restore(&self) -> &Path {
        let restored = File::open(&self.previous).and_then(|mut file| package::place(&self.program, &mut file, || true)).map(drop);
        match &restored {
            Ok(()) => log::warn!("新版本没有起来，已换回原来的版本"), // 不译
            Err(error) => log::error!("新版本没有起来，也不能换回原来的版本：{error}"), // 不译
        }
        let (kept, pages) = (kept_pages(&self.data), pages(&self.program));
        if restored.is_ok() && kept.is_dir() && pages.is_dir() {
            if let Err(error) = copy_all(&kept, &pages) {
                log::error!("update: {error}");
            }
        }
        if let Some(mut record) = Record::load(&self.data) {
            if let Some(pending) = &mut record.pending {
                pending.problem = if restored.is_ok() { pending.problem.or(Some(Problem::Launch)) } else { Some(Problem::Stranded) };
            }
            let _ = record.write(&self.data);
        }
        if restored.is_ok() { &self.program } else { &self.previous }
    }
}

/// 启动另一个进程，不随本进程结束，也不占用其输出
fn launch(mut command: Command) -> Option<Child> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // 刚写好的程序，可能恰被同时启动的其他子进程短暂持有
    for _ in 0..10 {
        match command.spawn() {
            Ok(child) => return Some(child),
            Err(error) if error.kind() == ErrorKind::ExecutableFileBusy => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                log::error!("update: {error}");
                return None;
            }
        }
    }
    None
}

// 以脚本代替应用
#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::record::Record;
    use std::os::unix::fs::PermissionsExt;

    struct Scene {
        guard: Guard,
    }

    impl Scene {
        /// installed 为安装后的程序，former 为原来的程序。每次启动都在数据文件夹中记下参数
        fn new(installed: &str, former: &str, problem: Option<Problem>) -> Self {
            let data = std::env::temp_dir().join(format!("sessions-helper-guard-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(data.join("update")).unwrap();
            fs::create_dir(data.join("install")).unwrap();
            let write = |path: &Path, text: &str| {
                fs::write(path, format!("#!/bin/sh\ncd \"$(dirname \"$0\")/..\"\necho \"$1\" >> \"$(basename \"$0\").log\"\n{text}\n")).unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
            };
            let (program, previous) = (data.join("install/app"), previous(&data));
            write(&program, installed);
            write(&previous, former);
            Record { pending: Some(Pending { version: "0.2.1".into(), problem }), ..Record::default() }.write(&data).unwrap();
            let guard = Guard::new(&data, &program, Duration::ZERO, vec!["--background".into()]);
            Scene { guard: Guard { patience: Duration::from_secs(5), stuck: Duration::from_secs(20), grace: Duration::from_secs(600), step: Duration::from_millis(20), ..guard } }
        }

        /// 安装后的程序启动过几次
        fn started(&self) -> usize {
            self.count("app")
        }

        fn count(&self, name: &str) -> usize {
            let text = fs::read_to_string(self.guard.data.join(format!("{name}.log"))).unwrap_or_default();
            assert!(text.lines().all(|line| line == "--background"), "{text}");
            text.lines().count()
        }

        fn program(&self) -> String {
            fs::read_to_string(&self.guard.program).unwrap()
        }

        fn record(&self) -> Record {
            Record::read(&self.guard.data)
        }

        fn allow(&self, mode: u32) {
            fs::set_permissions(self.guard.data.join("install"), fs::Permissions::from_mode(mode)).unwrap();
        }
    }

    impl Drop for Scene {
        fn drop(&mut self) {
            self.allow(0o755);
            let _ = fs::remove_dir_all(&self.guard.data);
        }
    }

    /// 应用确认自己能够运行
    const CONFIRM: &str = "echo '{}' > update.json";
    /// 停在了途中，且另有下级进程，如 AppImage 的运行环境
    const HANG: &str = "sleep 600 &\necho $$ $! >> hung\nwait";

    #[test]
    fn the_new_version_takes_over() {
        let scene = Scene::new(CONFIRM, "exit 9", None);
        assert!(scene.guard.attend());
        assert_eq!((scene.started(), scene.program().contains("exit 9")), (1, false));
    }

    #[test]
    fn a_broken_version_is_replaced_by_the_former_one() {
        let scene = Scene::new("exit 1", CONFIRM, None);
        assert!(scene.guard.attend());
        assert_eq!(scene.started(), 3, "新版本两次，原来的一次");
        assert!(scene.program().contains("update.json") && !scene.guard.program.with_file_name("app.partial").exists());
    }

    /// 没有权限换回的（deb、msi），以留下的一份运行：不可使用户没有应用可用
    #[test]
    fn the_kept_copy_runs_when_nothing_can_be_restored() {
        let scene = Scene::new("exit 1", "echo \"$SESSIONS_HELPER_INSTALLED\" > installed\nmv update.json seen.json\necho '{}' > update.json", None);
        scene.allow(0o555);
        assert!(scene.guard.attend());
        assert_eq!((scene.started(), scene.count("previous"), scene.program().contains("exit 1")), (2, 1, true));
        let seen = fs::read_to_string(scene.guard.data.join("seen.json")).unwrap();
        assert!(seen.contains("stranded"), "{seen}");
        assert_eq!(fs::read_to_string(scene.guard.data.join("installed")).unwrap().trim_end(), scene.guard.program.to_str().unwrap(), "据此得知是否已重新安装");
        assert!(aside(&scene.guard.data, Some(scene.guard.previous.clone())) && !aside(&scene.guard.data, Some(scene.guard.program.clone())) && !aside(&scene.guard.data, None));
    }

    /// 停在了启动途中的先结束，再试或换回：否则两份同时运行，Windows 上也不能替换
    #[test]
    fn a_hung_version_is_ended() {
        let mut scene = Scene::new(HANG, CONFIRM, None);
        scene.guard.patience = Duration::from_secs(1);
        assert!(scene.guard.attend());
        assert!(scene.program().contains("update.json"));
        let hung = fs::read_to_string(scene.guard.data.join("hung")).unwrap();
        let pids: Vec<&str> = hung.split_whitespace().collect();
        assert_eq!(pids.len(), 4, "两次，各两个进程");
        let alive = |pid: &&&str| Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().unwrap().success();
        for _ in 0..100 {
            if pids.iter().find(alive).is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("仍在运行");
    }

    /// 已开始运行却一直没有确认的，同样换回，不再启动一次
    #[test]
    fn a_version_that_never_confirms_is_replaced() {
        let mut scene = Scene::new("sleep 600", CONFIRM, None);
        scene.guard.stuck = Duration::from_millis(300);
        let data = scene.guard.data.clone();
        // 代替应用持有数据文件夹，直至换回
        let app = std::thread::spawn(move || {
            let until = |met: &dyn Fn() -> bool| (0..2000).any(|_| met() || { std::thread::sleep(Duration::from_millis(5)); false });
            assert!(until(&|| data.join("app.log").exists()));
            let _lock = instance::acquire(&data, Duration::from_secs(5)).unwrap();
            assert!(until(&|| Record::read(&data).pending.is_some_and(|pending| pending.problem.is_some())));
        });
        assert!(scene.guard.attend());
        app.join().unwrap();
        assert_eq!((scene.started(), scene.program().contains("update.json")), (2, true), "新版本与原来的各一次");
    }

    /// 原来的应用一直没有退出：不介入，也不启动第二份
    #[test]
    fn an_app_that_does_not_leave_is_left_alone() {
        let mut scene = Scene::new(CONFIRM, "exit 9", None);
        scene.guard.stuck = Duration::from_millis(100);
        let lock = instance::acquire(&scene.guard.data, Duration::from_secs(5)).unwrap();
        assert!(!scene.guard.attend());
        assert_eq!((scene.started(), scene.program().contains("exit 9")), (0, false));
        drop(lock);
    }

    /// 刚确认即退出的，不算作没有起来
    #[test]
    fn a_confirmation_at_the_last_moment_counts() {
        let scene = Scene::new("exit 1", "exit 1", None);
        let confirmed = || {
            Record::default().write(&scene.guard.data).unwrap();
            true
        };
        assert_eq!(scene.guard.settles(Duration::from_secs(5), confirmed), Outcome::Settled);
    }

    #[test]
    fn what_went_wrong_is_recorded() {
        let scene = Scene::new("exit 1", "exit 1", None);
        assert!(!scene.guard.attend());
        assert_eq!(scene.record().pending.unwrap().problem, Some(Problem::Launch));
    }

    /// 记录一时读不到，不算作已经确认
    #[test]
    fn an_unreadable_record_confirms_nothing() {
        let scene = Scene::new(CONFIRM, "exit 9", None);
        fs::write(scene.guard.data.join("update.json"), "{ 写到一半").unwrap();
        assert!(scene.guard.pending().is_some() && scene.guard.attend());
        assert_eq!(scene.started(), 1);
    }

    /// 应用在运行时不介入；安装程序启动新版本之前只是等候
    #[test]
    fn nothing_is_done_while_the_app_runs() {
        let mut scene = Scene::new("exit 1", "exit 1", None);
        scene.guard.wait = Duration::from_secs(20);
        let data = scene.guard.data.clone();
        let lock = instance::acquire(&data, Duration::from_secs(5)).unwrap();
        let app = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            // 原来的进程退出，稍后由安装程序启动新版本
            drop(lock);
            std::thread::sleep(Duration::from_millis(150));
            let lock = instance::acquire(&data, Duration::from_secs(5)).unwrap();
            std::thread::sleep(Duration::from_millis(150));
            Record::default().write(&data).unwrap();
            lock
        });
        assert!(scene.guard.attend());
        assert_eq!(scene.started(), 0);
        drop(app.join().unwrap());
    }

    /// 安装程序没有启动成功：不等候，立即使原来的版本重新运行
    #[test]
    fn known_failures_are_not_waited_for() {
        let mut scene = Scene::new(CONFIRM, "exit 9", Some(Problem::Place));
        scene.guard.wait = Duration::from_secs(600);
        assert!(scene.guard.attend());
        assert_eq!(scene.started(), 1);
    }

    /// 安装程序运行期间只是等候；它结束而新版本没有启动的（如用户没有授权），随即使原来的版本重新运行
    #[test]
    fn a_cancelled_installer_is_not_waited_for() {
        let mut scene = Scene::new(CONFIRM, "exit 9", None);
        (scene.guard.wait, scene.guard.grace, scene.guard.installing) = (Duration::from_secs(600), Duration::from_millis(100), |program: &Path| program.with_file_name("setup").exists());
        let (setup, started) = (scene.guard.program.with_file_name("setup"), scene.guard.data.join("app.log"));
        fs::write(&setup, "").unwrap();
        let installer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let early = started.exists();
            fs::remove_file(setup).unwrap();
            early
        });
        assert!(scene.guard.attend());
        assert_eq!((installer.join().unwrap(), scene.started()), (false, 1));
    }

    #[test]
    fn a_reinstalled_program_is_noticed() {
        let program = std::env::temp_dir().join(format!("sessions-helper-guard-{}", uuid::Uuid::new_v4()));
        assert_eq!(mark(&program), None);
        fs::write(&program, "一").unwrap();
        let before = mark(&program);
        assert!(before.is_some() && mark(&program) == before);
        fs::write(&program, "一二").unwrap();
        assert_ne!(mark(&program), before);
        fs::remove_file(program).unwrap();
    }

    #[test]
    fn the_former_program_is_kept_aside() {
        let data = std::env::temp_dir().join(format!("sessions-helper-guard-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(data.join("install/phone")).unwrap();
        let program = data.join("install/app");
        fs::write(&program, "原来的").unwrap();
        fs::write(data.join("install/phone/app.js"), "页面").unwrap();
        let prepare = |kind| prepare(&data, &program, &data.join("install/phone"), kind, Duration::ZERO, vec![]);
        assert_eq!(prepare(Kind::Nsis).unwrap_err(), Problem::Place, "应用没有持有数据文件夹");
        // 其他测试同时启动的子进程可能短暂持有刚打开的文件，因此稍候
        let lock = instance::acquire(&data, Duration::from_secs(5)).unwrap();
        prepare(Kind::AppImage).unwrap();
        assert!(!kept_pages(&data).exists());
        let guard = prepare(Kind::Nsis).unwrap();
        fs::write(&program, "新的").unwrap();
        fs::write(data.join("install/phone/app.js"), "新的").unwrap();
        assert_eq!(guard.restore(), program);
        assert_eq!((fs::read_to_string(&program).unwrap(), fs::read_to_string(data.join("install/phone/app.js")).unwrap()), ("原来的".into(), "页面".into()));
        assert_eq!(fs::metadata(data.join("update")).unwrap().permissions().mode() & 0o777, 0o700);
        discard(&data, false);
        assert_eq!(fs::read_dir(data.join("update")).unwrap().count(), 0);
        discard(&data, true);
        assert!(!data.join("update").exists());
        drop(lock);
        fs::remove_dir_all(data).unwrap();
    }
}
