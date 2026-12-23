//! 守护子进程：主进程意外退出后，恢复清单中已暂停的进程。
//!
//! 主进程在首次暂停之前以 `--guard <清单>` 启动自身，并以管道与它相连。主进程无论以何种方式退出，系统都会关闭管道，
//! 守护随即得知；清单仍在时，核对启动时间后全部恢复并删除清单。正常退出时由主进程先行恢复。

use super::control::Controls;
use super::parse;
use crate::sys::Control;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// 守护启动后写出此字。主进程见到之后才认为已有保障，因此程序不认识 `--guard` 或无法启动时，不会暂停任何进程
const READY: &[u8] = b"ready\n";

pub struct Guard {
    /// 其标准输入即相连的管道，随本应用退出而关闭
    child: Child,
    list: PathBuf,
}

impl Guard {
    pub fn start(program: &Path, arguments: &[OsString], list: &Path) -> Option<Self> {
        let list = std::path::absolute(list).ok()?;
        let mut child = match Command::new(program).args(arguments).arg(&list).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            Ok(child) => child,
            Err(error) => {
                log::error!("守护未能启动：{error}"); // 不译
                return None;
            }
        };
        let (mut output, (told, answer)) = (child.stdout.take()?, mpsc::channel());
        std::thread::spawn(move || {
            // 其间可能另有输出，因此只看是否出现
            let (mut seen, mut buffer) = (Vec::new(), [0; 256]);
            while let Ok(count @ 1..) = output.read(&mut buffer) {
                seen.extend_from_slice(&buffer[..count]);
                if seen.windows(READY.len()).any(|part| part == READY) {
                    let _ = told.send(());
                    break;
                }
            }
        });
        if answer.recv_timeout(Duration::from_secs(5)).is_err() {
            log::error!("守护没有应答"); // 不译
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        Some(Guard { child, list })
    }

    /// 仍在运行，且清单未变
    pub fn watches(&mut self, list: &Path) -> bool {
        matches!(self.child.try_wait(), Ok(None)) && std::path::absolute(list).is_ok_and(|list| list == self.list)
    }
}

impl Drop for Guard {
    /// 清单已不存在时，守护随即退出；仍在时先恢复其中的进程
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

/// `--guard <清单>` 的入口。标准输入为与主进程相连的管道，断开而清单仍在时，核对启动时间后全部恢复并删除清单。
/// 须在建立窗口之前调用，返回后即可退出
pub fn run(list: &Path) {
    // 自成一个进程会话：主进程所在的终端关闭或按下 Ctrl+C 时不受影响。另起名称，以免与主进程一同被 killall 结束
    let _ = rustix::process::setsid();
    let _ = std::fs::write("/proc/self/comm", "sessions-guard");
    // 不占用主进程所在的文件夹；清单为绝对路径
    let _ = std::env::set_current_dir("/");
    let mut output = std::io::stdout().lock();
    if output.write_all(READY).and_then(|()| output.flush()).is_err() {
        return;
    }
    let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
    restore(list);
}

/// 恢复清单中的进程，再恢复为它们一并停下的 shell，然后删除清单
pub fn restore(list: &Path) {
    let Ok(data) = std::fs::read(list) else { return };
    let (keys, holders) = parse::held(&data);
    let control = Controls::new(Arc::new(super::processes()));
    control.resume(&keys);
    control.resume(&holders);
    let _ = std::fs::remove_file(list);
}
