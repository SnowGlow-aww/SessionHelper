//! 换入待恢复的备份。须在打开数据库与读取设置之前进行，因此分为两步：平时只把核对过的文件放入 `restore-pending/`，下次启动时换入。
//! 原有的文件移到“恢复前 <时间>”中，不删除；中途断电的，下次启动时接着完成。

use super::archive::{stamp, DATABASE, HISTORY, PRICING, SETTINGS, WORK};
use crate::files::{self, Paths};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub const PENDING: &str = "restore-pending";
/// 恢复了数据库而尚未确认可以打开。内容为原有数据所在的文件夹名
const UNCONFIRMED: &str = "restore-unconfirmed";
/// 在 restore-pending 中：换入已开始，原有数据移往此名称的文件夹
const LABEL: &str = "label";
/// 与 macOS 版相同，不随界面语言改变
const PREFIX: &str = "恢复前 "; // 不译
const FAILED: &str = "（无法使用的备份）"; // 不译

/// 本次启动时换入的结果。此时尚未读取设置，不知道界面语言，因此只留下原因，由 [`super::Backups`] 写成文字
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Restored,
    /// 没有换入，现有的数据不变。第二项不为空时，部分原有的文件未能移回，仍在此名称的文件夹中
    Failed(String, Option<String>),
}

static OUTCOME: Mutex<Option<Outcome>> = Mutex::new(None);

/// 本次启动时换入的结果；没有待恢复的，或已由 [`undo_restore`] 换回的，为 `None`
pub fn outcome() -> Option<Outcome> {
    OUTCOME.lock().unwrap().clone()
}

/// 启动时、打开数据库之前调用：换入待恢复的备份，原有的数据移到“恢复前 <时间>”中
pub fn finish_restore(paths: &Paths) {
    let data = &paths.data;
    // 上次建立或核对备份时意外中断而留下的
    for entry in fs::read_dir(data).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_str().is_some_and(|name| name.starts_with(WORK))) {
        let _ = fs::remove_dir_all(entry.path());
    }
    let result = swap_in(data);
    if let Some(Outcome::Failed(error, _)) = &result {
        log::error!("恢复备份：{error}"); // 不译
    }
    *OUTCOME.lock().unwrap() = result;
}

fn swap_in(data: &Path) -> Option<Outcome> {
    let pending = data.join(PENDING);
    if !fs::symlink_metadata(&pending).is_ok_and(|kind| kind.is_dir()) {
        return None;
    }
    let names: Vec<&str> = [SETTINGS, DATABASE, PRICING, HISTORY].into_iter().filter(|name| fs::symlink_metadata(pending.join(name)).is_ok_and(|kind| kind.is_file())).collect();
    // 上次换到一半的，接着移往同一文件夹
    let started = label(&pending.join(LABEL));
    if names.is_empty() {
        let _ = fs::remove_dir_all(&pending);
        return started.map(|_| Outcome::Restored);
    }
    let label = started.unwrap_or_else(|| format!("{PREFIX}{}", stamp(chrono::Utc::now().timestamp_millis())));
    let previous = data.join(&label);
    let done = (|| {
        files::replace(&pending.join(LABEL), label.as_bytes())?;
        if names.contains(&DATABASE) {
            files::replace(&data.join(UNCONFIRMED), label.as_bytes())?;
        }
        fs::create_dir_all(&previous)?;
        swap(data, &pending, &previous, &names)
    })();
    // 失败的不留到下次：用户已得知没有恢复，不应在日后忽然换入
    let _ = fs::remove_dir_all(&pending);
    match done {
        Ok(()) => Some(Outcome::Restored),
        Err(error) => {
            if names.contains(&DATABASE) {
                let _ = fs::remove_file(data.join(UNCONFIRMED));
            }
            // 只删除空的；不空即有未能移回的
            let _ = fs::remove_dir(&previous);
            Some(Outcome::Failed(error.to_string(), Some(label).filter(|_| previous.exists())))
        }
    }
}

