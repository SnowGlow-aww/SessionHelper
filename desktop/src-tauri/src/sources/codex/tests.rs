use super::super::tests::*;
use super::super::transcript::testing::bytes_read;
use super::*;
use crate::sys::demo::{FakeProcess, Machine};
use serde_json::json;

const CODEX: u32 = 300;

/// 在临时文件夹中搭出 Codex 的记录，由虚构的进程持有
struct World {
    place: Place,
    machine: Arc<Machine>,
    source: CodexSource,
}

impl World {
    /// 所属进程已运行十秒
    fn new() -> Self {
        let (place, machine) = (Place::new(), Machine::new());
        machine.add(process(CODEX, None, "codex", 10));
        World { source: CodexSource::with(machine.clone(), place.join("codex")), place, machine }
    }

    fn home(&self) -> PathBuf {
        self.place.join("codex")
    }

    fn path(&self, n: u32) -> PathBuf {
        self.home().join("sessions/2026/12/22").join(format!("rollout-2026-12-22T10-00-00-{}.jsonl", thread(n)))
    }

    /// 写出记录并由进程持有
    fn open(&self, files: &[(u32, String)]) {
        for (n, content) in files {
            write(&self.path(*n), content);
        }
        self.machine.hold(CODEX, &files.iter().map(|(n, _)| self.path(*n)).collect::<Vec<_>>());
    }

    fn append(&self, n: u32, content: &str) {
        append(&self.path(n), content);
    }

    fn all(&mut self, later: i64) -> Vec<Session> {
        scan(&mut self.source, &self.machine, now() + later * 1000)
    }

    fn find(&mut self, n: u32) -> Option<Session> {
        self.all(0).into_iter().find(|session| session.id == thread(n))
    }

    /// 十秒之后的状态
    fn soon(&mut self, n: u32) -> Session {
        self.all(10).into_iter().find(|session| session.id == thread(n)).unwrap()
    }

    fn state(&mut self, n: u32) -> Activity {
        self.find(n).unwrap().state
    }

    fn model(&mut self, n: u32) -> (Option<String>, Option<String>) {
        let used = self.find(n).unwrap().usage;
        (used.model, used.effort)
    }
}

fn some(model: &str, effort: &str) -> (Option<String>, Option<String>) {
    (Some(model.into()), Some(effort.into()))
}

fn thread(n: u32) -> String {
    format!("019f0000-0000-7000-8000-{n:012}")
}

/// 记录中各字段的次序与实际一致：类型总在最前。offset 为相对现在的秒数
fn at(offset: f64, kind: &str, payload: &str) -> String {
    let time = chrono::DateTime::from_timestamp_millis(now() + (offset * 1000.0) as i64).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    format!("{{\"timestamp\":\"{time}\",\"ordinal\":1,\"type\":\"{kind}\",\"payload\":{{{payload}}}}}\n")
}

fn line(kind: &str, payload: &str) -> String {
    at(0.0, kind, payload)
}

fn meta_from(n: u32, source: &str, extra: &str) -> String {
    let id = thread(n);
    line("session_meta", &format!("\"id\":\"{id}\",\"timestamp\":\"2026-12-22T02:00:00.000Z\",\"cwd\":\"/demo/project{n}\",\"originator\":\"codex_cli_rs\",\"source\":{source}{extra}"))
}

fn meta(n: u32) -> String {
    meta_from(n, "\"cli\"", "")
}

fn context_with(model: &str, effort: &str, policy: &str, reviewer: &str) -> String {
    line("turn_context", &format!("\"turn_id\":\"t\",\"approval_policy\":\"{policy}\",\"approvals_reviewer\":\"{reviewer}\",\"model\":\"{model}\",\"effort\":\"{effort}\""))
}

fn context(model: &str, effort: &str) -> String {
    context_with(model, effort, "on-request", "user")
}

fn event(kind: &str, rest: &str) -> String {
    line("event_msg", &format!("\"type\":\"{kind}\"{rest}"))
}

