//! 各来源的测试共用的部分，以及汇总、名称与扫描线程的测试。
//!
//! 记录写在临时文件夹中，进程取自 [`Machine`]；测试不触及真实的进程与本机的记录。

use super::process::{is_command, option};
use super::*;
use crate::sys::demo::{FakeProcess, Machine};
use crate::sys::Read;
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// 临时文件夹，用毕删除
pub struct Place(PathBuf);

impl Place {
    pub fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("sessions-helper-sources-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        Place(folder)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for Place {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

pub fn now() -> Millis {
    crate::demo::now()
}

pub fn write(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

pub fn append(path: &Path, content: &str) {
    OpenOptions::new().append(true).open(path).unwrap().write_all(content.as_bytes()).unwrap();
}

/// 一行 JSON
pub fn row(value: Value) -> String {
    value.to_string() + "\n"
}

/// 修改时间，相对现在的秒数
pub fn modified(path: &Path, offset: f64) {
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_millis((now() + (offset * 1000.0) as Millis) as u64);
    File::options().write(true).open(path).unwrap().set_modified(at).unwrap();
}

/// 已运行 age 秒的虚构进程
pub fn process(pid: u32, parent: Option<u32>, name: &str, age: i64) -> FakeProcess {
    let mut process = FakeProcess::new(pid, parent, name);
    process.info.started_at = now() - age * 1000;
    process
}

pub fn with_arguments(mut process: FakeProcess, arguments: &[&str]) -> FakeProcess {
    process.arguments = Read::Value(arguments.iter().map(|argument| argument.to_string()).collect());
    process
}

pub fn with_environment(mut process: FakeProcess, names: &[(&str, &str)]) -> FakeProcess {
    process.environment = Read::Value(names.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect());
    process
}

pub trait Add {
    fn add(&self, process: FakeProcess);
    fn end(&self, pid: u32);
    /// 进程以可写方式打开这些文件
    fn hold(&self, pid: u32, files: &[PathBuf]);
}

impl Add for Machine {
    fn add(&self, process: FakeProcess) {
        self.processes.lock().unwrap().push(process);
    }
    fn end(&self, pid: u32) {
        self.processes.lock().unwrap().retain(|process| process.info.key.pid != pid);
    }
    fn hold(&self, pid: u32, files: &[PathBuf]) {
        self.processes.lock().unwrap().iter_mut().find(|process| process.info.key.pid == pid).unwrap().writable = Read::Value(files.to_vec());
    }
}

/// 以此刻的进程扫描一次
pub fn scan(source: &mut impl Source, machine: &Machine, now: Millis) -> Vec<Session> {
    use crate::sys::Processes;
    source.sessions(&Table::new(machine.list()), now)
}

/// 模型与 effort 的原名
pub fn usage(usage: &ModelUse) -> (Option<&str>, Option<&str>) {
    (usage.model.as_deref(), usage.effort.as_deref())
}

fn session(id: &str, state: Activity) -> Session {
    Session {
        id: id.into(),
        tool: Tool::Claude,
        pid: 1,
        name: id.into(),
        raw_name: id.into(),
        state,
        label: label(state),
        state_since: None,
        usage: model_use(None, None),
        ultracode: false,
        commands: 0,
        services: 0,
        reason: None,
        openable: false,
        workflows: vec![],
        agents: vec![],
        cloud: vec![],
        process: None,
        link: None,
        waiting_for: None,
    }
}

// ───────────── 汇总 ─────────────

#[test]
fn same_as_the_original() {
    for (values, name) in crate::usage::format::tests::cases("modelName") {
        assert_eq!(model_name(values[0].as_str()), name, "{values:?}");
    }
    let demo = crate::demo::sessions();
    assert_eq!(summary(&demo.sessions), demo.summary);
}

#[test]
fn titles_and_reasons() {
    assert_eq!(title("<USER_REQUEST>\n  正文 \n第二行</USER_REQUEST>附加").as_deref(), Some("正文"));
    assert_eq!(title(" \r\n\n"), None);
    assert_eq!(title(&"图".repeat(80)).unwrap(), "图".repeat(80));
    assert_eq!(title(&"图".repeat(81)).unwrap(), "图".repeat(80) + "…");
    for (path, name) in [("/demo/space/", Some("space")), (r"C:\Users\x\项目", Some("项目")), ("/", None), ("", None)] {
        assert_eq!(last_component(path).as_deref(), name, "{path}");
    }
    let reason = |raw| wait_reason(Activity::Waiting, raw);
    assert_eq!(reason(Some("Input needed")), Some(WaitReason::Question));
    assert_eq!(reason(Some("request_user_input")), Some(WaitReason::Question));
    assert_eq!(reason(Some("approve Bash")), Some(WaitReason::Permission));
    assert_eq!(reason(Some("exec_approval_request")), Some(WaitReason::Permission));
    assert_eq!(reason(None), Some(WaitReason::Other));
    assert_eq!(wait_reason(Activity::Busy, Some("permission")), None);
}

#[test]
fn hidden_sessions_are_kept_apart() {
    // 隐藏的会话不显示、不计数，但单独保留以判断进程归属；按中文原文匹配，与显示的语言无关
    let mut settings = crate::settings::defaults();
    settings.sessions.hidden = vec!["乙".into()];
    let mut second = session("乙", Activity::Busy);
    second.name = "B".into();
    let snapshot = scanner::arrange(vec![session("甲", Activity::Busy), second], &settings);
    let names = |sessions: &[Session]| sessions.iter().map(|session| session.raw_name.clone()).collect::<Vec<_>>();
    assert_eq!((names(&snapshot.sessions), names(&snapshot.hidden)), (vec!["甲".to_string()], vec!["乙".to_string()]));
    assert_eq!(summary(&snapshot.sessions).running, 1);
}

#[test]
fn orders() {
    let agent = Agent { id: "x".into(), title: "x".into(), phase: None, usage: model_use(None, None), started_at: None, last_activity: None, parent: None, depth: 0, outcome: None, ended_at: None };
    let mut all = vec![session("b10", Activity::Idle), session("b9", Activity::Idle), session("c", Activity::Waiting), session("a", Activity::Busy)];
    (all[0].state_since, all[1].state_since) = (Some(5), Some(9));
    all[0].agents = vec![agent];
    let mut order = |order| {
        scanner::sort(&mut all, order);
        all.iter().map(|session| session.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(order(SessionOrder::State), ["a", "c", "b9", "b10"]);
    assert_eq!(order(SessionOrder::Name), ["a", "b9", "b10", "c"]);
    assert_eq!(order(SessionOrder::Agents), ["b10", "a", "b9", "c"]);
    assert_eq!(order(SessionOrder::Recent), ["b9", "b10", "a", "c"]);
}

/// 只开启 Claude Code，或全部关闭
fn tools(claude: bool, folder: &Path) -> ToolOptions {
    let mut all = serde_json::to_value(&crate::settings::defaults().tools).unwrap();
    for (_, on) in all.as_object_mut().unwrap() {
        if on.is_boolean() {
            *on = false.into();
        }
    }
    (all["claude"], all["claudeFolder"]) = (claude.into(), folder.to_string_lossy().into());
    serde_json::from_value(all).unwrap()
}

#[test]
fn sources_follow_the_settings() {
    let system = Machine::new().system();
    let mut scanner = Scanner::new(&system);
    let mut settings = crate::settings::defaults();
    let place = Place::new();
    settings.tools = tools(false, &place);
    assert_eq!(scanner.scan(&settings, now()), Snapshot::default());
    // 指定数据文件夹后，从该处读取；进程不存在的会话不列出
    settings.tools.claude = true;
    let machine = Machine::new();
    machine.add(process(7, None, "claude", 60));
    let mut scanner = Scanner::new(&machine.clone().system());
    write(&place.join("sessions/7.json"), row(json!({ "sessionId": "one", "pid": 7, "name": "甲", "status": "busy", "startedAt": now() })));
    write(&place.join("sessions/8.json"), row(json!({ "sessionId": "two", "pid": 8, "name": "乙", "status": "busy", "startedAt": now() })));
    assert_eq!(scanner.scan(&settings, now()).sessions.iter().map(|session| session.id.as_str()).collect::<Vec<_>>(), ["one"]);
    settings.tools.claude = false;
    assert!(scanner.scan(&settings, now()).sessions.is_empty(), "关闭后不再读取");
}

#[test]
fn scans_repeatedly_and_after_changes() {
    let (place, machine) = (Place::new(), Machine::new());
    let mut app = crate::settings::defaults();
    app.tools = tools(true, &place);
    app.panel.refresh_seconds = 60;
    let store = Arc::new(Store::memory(app, crate::settings::usage_defaults()));
    let (sender, received) = std::sync::mpsc::channel();
    let sessions = Sessions::start(&machine.clone().system(), store.clone(), move |snapshot| drop(sender.send(snapshot)));
    let next = || received.recv_timeout(Duration::from_secs(20)).expect("没有再次扫描");
    assert!(next().sessions.is_empty());
    let state = sessions.state().borrow().clone();
    assert!(state.loaded && state.revision == 1, "首次扫描后即使没有会话也标明已载入");
    // 设置改变后不等到时限即再次扫描
    machine.add(process(7, None, "claude", 60));
    write(&place.join("sessions/7.json"), row(json!({ "sessionId": "one", "pid": 7, "hostSessionId": "local_1", "status": "waiting", "waitingFor": "permission", "startedAt": now() })));
    store.update(|app, _| app.panel.width += 10).unwrap();
    assert_eq!(next().sessions.len(), 1);
    let state = sessions.state().borrow().clone();
    assert_eq!((state.revision, state.summary.waiting.len(), state.sessions[0].reason), (2, 1, Some(WaitReason::Permission)));
    assert_eq!(sessions.link("one").as_deref(), Some("claude://claude.ai/epitaxy/local_1"));
    assert_eq!((sessions.link("two"), sessions.cloud_link("session_x")), (None, None));
    // 释放后线程结束，不再扫描
    drop(sessions);
    store.update(|app, _| app.panel.width += 10).unwrap();
    assert!(received.recv_timeout(Duration::from_secs(5)).is_err());
}

// ───────────── 进程 ─────────────

#[test]
fn commands_are_recognised() {
    let machine = Machine::new();
    let session = [("CLAUDE_CODE_SESSION_ID", "s"), ("CLAUDE_CODE_CHILD_SESSION", "1")];
    let decide = |process: FakeProcess| is_command(&*{ machine.processes.lock().unwrap().clear(); machine.add(process.clone()); machine.clone() }, &process.info, now());
    for argument in ["source /home/x/.claude/shell-snapshots/snapshot-bash-1.sh && ls", r"source C:\x\shell-snapshots\snapshot-bash-1.sh", "echo __CLAUDE_CC_RETURN_TO"] {
        assert_eq!(decide(with_arguments(process(1, None, "bash", 0), &["bash", "-c", argument])), Some(true), "{argument}");
    }
    // PowerShell 没有环境快照，凭环境变量；钩子同样带有标记，但很短
    assert_eq!(decide(with_environment(process(1, None, "pwsh", 1), &session)), None);
    assert_eq!(decide(with_environment(process(1, None, "pwsh", 4), &session)), Some(true));
    assert_eq!(decide(with_environment(process(1, None, "node", 4), &session[..1])), Some(false), "没有标记的是 MCP 服务一类");
    let mut denied = process(1, None, "pwsh", 4);
    denied.environment = Read::Denied;
    assert_eq!(decide(denied), Some(false), "读不到环境的不算命令");
    assert_eq!(decide(with_arguments(process(1, None, "node", 0), &["claude"])), None, "刚启动时参数可能还是上级的");
    // 没有独立进程会话的，是 claude 自身使用的程序
    let mut inside = with_environment(process(5, None, "git", 9), &session);
    inside.info.group = Some(1);
    assert_eq!(decide(inside.clone()), Some(false));
    inside.info.group = Some(5);
    assert_eq!(decide(inside), Some(true));
}

#[test]
fn options_in_arguments() {
    let find = |arguments: &[&str]| option(&arguments.iter().map(|argument| argument.to_string()).collect::<Vec<_>>(), "effort");
    assert_eq!(find(&["agy", "--effort", "high"]).as_deref(), Some("high"));
    assert_eq!(find(&["agy", "-effort=low", "--effort=max"]).as_deref(), Some("max"));
    assert_eq!(find(&["agy", "--efforts", "x", "effort", "--effort"]), None);
}

#[test]
fn families() {
    let machine = Machine::new();
    for (pid, parent) in [(1, None), (2, Some(1)), (3, Some(2)), (4, Some(9)), (5, Some(5))] {
        machine.add(process(pid, parent, "x", 9));
    }
    use crate::sys::Processes;
    let table = Table::new(machine.list());
    assert_eq!((table.family(1), table.family(5), table.children(9).count()), (vec![1, 2, 3], vec![5], 1));
}

// ───────────── 文件 ─────────────

mod files {
    use super::*;
    use crate::sources::transcript::*;

    #[test]
    fn times() {
        for (text, millis) in [
            ("2026-12-22T12:36:01.295Z", 1_797_942_961_295),
            ("2026-12-22 12:36:01.295357+00:00", 1_797_942_961_295),
            ("2026-12-22T20:36:01.295+08:00", 1_797_942_961_295),
            ("2026-12-22 12:36:01", 1_797_942_961_000),
            ("2026-12-22 12:36:01.295357 +0000 UTC", 1_797_942_961_000),
        ] {
            assert_eq!(iso(text), Some(millis), "{text}");
        }
        for text in ["", "2026-12-22", "2026-13-22 12:36:01", "二〇二六年十二月二十二日 12:36"] {
            assert_eq!(iso(text), None, "{text}");
        }
        // 正文中引用的不取
        assert_eq!(stated(r#"{"text":"\"timestamp\":\"2020-01-01T00:00:00Z\"","timestamp":"2026-12-22T12:36:01.295Z"}"#), Some(1_797_942_961_295));
    }

    #[test]
    fn complete_lines() {
        assert_eq!(lines("甲\n\n乙\n丙".as_bytes(), false), (vec!["甲", "乙"], 9));
        assert_eq!(lines("甲\n乙\n".as_bytes(), true), (vec!["乙"], 8));
        assert_eq!(lines("\n乙\n".as_bytes(), true), (vec!["乙"], 5), "恰好从一行的开头读起");
        assert_eq!(lines(b"a\n\xff\xfe\nb\n", false), (vec!["a", "b"], 7), "不是 UTF-8 的行略去");
        assert_eq!(lines(b"abc", false), (vec![], 0));
    }

    #[test]
    fn replaced_files_are_noticed() {
        #[derive(Default)]
        struct All(Vec<String>);
        impl Record for All {
            fn take(&mut self, line: &str) {
                self.0.push(line.into());
            }
        }
        let place = Place::new();
        let path = place.join("a");
        let (mut follower, mut all) = (Follower::default(), All::default());
        let mut update = || {
            let stamp = Stamp::of(&path).unwrap();
            let replaced = follower.replaced(&stamp);
            all.0.clear();
            follower.tail(&path, &stamp, &mut all);
            (replaced, all.0.join("|"))
        };
        write(&path, "一\n二\n三");
        assert_eq!(update(), (true, "一|二".into()));
        append(&path, "续\n");
        assert_eq!(update(), (false, "三续".into()));
        assert_eq!(update(), (false, String::new()));
        write(&path, "短\n");
        assert_eq!(update(), (true, "短".into()), "被截短");
        // 改名替换：内容更长，但已是另一份文件
        write(&place.join("b"), "另一份文件，比先前的长\n");
        fs::rename(place.join("b"), &path).unwrap();
        assert_eq!(update(), (true, "另一份文件，比先前的长".into()));
    }
}
