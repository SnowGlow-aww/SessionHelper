//! 演示与测试用的系统。[`Machine`] 是一台虚构的电脑：其中的进程由测试自行增减，暂停、结束等操作只改变这份清单，不触及真实的进程。

use super::*;
use crate::contract::{Choice, Permission};
use crate::t;

pub fn system() -> System {
    Machine::demo().system()
}

/// 虚构的进程。没有写明的一律为 `Missing`
#[derive(Clone, Debug)]
pub struct FakeProcess {
    pub info: ProcessInfo,
    pub arguments: Read<Vec<String>>,
    pub environment: Read<HashMap<String, String>>,
    pub folder: Read<PathBuf>,
    pub executable: Read<PathBuf>,
    pub application: Read<String>,
    pub writable: Read<Vec<PathBuf>>,
    pub listening: bool,
    pub windowed: bool,
    pub gpu: f64,
    /// 请求退出后仍不退出，须强制结束
    pub stubborn: bool,
}

impl FakeProcess {
    pub fn new(pid: u32, parent: Option<u32>, name: &str) -> Self {
        let info = ProcessInfo {
            key: ProcessKey { pid, started: u64::from(pid) },
            parent,
            group: None,
            name: name.into(),
            started_at: 0,
            cpu: 0,
            cpu_total: 0,
            memory: 0,
            committed: 0,
            paused: false,
            lowered: false,
            orphaned: parent.is_none(),
        };
        FakeProcess {
            info,
            arguments: Read::Missing,
            environment: Read::Missing,
            folder: Read::Missing,
            executable: Read::Missing,
            application: Read::Missing,
            writable: Read::Missing,
            listening: false,
            windowed: false,
            gpu: 0.0,
            stubborn: false,
        }
    }
}

/// 虚构的电脑。各字段可直接改动
pub struct Machine {
    pub processes: Mutex<Vec<FakeProcess>>,
    /// 各文件的持有者
    pub holders: Mutex<HashMap<PathBuf, Vec<ProcessKey>>>,
    /// 以下三项为假时，相应的方法返回 `None`
    pub knows_listening: Mutex<bool>,
    pub knows_windows: Mutex<bool>,
    pub knows_gpu: Mutex<bool>,
    pub abilities: Mutex<ControlAbilities>,
    pub load: Mutex<Load>,
    pub uptime: Mutex<Duration>,
    pub idle: Mutex<Option<Duration>>,
    pub locked: Mutex<Option<bool>>,
    pub frontmost: Mutex<Option<Option<Tool>>>,
    pub languages: Mutex<Vec<String>>,
    pub glass_block: Mutex<Option<GlassBlock>>,
    pub device: Mutex<String>,
    /// 先后发出与撤回的通知，以及最近的托盘内容，供测试核对
    pub notes: Mutex<Vec<Note>>,
    pub withdrawn: Mutex<Vec<String>>,
    pub tray: Mutex<Option<TrayContent>>,
}

impl Machine {
    pub fn new() -> Arc<Self> {
        Arc::new(Machine {
            processes: Mutex::default(),
            holders: Mutex::default(),
            knows_listening: Mutex::new(true),
            knows_windows: Mutex::new(true),
            knows_gpu: Mutex::new(true),
            abilities: Mutex::new(ControlAbilities { pause: true, intervene: true, graceful: true }),
            load: Mutex::new(Load { memory: 64 << 30, available: 40 << 30, swap: 0, percent: 38, level: PressureLevel::Normal }),
            uptime: Mutex::new(Duration::from_secs(86_400)),
            idle: Mutex::new(Some(Duration::ZERO)),
            locked: Mutex::new(Some(false)),
            frontmost: Mutex::new(Some(None)),
            languages: Mutex::new(vec!["zh-Hans-CN".into()]),
            glass_block: Mutex::default(),
            device: Mutex::new("Demo PC".into()),
            notes: Mutex::default(),
            withdrawn: Mutex::default(),
            tray: Mutex::default(),
        })
    }

    /// 演示数据中的进程
    pub fn demo() -> Arc<Self> {
        let machine = Self::new();
        for row in crate::demo::performance().rows {
            let root = row.processes.iter().find(|process| !process.is_command).map(|process| process.key.pid);
            for process in row.processes {
                let mut fake = FakeProcess::new(process.key.pid, root.filter(|root| *root != process.key.pid), &process.name);
                fake.info.key = process.key;
                (fake.info.memory, fake.info.committed, fake.info.paused) = (process.figures.memory, process.figures.memory, process.paused);
                fake.gpu = process.figures.gpu.unwrap_or_default();
                machine.processes.lock().unwrap().push(fake);
            }
        }
        machine
    }