fn begin(turn: &str) -> String {
    begin_at(0.0, turn)
}

fn begin_at(offset: f64, turn: &str) -> String {
    at(offset, "event_msg", &format!("\"type\":\"task_started\",\"turn_id\":\"{turn}\""))
}

fn finish(turn: &str) -> String {
    event("task_complete", &format!(",\"turn_id\":\"{turn}\""))
}

fn abort(turn: &str) -> String {
    event("turn_aborted", &format!(",\"turn_id\":\"{turn}\""))
}

fn call_at(offset: f64, id: &str, name: &str, arguments: serde_json::Value) -> String {
    at(offset, "response_item", &format!("\"type\":\"function_call\",\"name\":\"{name}\",\"arguments\":{},\"call_id\":\"{id}\"", json!(arguments.to_string())))
}

fn call(id: &str, name: &str, arguments: serde_json::Value) -> String {
    call_at(0.0, id, name, arguments)
}

fn output(id: &str) -> String {
    line("response_item", &format!("\"type\":\"function_call_output\",\"call_id\":\"{id}\",\"output\":\"ok\""))
}

fn escalated() -> serde_json::Value {
    json!({ "sandbox_permissions": "require_escalated" })
}

fn database(path: &Path, sql: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    rusqlite::Connection::open(path).unwrap().execute_batch(sql).unwrap();
}

#[test]
fn turns() {
    let mut world = World::new();
    world.open(&[(1, meta(1) + &begin("a") + &context("gpt-5-codex", "high") + &event("token_count", ""))]);
    let found = world.find(1).unwrap();
    assert_eq!((found.state, found.name.as_str(), found.pid), (Activity::Busy, "project1", CODEX), "进行中的一轮；没有名称时取文件夹名");
    assert_eq!(usage(&found.usage), (Some("gpt-5-codex"), Some("high")));
    assert!(!found.openable && found.state_since.is_some());
    world.append(1, &finish("a"));
    assert_eq!(world.state(1), Activity::Idle, "一轮结束后为空闲");
    world.append(1, &(begin("b") + &abort("b")));
    assert_eq!(world.state(1), Activity::Idle, "中断的一轮");
    world.append(1, &(begin("c") + &abort("b")));
    assert_eq!(world.state(1), Activity::Busy, "上一轮迟到的结束记录不影响新的一轮");
    world.append(1, &event("thread_settings_applied", &format!(",\"thread_id\":\"{}\",\"thread_settings\":{{\"model\":\"gpt-6-astra\",\"reasoning_effort\":\"low\"}}", thread(1))));
    assert_eq!(world.model(1), some("gpt-6-astra", "low"), "更改设置后更新");
    world.append(1, &event("thread_settings_applied", &format!(",\"thread_id\":\"{}\",\"thread_settings\":{{\"model\":\"gpt-5\"}}", thread(9))));
    assert_eq!(world.model(1), some("gpt-6-astra", "low"), "忽略复制自其他会话的设置");
    let line = finish("c");
    let (first, rest) = line.split_at(line.len() - 10);
    world.append(1, first);
    assert_eq!(world.state(1), Activity::Busy, "未写完的一行暂不处理");
    world.append(1, rest);
    assert_eq!(world.state(1), Activity::Idle, "该行写完后生效");
    world.machine.end(CODEX);
    assert!(world.all(0).is_empty(), "进程退出后会话不再显示");
}

