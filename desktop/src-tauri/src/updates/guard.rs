//! 更新时的守护进程（`--after-update`）：原来的应用退出之后，使应用重新运行；新版本没有起来的，换回原来的版本。
//!
//! 它是更新之前复制出的一份原来的程序，放在数据文件夹的 `update/` 中，因此安装程序可以替换原处的文件。应用是否在运行以数据文件夹的使用权判断；
//! 新版本运行片刻后清除记录中的 `pending`，据此确认。

use super::package::Kind;
use super::record::{Pending, Problem, Record};
use crate::shell::instance;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const COMMAND: &str = "--after-update";
/// 守护进程另用临时文件夹时，以此告知原来的 `TMPDIR`；没有写明的为空
const TEMPORARY: &str = "SESSIONS_HELPER_TMPDIR";

/// 有进程在运行，却一直没有确认，即不再等：多半停在了启动途中，换回也无从进行
const STUCK: Duration = Duration::from_secs(600);

#[derive(Debug)]
pub struct Guard {
    data: PathBuf,
    /// 原来的程序的副本
    previous: PathBuf,
    /// 安装后的程序
    program: PathBuf,
    /// 等候安装程序启动新版本的时限
    wait: Duration,
    /// 启动应用时的参数
    arguments: Vec<String>,
    /// 应用启动后多久没有开始运行，即算作没有起来
    patience: Duration,
    step: Duration,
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

/// 随附的手机页面。Windows 上在程序旁边，安装时一并替换，因此同样留一份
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

/// 留下原来的程序。此后可以替换原处的文件
pub fn prepare(data: &Path, program: &Path, kind: Kind, wait: Duration, background: bool) -> Result<Guard, Problem> {
    // 文件系统不支持加锁时，无从得知应用是否在运行
    if !instance::held(data) {
        return Err(Problem::Place);
    }
    let previous = previous(data);
    let copied = folder(data).and_then(|folder| {
        let _ = fs::remove_file(&previous);
        fs::copy(program, &previous)?;
        if kind == Kind::Nsis { copy_all(&pages(program), &folder.join("phone")) } else { Ok(()) }
    });
    copied.map_err(|error| {
        log::warn!("update: {error}");
        Problem::Disk
    })?;
    let arguments = if background { vec!["--background".to_string()] } else { vec![] };
    Ok(Guard { data: data.into(), previous, program: program.into(), wait, arguments, patience: Duration::from_secs(30), step: Duration::from_millis(300) })
}

/// 删去原来的程序；whole 为连同已下载的安装包。守护进程仍在运行时，Windows 上删不掉，稍后再试
pub fn discard(data: &Path, whole: bool) {
    let _ = fs::remove_file(previous(data));
    let folder = data.join("update");
    let _ = fs::remove_dir_all(if whole { folder } else { folder.join("phone") });
}

/// 由应用自己启动的命令：数据文件夹、安装后的程序、等候安装程序的秒数，其余为启动应用时的参数
pub fn run(given: &[String]) -> i32 {
    let [data, program, wait, arguments @ ..] = given else { return 2 };
    let (data, wait) = (PathBuf::from(data), Duration::from_secs(wait.parse().unwrap_or(0)));
    let guard = Guard { previous: previous(&data), data, program: program.into(), wait, arguments: arguments.into(), patience: Duration::from_secs(30), step: Duration::from_millis(300) };
    i32::from(!guard.attend())
}

impl Guard {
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

    /// 应用已正常运行为真。没有起来为假：没有在运行，且已超过时限或 ended
    fn settles(&self, limit: Duration, mut ended: impl FnMut() -> bool) -> bool {
        let began = Instant::now();
        while self.pending().is_some() {
            if !instance::held(&self.data) && (ended() || began.elapsed() >= limit) {
                return false;
            }
            if began.elapsed() > limit + STUCK {
                return true;
            }
            std::thread::sleep(self.step);
        }
        true
    }

