//! 测试共用的部分：临时文件夹与虚构的进程。

use super::{Fixed, Host, Millis, Process, Reader, Session, View};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Deref;
use std::path::{Path, PathBuf};

/// 临时文件夹，代替家目录；释放时删除
pub struct Place(tempfile::TempDir);

impl Place {
    pub fn new() -> Self {
        Place(tempfile::tempdir().unwrap())
    }

    /// 写入文件，连同所在的文件夹一起建立
    #[allow(dead_code)]
    pub fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Deref for Place {
    type Target = Path;
    fn deref(&self) -> &Path {
        self.0.path()
    }
}

/// 虚构的进程。同一编号的内容可以改变，读取器的进度由测试持有，因此可以先后扫描多次
#[derive(Default)]
pub struct Machine {
    list: Vec<Fake>,
    fixed: Fixed,
}

struct Fake {
    process: Process,
    arguments: Vec<String>,
    folder: PathBuf,
    environment: HashMap<String, String>,
    writable: Vec<PathBuf>,
}

impl Machine {
    /// 名称取自首个参数的末段。writable 为以可写方式打开着的文件
    pub fn add(&mut self, pid: u32, arguments: &[&str], folder: &str, started: Millis, writable: Vec<PathBuf>) {
        let name = arguments[0].rsplit('/').next().unwrap().to_string();
        let process = Process { pid, parent: None, name, started };
        self.list.push(Fake { process, arguments: arguments.iter().map(|text| text.to_string()).collect(), folder: folder.into(), environment: HashMap::new(), writable });
    }

    pub fn set(&mut self, pid: u32, name: &str, value: &str) {
        self.find(pid).environment.insert(name.into(), value.into());
        self.fixed.clear();
    }

    #[allow(dead_code)]
    pub fn set_parent(&mut self, pid: u32, parent: u32) {
        self.find(pid).process.parent = Some(parent);
    }

    #[allow(dead_code)]
    pub fn remove(&mut self, pid: u32) {
        self.list.retain(|fake| fake.process.pid != pid);
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    fn find(&mut self, pid: u32) -> &mut Fake {
        self.list.iter_mut().find(|fake| fake.process.pid == pid).unwrap()
    }

    pub fn scan(&mut self, reader: &mut dyn Reader, home: &Path, now: Millis) -> Vec<Session> {
        let mut fixed = std::mem::take(&mut self.fixed);
        let view = View { now, home, host: self, list: self.processes(), fixed: RefCell::new(&mut fixed) };
        let found = reader.sessions(&view);
        drop(view);
        self.fixed = fixed;
        found
    }
}

impl Host for Machine {
    fn processes(&self) -> Vec<Process> {
        self.list.iter().map(|fake| fake.process.clone()).collect()
    }

    fn arguments(&self, pid: u32) -> Vec<String> {
        self.list.iter().find(|fake| fake.process.pid == pid).map(|fake| fake.arguments.clone()).unwrap_or_default()
    }

    fn environment(&self, pid: u32, names: &[&str]) -> HashMap<String, String> {
        let all = self.list.iter().find(|fake| fake.process.pid == pid).map(|fake| fake.environment.clone()).unwrap_or_default();
        all.into_iter().filter(|(name, _)| names.contains(&name.as_str())).collect()
    }

    fn folder(&self, pid: u32) -> Option<PathBuf> {
        self.list.iter().find(|fake| fake.process.pid == pid).map(|fake| fake.folder.clone())
    }

    fn holders(&self, files: &[PathBuf], among: &[u32]) -> HashMap<PathBuf, Vec<u32>> {
        let holds = |file: &PathBuf| self.list.iter().filter(|fake| among.contains(&fake.process.pid) && fake.writable.contains(file)).map(|fake| fake.process.pid).collect::<Vec<_>>();
        files.iter().map(|file| (file.clone(), holds(file))).filter(|(_, pids)| !pids.is_empty()).collect()
    }
}