#[test]
fn session_names() {
    let mut world = World::new();
    world.open(&[(1, meta(1) + &begin("a") + &context("gpt-5-codex", "high") + &event("user_message", ",\"message\":\"首条\"")), (2, meta(2)), (3, meta(3))]);
    assert_eq!(world.find(1).unwrap().name, "首条");
    write(&world.home().join("session_index.jsonl"), row(json!({ "id": thread(1), "thread_name": "旧名" })) + &row(json!({ "id": thread(1), "thread_name": "新名" })) + "{\"id\":");
    assert_eq!(world.find(1).unwrap().name, "新名", "名称索引以最后一条为准");
    let sql = format!(
        "CREATE TABLE threads (id TEXT PRIMARY KEY, title TEXT, model TEXT, reasoning_effort TEXT, name TEXT);
         INSERT INTO threads VALUES ('{}', '首条消息', 'gpt-5', 'medium', '数据库中的名称'), ('{}', '只有标题', 'gpt-5.6-sol', 'xhigh', NULL)",
        thread(1),
        thread(2)
    );
    database(&world.home().join("state_5.sqlite"), &sql);
    database(&world.home().join("state_4.sqlite"), &format!("CREATE TABLE threads (id TEXT, name TEXT); INSERT INTO threads VALUES ('{}', '旧版本的数据库')", thread(1)));
    let found = world.all(60);
    let of = |n| found.iter().find(|session| session.id == thread(n)).unwrap();
    assert_eq!((of(1).name.as_str(), usage(&of(1).usage)), ("数据库中的名称", (Some("gpt-5-codex"), Some("high"))));
    assert_eq!((of(2).name.as_str(), usage(&of(2).usage)), ("只有标题", (Some("gpt-5.6-sol"), Some("xhigh"))), "记录中没有时取自状态数据库");
    assert_eq!(of(3).name, "project3");
    // 没有任何名称可用时，取进程所在的文件夹
    world.open(&[(4, "{\"timestamp\":".into())]);
    world.machine.processes.lock().unwrap()[0].folder = Read::Value("/demo/别处".into());
    let found = world.find(4).unwrap();
    assert_eq!((found.name.as_str(), found.state), ("别处", Activity::Idle), "不完整的记录不影响扫描");
}

#[test]
fn left_by_an_earlier_process() {
    let mut world = World::new();
    world.open(&[(2, meta(2) + &begin_at(-3600.0, "a") + &call_at(-3600.0, "x", "exec_command", escalated()))]);
    assert_eq!(world.state(2), Activity::Idle, "上个进程遗留的一轮不算运行中");
}

#[test]
fn waiting_for_approval() {
    let mut world = World::new();
    world.open(&[(3, meta(3) + &begin("a") + &context("gpt-5-codex", "high") + &call("x", "exec_command", escalated()))]);
    assert_eq!(world.state(3), Activity::Busy, "刚发出的调用不视为等待");
    assert_eq!((world.soon(3).state, world.soon(3).reason), (Activity::Waiting, Some(WaitReason::Permission)), "等待批准");
    world.append(3, &output("x"));
    assert_eq!(world.soon(3).state, Activity::Busy, "批准后恢复运行");
    world.append(3, &call("y", "exec_command", json!({ "cmd": "make" })));
    assert_eq!(world.soon(3).state, Activity::Busy, "无需批准的命令不算等待");
    world.append(3, &(output("y") + &call("q", "request_user_input", json!({}))));
    let found = world.find(3).unwrap();
    assert_eq!((found.state, found.reason), (Activity::Waiting, Some(WaitReason::Question)), "向用户提问");
    let script = line("response_item", "\"type\":\"custom_tool_call\",\"call_id\":\"s\",\"name\":\"exec\",\"input\":\"await run({sandbox_permissions: 'require_escalated'})\"")
        + &line("response_item", "\"type\":\"custom_tool_call_output\",\"call_id\":\"s\",\"output\":\"Script running with cell ID 7\"");
    world.append(3, &(output("q") + &script + &call("w", "wait", json!({ "cell_id": "7" }))));
    assert_eq!(world.soon(3).state, Activity::Waiting, "脚本挂起后仍能识别等待批准");
    world.append(3, &context_with("gpt-5-codex", "high", "on-request", "auto_review"));
    assert_eq!(world.soon(3).state, Activity::Busy, "自动审批时不算等待");
    world.append(3, &context_with("gpt-5-codex", "high", "never", "user"));
    assert_eq!(world.soon(3).state, Activity::Busy, "从不询问时不算等待");
    world.append(3, &(context_with("gpt-5-codex", "high", "untrusted", "user") + &call("z", "exec_command", json!({ "cmd": "make" }))));
    assert_eq!(world.soon(3).state, Activity::Waiting, "一律询问时，未注明的命令也算");
}