/// 数据库的 -wal 与 -shm 属于旧库，须一并移走，且先于换入
fn swap(data: &Path, pending: &Path, previous: &Path, names: &[&str]) -> io::Result<()> {
    let mut steps = vec![];
    for name in names {
        steps.extend(with_companions(name).into_iter().filter(|old| data.join(old).exists()).map(|old| (data.join(&old), vacant(previous, &old))));
        steps.push((pending.join(name), data.join(name)));
    }
    shift(steps)
}

/// 依次移动；任何一步失败，已移动的全部移回
fn shift(steps: Vec<(PathBuf, PathBuf)>) -> io::Result<()> {
    for (index, (from, to)) in steps.iter().enumerate() {
        let Err(error) = patiently(|| fs::rename(from, to)) else { continue };
        for (from, to) in steps[..index].iter().rev() {
            if let Err(error) = patiently(|| fs::rename(to, from)) {
                log::error!("未能移回 {}：{error}", from.display()); // 不译
            }
        }
        return Err(error);
    }
    Ok(())
}

fn with_companions(name: &str) -> Vec<String> {
    let extra: &[&str] = if name == DATABASE { &["", "-wal", "-shm"] } else { &[""] };
    extra.iter().map(|extra| format!("{name}{extra}")).collect()
}

fn vacant(folder: &Path, name: &str) -> PathBuf {
    (1..).map(|count| folder.join(if count == 1 { name.to_string() } else { format!("{name}.{count}") })).find(|path| !path.exists()).unwrap()
}

/// 由文件读出“恢复前 …”一名。文件可能被改动，因此须确为数据文件夹中的一层
fn label(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().filter(|label| label.starts_with(PREFIX) && !label.contains(['/', '\\', ':', '\0', '\n']) && label.len() < 100)
}

/// 恢复的数据库无法打开时，换回原有的。返回是否已换回，为真时应再次打开。
/// 恢复之前没有数据库的，同样移开无法使用的一份，由此新建。
pub fn undo_restore(paths: &Paths) -> bool {
    let data = &paths.data;
    let Some(label) = label(&data.join(UNCONFIRMED)) else { return false };
    let _ = fs::remove_file(data.join(UNCONFIRMED));
    let (previous, failed) = (data.join(&label), data.join(format!("{label}{FAILED}")));
    if !previous.is_dir() || fs::create_dir_all(&failed).is_err() {
        return false;
    }
    // 先全部移开，再换回，以免新旧的数据库与 -wal 混在一起。价格文件只在曾被换掉时处理
    let names: Vec<String> = with_companions(DATABASE).into_iter().chain([PRICING.to_string()].into_iter().filter(|name| previous.join(name).exists())).collect();
    let present = |folder: &Path| names.iter().filter(|name| folder.join(name).exists()).cloned().collect::<Vec<_>>();
    let away = present(data).into_iter().map(|name| (data.join(&name), failed.join(&name)));
    let back = present(&previous).into_iter().map(|name| (previous.join(&name), data.join(&name)));
    let result = shift(away.chain(back).collect());
    if let Err(error) = &result {
        log::error!("换回原有的数据：{error}"); // 不译
    }
    *OUTCOME.lock().unwrap() = None;
    result.is_ok()
}

/// 数据库已正常打开，此后不再撤销
pub fn confirm_restore(paths: &Paths) {
    let _ = fs::remove_file(paths.data.join(UNCONFIRMED));
}

/// Windows 上文件正被先前的进程、杀毒或同步软件打开时会失败，因此稍候再试，至多约五秒
pub fn patiently<T>(work: impl Fn() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..25 {
        match work() {
            Err(error) if cfg!(windows) && (error.kind() == ErrorKind::PermissionDenied || matches!(error.raw_os_error(), Some(32 | 33))) => std::thread::sleep(Duration::from_millis(200)),
            result => return result,
        }
    }
    work()
}