    pub fn system(self: Arc<Self>) -> System {
        System { processes: self.clone(), control: self.clone(), host: self.clone(), tray: self.clone(), notifications: self }
    }

    fn read<T>(&self, key: ProcessKey, field: impl Fn(&FakeProcess) -> Read<T>) -> Read<T> {
        self.processes.lock().unwrap().iter().find(|process| process.info.key == key).map_or(Read::Missing, field)
    }

    /// 对仍在运行的各进程执行，返回实际生效的
    fn each(&self, keys: &[ProcessKey], work: impl Fn(&mut FakeProcess)) -> Vec<ProcessKey> {
        let mut processes = self.processes.lock().unwrap();
        keys.iter().filter(|key| processes.iter_mut().find(|process| process.info.key == **key).map(&work).is_some()).copied().collect()
    }
}

impl Processes for Machine {
    fn list(&self) -> Vec<ProcessInfo> {
        self.processes.lock().unwrap().iter().map(|process| process.info.clone()).collect()
    }
    fn arguments(&self, key: ProcessKey) -> Read<Vec<String>> {
        self.read(key, |process| process.arguments.clone())
    }
    fn environment(&self, key: ProcessKey, names: &[&str]) -> Read<HashMap<String, String>> {
        match self.read(key, |process| process.environment.clone()) {
            Read::Value(all) => Read::Value(all.into_iter().filter(|(name, _)| names.contains(&name.as_str())).collect()),
            other => other,
        }
    }
    fn folder(&self, key: ProcessKey) -> Read<PathBuf> {
        self.read(key, |process| process.folder.clone())
    }
    fn executable(&self, key: ProcessKey) -> Read<PathBuf> {
        self.read(key, |process| process.executable.clone())
    }
    fn application(&self, key: ProcessKey) -> Read<String> {
        self.read(key, |process| process.application.clone())
    }
    fn writable(&self, key: ProcessKey) -> Read<Vec<PathBuf>> {
        self.read(key, |process| process.writable.clone())
    }
    fn holders(&self, files: &[PathBuf]) -> HashMap<PathBuf, Vec<ProcessKey>> {
        self.holders.lock().unwrap().iter().filter(|(file, _)| files.contains(file)).map(|(file, keys)| (file.clone(), keys.clone())).collect()
    }
    fn listening(&self) -> Option<HashSet<u32>> {
        self.knows_listening.lock().unwrap().then(|| self.processes.lock().unwrap().iter().filter(|process| process.listening).map(|process| process.info.key.pid).collect())
    }
    fn windowed(&self) -> Option<HashSet<u32>> {
        self.knows_windows.lock().unwrap().then(|| self.processes.lock().unwrap().iter().filter(|process| process.windowed).map(|process| process.info.key.pid).collect())
    }
    fn gpu(&self) -> Option<HashMap<u32, f64>> {
        self.knows_gpu.lock().unwrap().then(|| self.processes.lock().unwrap().iter().map(|process| (process.info.key.pid, process.gpu)).collect())
    }
    /// 记录中的 start 与启动时间的数字相同即为同一个；domain 不为空且不是 demo 的不在本机
    fn matches_record(&self, key: ProcessKey, start: Option<&str>, domain: Option<&str>) -> Option<bool> {
        if domain.is_some_and(|domain| domain != "demo") {
            return Some(false);
        }
        start.map(|start| start == key.started.to_string())
    }
}