/// 早期版本没有开始与结束事件
#[test]
fn early_versions() {
    let mut world = World::new();
    let first = format!("\"id\":\"{}\",\"timestamp\":\"2025-10-01T02:00:00.000Z\",\"cwd\":\"/demo/old\",\"originator\":\"codex_cli_rs\",\"instructions\":null,\"source\":\"cli\"", thread(4));
    world.open(&[(4, line("session_meta", &first) + &line("response_item", "\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"<environment_context>\"}]"))]);
    assert_eq!(world.state(4), Activity::Idle, "尚未提问");
    world.append(4, &(line("event_msg", "\"type\":\"user_message\",\"message\":\"早期的提问\\n第二行\"") + &line("turn_context", "\"cwd\":\"/demo\",\"approval_policy\":\"on-request\",\"model\":\"gpt-5-codex\",\"effort\":\"medium\",\"summary\":\"auto\"")));
    let found = world.find(4).unwrap();
    assert_eq!((found.state, found.name.as_str(), usage(&found.usage)), (Activity::Busy, "早期的提问", (Some("gpt-5-codex"), Some("medium"))), "提问后运行中，名称取自首条消息");
    let says = line("event_msg", "\"type\":\"agent_message\",\"message\":\"好\"") + &line("response_item", "\"type\":\"message\",\"role\":\"assistant\",\"content\":[]");
    world.append(4, &(says.clone() + &event("token_count", "")));
    assert_eq!(world.state(4), Activity::Idle, "回复后空闲");
    world.append(4, &(event("user_message", ",\"message\":\"再问\"") + &says + &call("z", "shell", json!({ "command": ["ls"], "with_escalated_permissions": true }))));
    assert_eq!(world.state(4), Activity::Busy, "说明之后又有调用，仍在运行");
    assert_eq!(world.soon(4).state, Activity::Waiting, "等待批准");
    world.append(4, &event("exec_approval_request", ",\"call_id\":\"z\""));
    assert_eq!(world.state(4), Activity::Waiting, "记录中的审批请求");
    world.append(4, &(output("z") + &event("turn_aborted", ",\"reason\":\"interrupted\"")));
    assert_eq!(world.state(4), Activity::Idle, "中断");
}

#[test]
fn agents_of_a_server() {
    let mut world = World::new();
    // 由服务进程承载，两种格式的上级记录方式
    let spawn = json!({ "subagent": { "thread_spawn": { "parent_thread_id": thread(5), "depth": 1, "agent_nickname": "Euclid", "agent_role": "explorer" } } }).to_string();
    let nested = json!({ "subagent": { "thread_spawn": { "parent_thread_id": thread(6), "depth": 2 } } }).to_string();
    let location = format!(",\"parent_thread_id\":\"{}\",\"agent_nickname\":\"Hypatia\",\"agent_path\":\"/root/survey/check_links\"", thread(6));
    let guardian = meta_from(8, "{\"subagent\":{\"other\":\"guardian\"}}", &format!(",\"parent_thread_id\":\"{}\"", thread(5)));
    world.open(&[
        (5, meta(5) + &begin("a") + &context("gpt-6-astra", "xhigh") + &finish("a")),
        (6, meta_from(6, &spawn, "") + &begin("a") + &context("gpt-5.6-sol", "low")),
        (7, meta_from(7, &nested, &location) + &begin("a") + &context("gpt-5.6-sol", "medium")),
        (8, guardian + &begin("a") + &context("codex-auto-review", "low") + &finish("a")),
    ]);
    assert_eq!(world.all(0).len(), 1);
    let main = world.find(5).unwrap();
    let each = |session: &Session| session.agents.iter().map(|agent| (agent.id.clone(), agent.depth, agent.title.clone(), agent.usage.effort.clone().unwrap())).collect::<Vec<_>>();
    assert_eq!(main.state, Activity::Background, "子代理归入上级，上级为后台运行");
    assert_eq!(each(&main), [(thread(6), 0, "Euclid".into(), "low".into()), (thread(7), 1, "check_links".into(), "medium".into())], "只列出运行中的子代理，逐级嵌套");
    assert_eq!((main.agents[0].parent.clone(), main.agents[1].parent.clone()), (None, Some(thread(6))));
    world.append(6, &finish("a"));
    assert_eq!(each(&world.find(5).unwrap()).len(), 2, "等待下级的子代理继续保留");
    world.append(7, &call("x", "request_user_input", json!({})));
    let found = world.find(5).unwrap();
    assert_eq!((found.state, found.reason), (Activity::Waiting, Some(WaitReason::Question)), "子代理等待处理时上级也算等待");
    world.append(7, &finish("a"));
    let found = world.find(5).unwrap();
    assert_eq!((found.state, found.agents.len()), (Activity::Idle, 0), "子代理全部结束");
    world.append(8, &begin("b"));
    assert_eq!(world.find(5).unwrap().agents[0].title, "审批复核", "没有名称的内部任务以种类代替");
    // 上级已关闭的子代理只在运行时显示
    world.machine.hold(CODEX, &[world.path(6), world.path(8)]);
    let found = world.all(0);
    assert_eq!(found.iter().map(|session| session.id.clone()).collect::<Vec<_>>(), [thread(8)]);
}

