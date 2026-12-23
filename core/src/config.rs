//! 移植自 cc-switch（MIT）的 src-tauri/src/config.rs，只保留用量统计用到的部分。

use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

use crate::error::{tr, AppError};

/// 用户主目录。测试可以用 `CC_SWITCH_TEST_HOME` 覆盖，与真实数据隔离。
pub fn get_home_dir() -> PathBuf {
    if let Some(home) = test_home_override() {
        return home;
    }

    std::env::home_dir().unwrap_or_else(|| {
        log::warn!("无法获取用户主目录，回退到当前目录");
        PathBuf::from(".")
    })
}

/// `CC_SWITCH_TEST_HOME` 的覆盖值（测试/调试用的 home 覆盖）。
///
/// 返回 `Some` 即表示显式覆盖生效——此时任何基于“库里有没有 db”的启发式回退
/// 都不该再介入，否则测试会被引导到真实用户数据上。
///
/// 用 `var_os` 而非 `var`：非 Unicode 的取值只应让路径变 lossy，而不该让
/// “覆盖是否存在”的判断失效、进而退回真实用户目录。
pub(crate) fn test_home_override() -> Option<PathBuf> {
    let raw = std::env::var_os("CC_SWITCH_TEST_HOME")?;
    // to_string_lossy 的结果必须先绑住，否则 trim 借的是一个已释放的临时值。
    let lossy = raw.to_string_lossy();
    let trimmed = lossy.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// 上游在 WSL 共享路径上跳过磁盘 SQLite 测试；macOS 没有这种情况。
#[cfg(test)]
pub(crate) fn sqlite_unsupported_in_temp_dir() -> bool {
    false
}

/// 数据库所在目录，打开数据库时设定。`model-pricing.json` 与备份也放在这里。
static DATA_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

pub(crate) fn set_app_config_dir(dir: PathBuf) {
    *DATA_DIR.write().unwrap_or_else(|e| e.into_inner()) = Some(dir);
}

/// 本应用的数据目录。没有打开过数据库时（只出现在单元测试里）取测试主目录下的位置。
pub fn get_app_config_dir() -> PathBuf {
    DATA_DIR
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(cc_switch_dir)
}

/// cc-switch 自己的配置目录，只读取：它为 Antigravity 建的私有目录里也有会话。
pub(crate) fn cc_switch_dir() -> PathBuf {
    get_home_dir().join(".cc-switch")
}

/// Claude Code 配置目录
pub fn get_claude_config_dir() -> PathBuf {
    get_home_dir().join(".claude")
}

/// 原子写入：写入临时文件后 rename 替换，避免半写状态
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<(), AppError> {
    atomic_write_with_unix_mode(path, data, None)
}

/// 原子写入包含凭据的文件。Unix 上新文件和替换文件始终使用 0600。
pub fn atomic_write_private(path: &Path, data: &[u8]) -> Result<(), AppError> {
    atomic_write_with_unix_mode(path, data, Some(0o600))
}

fn atomic_write_with_unix_mode(
    path: &Path,
    data: &[u8],
    unix_mode: Option<u32>,
) -> Result<(), AppError> {
    stage_write(path, data, unix_mode, false)?.commit()
}

/// 已写好、还没替换目标的临时文件。原子写的前半步，之后由 [`StagedWrite::commit`] 替换。
#[derive(Debug)]
struct StagedWrite {
    tmp: PathBuf,
    path: PathBuf,
}

impl StagedWrite {
    #[cfg(test)]
    fn tmp_path(&self) -> &Path {
        &self.tmp
    }

    /// 用临时文件替换目标（失败时删掉临时文件）。
    fn commit(self) -> Result<(), AppError> {
        commit_staged(&self.tmp, &self.path).inspect_err(|_| {
            let _ = fs::remove_file(&self.tmp);
        })
    }
}

/// 写入临时文件：Unix 下 `unix_mode` 为 `None` 时沿用目标文件现有的权限位。
/// `durable` 为真时写完先 fsync，崩溃恢复要靠这份临时文件前滚。
#[cfg_attr(not(unix), allow(unused_variables))]
fn stage_write(
    path: &Path,
    data: &[u8],
    unix_mode: Option<u32>,
    durable: bool,
) -> Result<StagedWrite, AppError> {
    let resolved = resolve_symlink_target(path);
    let path = resolved.as_path();

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| AppError::io(parent, e))?;
    }

    let parent = path
        .parent()
        .ok_or_else(|| AppError::Config(tr!("无效的路径", "Invalid path")))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| AppError::Config(tr!("无效的文件名", "Invalid file name")))?
        .to_string_lossy()
        .to_string();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let (tmp, mut file) = (|| -> Result<(PathBuf, fs::File), AppError> {
        let mut last_collision = None;
        for _ in 0..16 {
            let counter = TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let candidate = parent.join(format!(
                "{file_name}.tmp.{}.{ts}.{counter}",
                std::process::id()
            ));
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            if let Some(mode) = unix_mode {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(mode);
            }
            match options.open(&candidate) {
                Ok(file) => return Ok((candidate, file)),
                Err(source) if source.kind() == std::io::ErrorKind::AlreadyExists => {
                    last_collision = Some((candidate, source));
                }
                Err(source) => return Err(AppError::io(&candidate, source)),
            }
        }

        let (candidate, source) = last_collision.expect("temporary filename loop must run");
        Err(AppError::io(&candidate, source))
    })()?;

    let written = file
        .write_all(data)
        .and_then(|_| file.flush())
        .and_then(|_| if durable { file.sync_all() } else { Ok(()) });
    if let Err(source) = written {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(AppError::io(&tmp, source));
    }
    drop(file);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(mode) = unix_mode {
            if let Err(source) = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode)) {
                let _ = fs::remove_file(&tmp);
                return Err(AppError::io(&tmp, source));
            }
        } else if let Ok(meta) = fs::metadata(path) {
            let perm = meta.permissions().mode();
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(perm));
        }
    }

    Ok(StagedWrite {
        tmp,
        path: path.to_path_buf(),
    })
}

