//! 读写数据文件夹中的小文件。

use serde_json::Value;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 应用所用的位置。演示与测试时 data 不存在，也不读写
#[derive(Clone, Debug)]
pub struct Paths {
    /// 数据文件夹（DESIGN.md 第 4.1 节）
    pub data: PathBuf,
    /// 随附的手机页面
    pub phone: PathBuf,
    /// 当前用户的家目录
    pub home: PathBuf,
}

impl Paths {
    pub fn demo() -> Self {
        Paths { data: PathBuf::new(), phone: phone_pages(None), home: PathBuf::from(if cfg!(windows) { r"C:\Users\demo" } else { "/home/demo" }) }
    }
}

/// 随附的手机页面：resources 为安装后的资源文件夹；从源码运行时没有随附的，用仓库中的
pub fn phone_pages(resources: Option<PathBuf>) -> PathBuf {
    let folder = resources.map(|folder| folder.join("phone")).unwrap_or_default();
    // 发布构建中不写入本机的路径
    #[cfg(debug_assertions)]
    if !folder.join("index.html").is_file() {
        return Path::new(env!("CARGO_MANIFEST_DIR")).join("../../phone");
    }
    folder
}

/// 先写入旁边的临时文件再改名，不会留下写到一半的内容。Unix 上只允许本用户读写。
pub fn replace(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let folder = path.parent().filter(|folder| !folder.as_os_str().is_empty());
    if let Some(folder) = folder {
        fs::create_dir_all(folder)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".partial");
    let partial = path.with_file_name(name);
    // 可能是上次中断时留下的，其权限未必正确，因此不沿用
    let _ = fs::remove_file(&partial);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&partial).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    let result = written.and_then(|()| rename(&partial, path));
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

/// Windows 上目标正被杀毒或同步软件读取时会短暂失败，因此稍候再试
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    for wait in [20, 80, 200] {
        match fs::rename(from, to) {
            Err(error) if cfg!(windows) && error.kind() == ErrorKind::PermissionDenied => std::thread::sleep(Duration::from_millis(wait)),
            result => return result,
        }
    }
    fs::rename(from, to)
}

/// 解读 JSON。Windows 的记事本与 PowerShell 可能在文件开头加上字节顺序标记，而 serde_json 不接受，因此先去掉
pub fn json(data: &[u8]) -> Option<Value> {
    serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data)).ok()
}

/// 顶层须为对象；不存在、读不到或不是 JSON 时为 None
pub fn object(path: &Path) -> Option<serde_json::Map<String, Value>> {
    match json(&fs::read(path).ok()?)? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// 内容无法识别的文件改名保留，不直接覆盖
pub fn set_aside(path: &Path) {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".damaged");
    let _ = fs::rename(path, path.with_file_name(name));
}

/// `~`、`~/…` 与 `~\…` 换为家目录
pub fn expand(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with(['/', '\\']) => home.join(&rest[1..]),
        _ => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_whole_files() {
        let folder = std::env::temp_dir().join(format!("sessions-helper-files-{}", uuid::Uuid::new_v4()));
        let path = folder.join("inner/a.json");
        replace(&path, b"{\"a\":1}").unwrap();
        replace(&path, b"{\"a\":2}").unwrap();
        assert_eq!(object(&path).unwrap()["a"], 2);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::write(&path, "\u{feff}{\"a\":3}").unwrap();
        assert_eq!(object(&path).unwrap()["a"], 3, "开头有字节顺序标记的");
        set_aside(&path);
        assert!(object(&path).is_none() && path.with_file_name("a.json.damaged").exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn pages_are_found_when_run_from_source() {
        assert!(phone_pages(None).join("app.js").is_file());
    }

    #[test]
    fn home_is_expanded() {
        let home = Path::new("/home/x");
        assert_eq!(expand("~/a", home), home.join("a"));
        assert_eq!(expand("~", home), home);
        assert_eq!(expand("~a/b", home), PathBuf::from("~a/b"));
        assert_eq!(expand("/a", home), PathBuf::from("/a"));
    }
}
