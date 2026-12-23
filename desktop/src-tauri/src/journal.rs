//! 日志：各处的 `log::warn!` 等写入数据文件夹中的 `log.txt`，供查明守护、恢复与推送等失败的原因；同时写到标准错误，在 Linux 上可由系统日志查看。
//! 超过上限时改名为 `log.old.txt`，因此至多占用上限的两倍。只记原因与文件的位置，不可写入会话的内容。

use log::{Level, LevelFilter, Log, Metadata, Record};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const NAME: &str = "log.txt";
const OLDER: &str = "log.old.txt";
const LIMIT: u64 = 512 << 10;

struct Journal {
    /// 数据文件夹；演示时没有
    folder: Option<PathBuf>,
    /// 一次写一行，改名时不得有另一行正在写入
    turn: Mutex<()>,
}

/// 启动时调用一次。folder 尚不存在时不建立，写入的内容略去。各处的 panic 也写入日志：发布版在 Windows 上没有标准错误
pub fn start(folder: Option<PathBuf>) {
    let journal = Journal { folder, turn: Mutex::new(()) };
    if log::set_boxed_logger(Box::new(journal)).is_ok() {
        log::set_max_level(LevelFilter::Info);
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            log::error!("{info}");
            usual(info);
        }));
    }
}

impl Log for Journal {
    /// 用量核心与其他程序库只记警告与错误：核心每次扫描都另有一行
    fn enabled(&self, about: &Metadata) -> bool {
        about.level() <= if about.target().starts_with("sessions_helper") { Level::Info } else { Level::Warn }
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!("{} {} {}: {}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), record.level(), record.target(), record.args());
        let _turn = self.turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = std::io::stderr().write_all(line.as_bytes());
        if let Some(folder) = &self.folder {
            // 日志自身的失败无处可记
            let _ = append(folder, line.as_bytes(), LIMIT);
        }
    }

    fn flush(&self) {}
}

fn append(folder: &Path, line: &[u8], limit: u64) -> std::io::Result<()> {
    let path = folder.join(NAME);
    if fs::metadata(&path).is_ok_and(|data| data.len() + line.len() as u64 > limit) {
        fs::rename(&path, folder.join(OLDER))?;
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&path)?.write_all(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_kept_within_a_limit() {
        let folder = std::env::temp_dir().join(format!("sessions-helper-log-{}", uuid::Uuid::new_v4()));
        assert!(append(&folder, b"x", 100).is_err() && !folder.exists(), "不建立数据文件夹");
        fs::create_dir(&folder).unwrap();
        for index in 0..10 {
            append(&folder, format!("第 {index} 行\n").as_bytes(), 40).unwrap();
        }
        let read = |name: &str| fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!((read(OLDER), read(NAME)), ("第 4 行\n第 5 行\n第 6 行\n第 7 行\n".into(), "第 8 行\n第 9 行\n".into()));
        fs::remove_file(folder.join(NAME)).unwrap();

        let journal = Journal { folder: Some(folder.clone()), turn: Mutex::new(()) };
        let write = |target: &str, level: Level| journal.log(&Record::builder().target(target).level(level).args(format_args!("原因")).build());
        write("sessions_helper::backup", Level::Info);
        write("sessions_helper", Level::Debug);
        write("mdns_sd", Level::Info);
        write("mdns_sd", Level::Warn);
        let text = read(NAME);
        assert!(text.lines().count() == 2 && text.contains(" INFO sessions_helper::backup: 原因\n") && text.contains(" WARN mdns_sd: 原因\n"), "{text}");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(folder.join(NAME)).unwrap().permissions()) & 0o777, 0o600);
        fs::remove_dir_all(folder).unwrap();
    }
}