/// 目标是软链接时返回它最终指向的文件（逐跳 `read_link`，相对目标按链接所在目录解析），
/// 否则原样返回。原子写要替换的是这个最终文件：rename 到软链接本身会把链接换成普通
/// 文件（Unix），Windows 的 `ReplaceFileW` 则直接报 os error 1464。只解析最后一段，
/// 不碰路径里的目录软链；除相对目标带 `..` 外不做 `canonicalize`（Windows 上会把路径
/// 改写成 `\\?\` 形式），普通文件原样返回。
/// 悬空链接照样返回它指向的路径，写入时会在那里新建文件、链接保留。
pub(crate) fn resolve_symlink_target(path: &Path) -> PathBuf {
    // 与 Linux 的 MAXSYMLINKS 一致，防止链接成环时死循环。
    const MAX_HOPS: usize = 40;
    let mut current = path.to_path_buf();
    for _ in 0..MAX_HOPS {
        let is_link = fs::symlink_metadata(&current)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false);
        if !is_link {
            return current;
        }
        let Ok(target) = fs::read_link(&current) else {
            return current;
        };
        current = if target.is_absolute() {
            target
        } else {
            match current.parent() {
                Some(parent) => join_link_target(parent, &target),
                None => target,
            }
        };
    }
    log::warn!("软链接层数过多，按原路径写入: {}", path.display());
    path.to_path_buf()
}

/// 把相对链接目标接到链接所在目录上。目标里有 `..` 时先把目录解析成真实路径再逐段
/// 回退：Windows 按字面折叠 `..`，链接所在目录本身是 junction / 目录软链时会退到
/// 错误的上级目录（Unix 内核按真实路径解析，结果一样）。
fn join_link_target(parent: &Path, target: &Path) -> PathBuf {
    if !target
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return parent.join(target);
    }
    let Ok(mut resolved) = fs::canonicalize(parent) else {
        return parent.join(target);
    };
    for component in target.components() {
        match component {
            Component::ParentDir => {
                // 已走过的段里也可能有目录软链，回退前先解析成真实路径。
                if let Ok(real) = fs::canonicalize(&resolved) {
                    resolved = real;
                }
                resolved.pop();
            }
            Component::CurDir => {}
            other => resolved.push(other.as_os_str()),
        }
    }
    resolved
}

/// 与上游不同：Windows 上目标正被杀毒或同步软件读取时会短暂地拒绝访问，稍候再试三次。
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    retry_denied(cfg!(windows), || fs::rename(from, to))
}

fn retry_denied(
    enabled: bool,
    mut work: impl FnMut() -> std::io::Result<()>,
) -> std::io::Result<()> {
    for wait in [20, 80, 200] {
        match work() {
            Err(error) if enabled && error.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(wait));
            }
            result => return result,
        }
    }
    work()
}