    /// 返回应用是否已重新运行
    pub fn attend(&self) -> bool {
        // 原来的进程退出之前不作任何事
        let began = Instant::now();
        while instance::held(&self.data) && self.pending().is_some() && began.elapsed() < STUCK {
            std::thread::sleep(self.step);
        }
        // Windows 上由安装程序启动新版本；已知没有成功的不再等
        if self.settles(self.wait, || self.pending().is_some_and(|pending| pending.problem.is_some())) {
            return true;
        }
        for attempt in 0..3 {
            match attempt {
                0 => {}
                // 先前的进程刚退出时，单实例的登记可能尚未撤销，新的进程会因此退出，所以再试一次
                1 => std::thread::sleep(self.step * 4),
                _ => self.restore(),
            }
            let mut command = Command::new(&self.program);
            command.args(&self.arguments);
            match std::env::var_os(TEMPORARY) {
                Some(folder) if folder.is_empty() => drop(command.env_remove(TEMPORARY).env_remove("TMPDIR")),
                Some(folder) => drop(command.env_remove(TEMPORARY).env("TMPDIR", folder)),
                None => {}
            }
            let mut child: Option<Child> = launch(command);
            if self.settles(self.patience, || child.as_mut().is_none_or(|child| !matches!(child.try_wait(), Ok(None)))) {
                return true;
            }
        }
        log::error!("更新之后没有能重新启动"); // 不译
        false
    }

    /// 换回原来的程序。先写在旁边再改名，不留下写到一半的程序；没有权限替换的（deb、msi），保持原样
    fn restore(&self) {
        let mut name = self.program.file_name().unwrap_or_default().to_os_string();
        name.push(".partial");
        let partial = self.program.with_file_name(name);
        let restored = fs::copy(&self.previous, &partial).and_then(|_| fs::rename(&partial, &self.program));
        match restored {
            Ok(()) => log::warn!("新版本没有起来，已换回原来的版本"), // 不译
            Err(error) => {
                log::error!("update: {error}");
                let _ = fs::remove_file(&partial);
            }
        }
        let kept = self.data.join("update").join("phone");
        if kept.is_dir() {
            if let Err(error) = copy_all(&kept, &pages(&self.program)) {
                log::error!("update: {error}");
            }
        }
        if let Some(mut record) = Record::load(&self.data) {
            record.pending.as_mut().map(|pending| pending.problem.get_or_insert(Problem::Launch));
            let _ = record.write(&self.data);
        }
    }
}

/// 启动另一个进程，不随本进程结束，也不占用其输出
fn launch(mut command: Command) -> Option<Child> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().map_err(|error| log::error!("update: {error}")).ok()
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
        /// installed 为安装后的程序，former 为原来的程序
        fn new(installed: &str, former: &str, problem: Option<Problem>) -> Self {
            let data = std::env::temp_dir().join(format!("sessions-helper-guard-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(data.join("update")).unwrap();
            let write = |path: &Path, text: &str| {
                fs::write(path, format!("#!/bin/sh\necho \"$1\" >> \"$0.log\"\n{text}\n")).unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
            };
            let (program, previous) = (data.join("app"), previous(&data));
            write(&program, installed);
            write(&previous, former);
            Record { pending: Some(Pending { version: "0.2.1".into(), problem }), ..Record::default() }.write(&data).unwrap();
            let guard = Guard { data, previous, program, wait: Duration::ZERO, arguments: vec!["--background".into()], patience: Duration::from_secs(5), step: Duration::from_millis(20) };
            Scene { guard }
        }

        fn started(&self) -> usize {
            let text = fs::read_to_string(self.guard.program.with_file_name("app.log")).unwrap_or_default();
            assert!(text.lines().all(|line| line == "--background"), "{text}");
            text.lines().count()
        }

        fn program(&self) -> String {
            fs::read_to_string(&self.guard.program).unwrap()
        }

        fn record(&self) -> Record {
            Record::read(&self.guard.data)
        }
    }

    impl Drop for Scene {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.guard.data);
        }
    }

    /// 应用确认自己能够运行
    const CONFIRM: &str = "echo '{}' > \"$(dirname \"$0\")/update.json\"";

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
        let lock = instance::acquire(&data, Duration::ZERO).unwrap();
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

    #[test]
    fn the_former_program_is_kept_aside() {
        let data = std::env::temp_dir().join(format!("sessions-helper-guard-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(data.join("install/phone")).unwrap();
        let program = data.join("install/app");
        fs::write(&program, "原来的").unwrap();
        fs::write(data.join("install/phone/app.js"), "页面").unwrap();
        assert_eq!(prepare(&data, &program, Kind::Nsis, Duration::ZERO, true).unwrap_err(), Problem::Place, "应用没有持有数据文件夹");
        let lock = instance::acquire(&data, Duration::ZERO).unwrap();
        let guard = prepare(&data, &program, Kind::Nsis, Duration::ZERO, true).unwrap();
        fs::write(&program, "新的").unwrap();
        fs::write(data.join("install/phone/app.js"), "新的").unwrap();
        guard.restore();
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