impl Control for Machine {
    fn exists(&self, key: ProcessKey) -> bool {
        self.processes.lock().unwrap().iter().any(|process| process.info.key == key)
    }
    fn is_paused(&self, key: ProcessKey) -> bool {
        self.processes.lock().unwrap().iter().any(|process| process.info.key == key && process.info.paused)
    }
    fn pause(&self, keys: &[ProcessKey]) -> Paused {
        let keys = if self.abilities.lock().unwrap().pause { self.each(keys, |process| process.info.paused = true) } else { vec![] };
        Paused { keys, holders: HashMap::new() }
    }
    fn resume(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        self.each(keys, |process| process.info.paused = false)
    }
    fn terminate(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        let done = self.each(keys, |process| process.info.paused = false);
        self.processes.lock().unwrap().retain(|process| process.stubborn || !done.contains(&process.info.key));
        done
    }
    fn force_quit(&self, keys: &[ProcessKey]) {
        self.processes.lock().unwrap().retain(|process| !keys.contains(&process.info.key));
    }
    fn lower_priority(&self, keys: &[ProcessKey]) -> Vec<ProcessKey> {
        self.each(keys, |process| process.info.lowered = true)
    }
    fn guard(&self, _list: &Path) -> bool {
        self.abilities.lock().unwrap().pause
    }
    fn abilities(&self) -> ControlAbilities {
        *self.abilities.lock().unwrap()
    }
}

impl Host for Machine {
    fn load(&self) -> Load {
        self.load.lock().unwrap().clone()
    }
    fn uptime(&self) -> Duration {
        *self.uptime.lock().unwrap()
    }
    fn idle(&self) -> Option<Duration> {
        *self.idle.lock().unwrap()
    }
    fn locked(&self) -> Option<bool> {
        *self.locked.lock().unwrap()
    }
    fn frontmost(&self) -> Option<Option<Tool>> {
        *self.frontmost.lock().unwrap()
    }
    fn languages(&self) -> Vec<String> {
        self.languages.lock().unwrap().clone()
    }
    fn glass_block(&self) -> Option<GlassBlock> {
        *self.glass_block.lock().unwrap()
    }
    fn device(&self) -> String {
        self.device.lock().unwrap().clone()
    }
    fn machine(&self) -> String {
        "demo".into()
    }
    fn application_icon(&self, _tool: Tool) -> Option<(String, Vec<u8>)> {
        None
    }
    fn can_open(&self, _scheme: &str) -> bool {
        true
    }
    fn firewall(&self, _ports: [u16; 2]) -> Firewall {
        Firewall::Open
    }
    fn open_firewall(&self, _ports: [u16; 2]) -> Result<(), String> {
        Ok(())
    }
}

impl Tray for Machine {
    fn kind(&self) -> TrayKind {
        TrayKind::Click
    }
    fn update(&self, content: TrayContent) {
        *self.tray.lock().unwrap() = Some(content);
    }
}

impl Notifications for Machine {
    fn state(&self) -> NotifyState {
        let sounds = [("im", t!("即时消息")), ("mail", t!("邮件")), ("reminder", t!("提醒")), ("sms", t!("短信"))];
        NotifyState { permission: Permission::Granted, can_open_settings: true, sounds: sounds.into_iter().map(|(value, title)| Choice { value: value.into(), title }).collect() }
    }
    fn post(&self, note: Note) {
        self.notes.lock().unwrap().push(note);
    }
    fn withdraw(&self, ids: &[String]) {
        self.withdrawn.lock().unwrap().extend_from_slice(ids);
    }
    fn open_settings(&self) {}
    fn play(&self, _sound: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_are_waited_for() {
        let ending = Ending::default();
        assert!(!ending.wait(Duration::from_millis(5)));
        let other = ending.clone();
        let worker = std::thread::spawn(move || other.finish());
        assert!(ending.wait(Duration::from_secs(5)));
        worker.join().unwrap();
    }

    #[test]
    fn fake_processes_follow_orders() {
        let machine = Machine::new();
        machine.processes.lock().unwrap().extend([FakeProcess::new(10, None, "claude"), FakeProcess::new(11, Some(10), "node")]);
        machine.processes.lock().unwrap()[1].stubborn = true;
        let (node, gone) = (ProcessKey { pid: 11, started: 11 }, ProcessKey { pid: 11, started: 12 });
        assert_eq!(machine.pause(&[node, gone]).keys, [node]);
        assert!(machine.is_paused(node) && !machine.is_paused(gone));
        assert_eq!(machine.terminate(&[node]), [node]);
        assert!(machine.exists(node) && !machine.is_paused(node));
        machine.force_quit(&[node]);
        assert!(!machine.exists(node) && machine.list().len() == 1);
        *machine.idle.lock().unwrap() = Some(Duration::from_secs(299));
        assert!(!machine.away());
        *machine.locked.lock().unwrap() = Some(true);
        assert!(machine.away());
        (*machine.locked.lock().unwrap(), *machine.idle.lock().unwrap()) = (None, None);
        assert!(machine.away());
    }
}
