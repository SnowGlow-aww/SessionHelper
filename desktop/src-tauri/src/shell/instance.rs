//! 保证同一时间只有一个进程使用数据文件夹：两份应用同时运行会互相覆盖设置，也会重复干预。
//!
//! 单实例插件负责把第二次启动转交给已在运行的；它在没有 D-Bus 时不起作用，也不涵盖命令行，因此另以文件锁为准。

use std::fs::{self, File, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

/// 随进程退出自动释放。文件夹不可写或文件系统不支持加锁时为空：不因此阻止启动，由后续步骤报告问题
#[derive(Debug)]
pub struct Lock(#[allow(dead_code)] Option<File>);

/// 取得数据文件夹的使用权；另一进程正在使用时为 `None`。patience 为等待的时限：恢复备份后重新启动时，先前的进程可能尚未完全退出
pub fn acquire(data: &Path, patience: Duration) -> Option<Lock> {
    // 其中有数据库与密钥，只有本用户可以进入
    #[allow(unused_mut)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    let _ = builder.recursive(true).create(data);
    let Ok(file) = File::options().create(true).truncate(false).write(true).open(data.join("lock")) else { return Some(Lock(None)) };
    let began = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Some(Lock(Some(file))),
            Err(TryLockError::Error(error)) => {
                log::warn!("lock: {error}");
                return Some(Lock(None));
            }
            Err(TryLockError::WouldBlock) if began.elapsed() >= patience => return None,
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// 应用是否正在运行：能取得使用权即没有。文件系统不支持加锁时总是为假
pub fn held(data: &Path) -> bool {
    data.is_dir() && acquire(data, Duration::ZERO).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_holds_the_folder() {
        let folder = std::env::temp_dir().join(format!("sessions-helper-lock-{}", uuid::Uuid::new_v4()));
        let first = acquire(&folder, Duration::ZERO).unwrap();
        assert!(first.0.is_some() && held(&folder) && acquire(&folder, Duration::from_millis(150)).is_none());
        // 先前的进程稍后退出
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(first);
        });
        assert!(acquire(&folder, Duration::from_secs(5)).is_some());
        worker.join().unwrap();
        fs::remove_dir_all(&folder).unwrap();
        // 不可写的位置不阻止启动
        fs::write(&folder, "").unwrap();
        assert!(acquire(&folder.join("data"), Duration::ZERO).unwrap().0.is_none());
        fs::remove_file(folder).unwrap();
    }
}