#[test]
fn threads_with_only_a_lock() {
    let mut world = World::new();
    let locks = world.home().join("thread-writer-locks");
    let created = format!("{:012x}", now());
    let fresh = format!("{}-{}-7000-8000-000000000001", &created[..8], &created[8..]);
    let folder = world.home().join("sessions").join(Local::now().format("%Y/%m/%d").to_string());
    let recent = folder.join(format!("rollout-2026-12-22T10-00-00-{fresh}.jsonl"));
    write(&recent, meta(1) + &begin("a") + &context("gpt-5", "high"));
    let files: Vec<PathBuf> = [format!("{fresh}.lock"), format!("{}.lock", thread(50)), ".coordination.lock".into()].map(|name| locks.join(name)).into();
    files.iter().for_each(|file| write(file, ""));
    write(&locks.join(format!("{}.lock", thread(1))), "");
    world.machine.hold(CODEX, &files);
    let check = |world: &mut World| {
        let found = world.all(0);
        let of = |id: &str| found.iter().find(|session| session.id == id).unwrap();
        assert_eq!((found.len(), of(&fresh).state, of(&thread(50)).state), (2, Activity::Busy, Activity::Idle), "由写入锁找到对应的记录；尚无记录的新会话为空闲");
    };
    check(&mut world);

    // 不能得知进程持有哪些文件时，由锁文件反查持有者；残留的锁文件不算
    let new = || CodexSource::with(world.machine.clone(), world.place.join("codex"));
    let sources = [new(), new()];
    let key = ProcessKey { pid: CODEX, started: CODEX.into() };
    *world.machine.holders.lock().unwrap() = files.iter().map(|file| (file.clone(), vec![ProcessKey { pid: 9, started: 9 }, key])).collect();
    for (source, writable) in sources.into_iter().zip([Read::Missing, Read::Denied]) {
        world.machine.processes.lock().unwrap()[0].writable = writable;
        world.source = source;
        check(&mut world);
    }
    // 持有者不是 Codex 的不算
    *world.machine.holders.lock().unwrap() = files.iter().map(|file| (file.clone(), vec![ProcessKey { pid: CODEX, started: 1 }])).collect();
    assert!(world.all(0).is_empty(), "进程号重新使用后不再属于该会话");

    // 数据文件夹由各进程的 CODEX_HOME 指定
    let elsewhere = world.place.join("别处");
    let lock = elsewhere.join("thread-writer-locks").join(format!("{}.lock", thread(60)));
    write(&lock, "");
    world.machine.add(with_environment(process(301, None, "codex", 10), &[("CODEX_HOME", elsewhere.to_str().unwrap())]));
    *world.machine.holders.lock().unwrap() = HashMap::from([(lock, vec![ProcessKey { pid: 301, started: 301 }])]);
    assert_eq!(world.all(0).iter().map(|session| (session.id.clone(), session.pid)).collect::<Vec<_>>(), [(thread(60), 301)]);
}