/// 原子写的后半步：用 `tmp` 替换 `path`。
/// `path` 是软链接时替换它指向的文件，链接本身保留。
///
/// 失败时临时文件留在原处，由调用方删除。
fn commit_staged(tmp: &Path, path: &Path) -> Result<(), AppError> {
    let resolved = resolve_symlink_target(path);
    let path = resolved.as_path();

    if let Err(source) = rename(tmp, path) {
        return Err(AppError::IoContext {
            context: tr!(
                "原子替换失败: {} -> {}",
                "Couldn’t replace the file: {} -> {}",
                tmp.display(),
                path.display()
            ),
            source,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_atomic_write_replaces_existing_file(dir: &Path) {
        let path = dir.join("atomic-write-contract.json");
        std::fs::write(&path, b"old contents").unwrap();

        atomic_write(&path, b"new contents").unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"new contents");
        let tmp_prefix = "atomic-write-contract.json.tmp.";
        let leftovers: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(tmp_prefix))
            .map(|entry| entry.path())
            .collect();
        assert!(
            leftovers.is_empty(),
            "temporary files remain: {leftovers:?}"
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn atomic_write_replaces_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        assert_atomic_write_replaces_existing_file(dir.path());
    }

    #[test]
    fn a_failed_replace_keeps_the_staged_file_for_recovery() {
        let dir = tempfile::tempdir().unwrap();
        // 目标是个非空目录：替换一定失败。
        let path = dir.path().join("target");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("occupied"), b"x").unwrap();
        let staged = stage_write(&path, b"new contents", Some(0o600), false).unwrap();
        let tmp = staged.tmp_path().to_path_buf();

        assert!(commit_staged(&tmp, &path).is_err());
        assert_eq!(std::fs::read(&tmp).unwrap(), b"new contents");

        // 一次性的原子写不留临时文件。
        assert!(staged.commit().is_err());
        assert!(!tmp.exists());
    }

    #[test]
    fn a_denied_replacement_is_retried_three_times() {
        use std::io::{Error, ErrorKind};
        let run = |enabled: bool, kind: ErrorKind, failures: usize| {
            let mut calls = 0;
            let result = retry_denied(enabled, || {
                calls += 1;
                if calls > failures {
                    Ok(())
                } else {
                    Err(Error::from(kind))
                }
            });
            (calls, result.is_ok())
        };
        assert_eq!(run(true, ErrorKind::PermissionDenied, 3), (4, true));
        assert_eq!(run(true, ErrorKind::PermissionDenied, 9), (4, false));
        assert_eq!(run(true, ErrorKind::NotFound, 9), (1, false));
        assert_eq!(run(false, ErrorKind::PermissionDenied, 9), (1, false));
    }

    /// dotfiles 用户把 settings.json 等配置软链到别的目录（#6764 / #9283）：原子写要
    /// 写透到链接指向的文件，链接本身保留，临时文件建在目标旁边、不留残留。
    #[cfg(unix)]
    #[test]
    fn atomic_write_writes_through_symlinks_and_keeps_them() {
        let dir = tempfile::tempdir().unwrap();
        let dotfiles = dir.path().join("dotfiles");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&dotfiles).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let real = dotfiles.join("settings.json");
        std::fs::write(&real, b"old contents").unwrap();
        // 相对链接 + 两跳：home/settings.json -> home/hop.json -> ../dotfiles/settings.json
        let hop = home.join("hop.json");
        let link = home.join("settings.json");
        std::os::unix::fs::symlink("../dotfiles/settings.json", &hop).unwrap();
        std::os::unix::fs::symlink("hop.json", &link).unwrap();

        atomic_write_private(&link, b"new contents").unwrap();

        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(std::fs::symlink_metadata(&hop)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&real).unwrap(), b"new contents");
        for d in [&dotfiles, &home] {
            let leftovers: Vec<_> = std::fs::read_dir(d)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
                .filter(|name| name.contains(".tmp."))
                .collect();
            assert!(
                leftovers.is_empty(),
                "temporary files remain: {leftovers:?}"
            );
        }

        // 写入引擎的两步写（以及崩溃前滚）拿的也是链接路径。
        let staged = stage_write(&link, b"engine contents", None, false).unwrap();
        assert_eq!(
            staged.tmp_path().parent().unwrap().canonicalize().unwrap(),
            dotfiles.canonicalize().unwrap()
        );
        let tmp = staged.tmp_path().to_path_buf();
        commit_staged(&tmp, &link).unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&real).unwrap(), b"engine contents");
    }

    /// 链接所在目录本身是目录软链、相对目标带 `..` 时，`..` 要按真实目录回退。
    #[cfg(unix)]
    #[test]
    fn symlink_parent_dir_is_resolved_before_walking_up() {
        let dir = tempfile::tempdir().unwrap();
        let sync = dir.path().join("sync");
        let real_dir = sync.join("claude");
        std::fs::create_dir_all(&real_dir).unwrap();
        let real = sync.join("settings.json");
        std::fs::write(&real, b"old").unwrap();
        std::os::unix::fs::symlink("../settings.json", real_dir.join("settings.json")).unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::os::unix::fs::symlink(&real_dir, home.join(".claude")).unwrap();
        let link = home.join(".claude").join("settings.json");

        assert_eq!(resolve_symlink_target(&link), real.canonicalize().unwrap());
        atomic_write(&link, b"new").unwrap();
        assert_eq!(std::fs::read(&real).unwrap(), b"new");

        // 目标里先经过一个目录软链再回退：`sub/../other.json`，sub -> sync/claude。
        let other = sync.join("other.json");
        std::fs::write(&other, b"old").unwrap();
        std::os::unix::fs::symlink(&real_dir, home.join("sub")).unwrap();
        let link2 = home.join("other.json");
        std::os::unix::fs::symlink("sub/../other.json", &link2).unwrap();
        assert_eq!(
            resolve_symlink_target(&link2),
            other.canonicalize().unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_creates_the_target_of_a_dangling_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.json");
        let link = dir.path().join("link.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        atomic_write(&link, b"contents").unwrap();

        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&real).unwrap(), b"contents");
    }
}