#[test]
fn servers_and_the_desktop_application() {
    let mut world = World::new();
    let lock = world.home().join("thread-writer-locks").join(format!("{}.lock", thread(1)));
    write(&lock, "");
    world.machine.hold(CODEX, &[lock]);
    assert_eq!(world.all(0).len(), 1, "命令行界面中尚未提问的会话照常显示");
    world.machine.end(CODEX);
    world.machine.add(with_arguments(process(301, Some(302), "codex", 10), &["/opt/Codex/resources/codex", "app-server"]));
    world.machine.hold(301, &[world.home().join("thread-writer-locks").join(format!("{}.lock", thread(1)))]);
    assert!(world.all(0).is_empty(), "服务进程预先建立的不显示");
    write(&world.path(2), meta(2) + &begin("a"));
    world.machine.hold(301, &[world.path(2)]);
    assert!(!world.find(2).unwrap().openable, "不能确定属于桌面版的不提供链接");
    // 主程序启动了自己附带的服务进程
    let mut shell = FakeProcess::new(302, None, "codex-desktop");
    shell.executable = Read::Value("/opt/Codex/codex-desktop".into());
    world.machine.add(shell);
    world.machine.processes.lock().unwrap()[0].executable = Read::Value("/opt/Codex/resources/codex".into());
    world.source = CodexSource::with(world.machine.clone(), world.home());
    assert_eq!(world.find(2).unwrap().link, Some(format!("codex://threads/{}", thread(2))));

    let desktop = |path: &str, parent: Option<&str>| is_desktop(Path::new(path), parent.map(Path::new));
    assert!(desktop(r"C:\Program Files\WindowsApps\OpenAI.Codex_1.2.3.0_x64__abc\app\resources\codex.exe", None));
    assert!(!desktop(r"C:\Users\x\AppData\Roaming\npm\codex.exe", Some(r"C:\Windows\System32\cmd.exe")));
    assert!(!desktop("/home/x/.vscode/extensions/openai.chatgpt/bin/codex", Some("/usr/share/code/code")));
    assert!(!desktop("/usr/bin/codex", Some("/usr/bin/bash")));
}

#[test]
fn kinds_of_children() {
    let of = |arguments: &[&str]| kind(&arguments.iter().map(|argument| argument.to_string()).collect::<Vec<_>>());
    for command in [
        &["/bin/zsh", "-lc", "make"][..],
        &["/usr/bin/bash", "-c", "make"],
        &["/usr/bin/sandbox-exec", "-p", "x"],
        &["/usr/bin/bwrap", "--ro-bind", "/", "/"],
        &["codex-linux-sandbox", "--sandbox-policy", "{}"],
        &[r"C:\Program Files\PowerShell\7\pwsh.exe", "-NoProfile", "-Command", "ls"],
        &["powershell.exe", "-NoLogo", "-NonInteractive", "-EncodedCommand", "x"],
        &[r"C:\Windows\System32\cmd.exe", "/d", "/C", "dir"],
        &[r"C:\x\codex-command-runner.exe", "--pipe"],
    ] {
        assert_eq!(of(command), Kind::Command, "{command:?}");
    }
    assert_eq!(of(&["codex", "exec-server"]), Kind::Helper);
    assert_eq!(of(&["Codex.exe"]), Kind::Helper);
    for other in [&["node", "server.js", "-c"][..], &["bash", "server.sh"], &["cmd.exe"], &[]] {
        assert_eq!(of(other), Kind::Other, "{other:?}");
    }
}

#[test]
fn background_commands() {
    let mut world = World::new();
    world.open(&[(10, meta(10) + &begin_at(-5.0, "a") + &context("gpt-5-codex", "high") + &call_at(-5.0, "x", "exec_command", escalated()))]);
    assert_eq!(world.state(10), Activity::Waiting);
    // 命令由辅助进程启动
    world.machine.add(with_arguments(process(400, Some(CODEX), "codex", 9), &["codex", "exec-server"]));
    world.machine.add(with_arguments(process(401, Some(400), "zsh", 4), &["/bin/zsh", "-c", "sleep 30; true"]));
    world.machine.add(with_arguments(process(402, Some(CODEX), "node", 4), &["node", "mcp.js"]));
    assert_eq!(world.soon(10).state, Activity::Busy, "命令已启动即不再等待批准");
    world.append(10, &(output("x") + &finish("a")));
    let found = world.find(10).unwrap();
    assert_eq!((found.state, found.commands), (Activity::Background, 1), "回复结束后仍有后台命令");
    world.machine.end(401);
    assert_eq!(world.state(10), Activity::Idle);
}

/// 一个服务进程承载几段会话：环境变量中写明的优先，其余按命令启动时正在进行的一轮归属
#[test]
fn owners_of_commands() {
    let mut world = World::new();
    world.open(&[(1, meta(1) + &begin_at(-8.0, "a") + &finish("a")), (2, meta(2) + &begin_at(-6.0, "b") + &finish("b"))]);
    let shell = |pid: u32| with_arguments(process(pid, Some(CODEX), "bash", 4), &["bash", "-lc", "make"]);
    world.machine.add(shell(400));
    let counts = |world: &mut World| [1, 2].map(|n| world.find(n).unwrap().commands);
    assert_eq!(counts(&mut world), [0, 1], "同时有几轮时取最近开始的");
    world.machine.add(with_environment(shell(401), &[("CODEX_THREAD_ID", &thread(1))]));
    assert_eq!(counts(&mut world), [1, 1]);
    // 不在任何一轮之中启动的，不归入会话
    let mut early = shell(402);
    early.info.started_at = now() - 12_000;
    world.machine.add(early);
    assert_eq!(counts(&mut world), [1, 1]);
}

/// 300 MB 的记录：只读开头与末尾，之后只读新增
#[test]
fn only_the_ends_of_large_logs_are_read() {
    let mut world = World::new();
    // 首行含有完整的系统提示，可达数百 KB
    let first = meta_from(1, "\"cli\"", &format!(",\"instructions\":\"{}\"", "x".repeat(200_000)));
    world.open(&[(1, first + &event("user_message", ",\"message\":\"大文件\""))]);
    let file = std::fs::OpenOptions::new().write(true).open(world.path(1)).unwrap();
    file.set_len(300 << 20).unwrap();
    world.append(1, &("\n".to_string() + &begin("a") + &context("gpt-5-codex", "high")));
    let read = bytes_read(|| {
        let found = world.find(1).unwrap();
        assert_eq!((found.name.as_str(), found.state, usage(&found.usage)), ("大文件", Activity::Busy, (Some("gpt-5-codex"), Some("high"))));
    });
    assert!(read <= (64 << 10) + (1 << 20) + (256 << 10), "首次读取 {read} 字节");
    assert_eq!(bytes_read(|| drop(world.find(1))), 0, "没有变化时不读取");
    let more = finish("a");
    world.append(1, &more);
    assert_eq!(bytes_read(|| assert_eq!(world.state(1), Activity::Idle)), more.len() as u64, "只读新增的一行");
}

#[test]
fn recent_activity_is_taken_from_the_last_line() {
    // Windows 上写入方关闭文件之前，修改时间可能没有更新
    let mut world = World::new();
    let spawn = json!({ "subagent": { "thread_spawn": { "parent_thread_id": thread(1) } } }).to_string();
    world.open(&[(1, meta(1)), (2, meta_from(2, &spawn, "") + &begin("a"))]);
    modified(&world.path(2), -3000.0);
    let last = world.find(1).unwrap().agents[0].last_activity.unwrap();
    assert!((now() - last).abs() < 5000);
}
