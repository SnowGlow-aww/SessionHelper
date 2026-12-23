use super::super::tests::*;
use super::super::transcript::testing::{bytes_read, set_created};
use super::*;
use crate::sys::demo::Machine;
use serde_json::json;
use std::fs;

const CLAUDE: u32 = 100;

struct World {
    place: Place,
    machine: Arc<Machine>,
    source: ClaudeSource,
    project: PathBuf,
}

impl World {
    /// 会话进程已运行十秒
    fn new() -> Self {
        let (place, machine) = (Place::new(), Machine::new());
        machine.add(process(CLAUDE, None, "claude", 10));
        let source = ClaudeSource::with(machine.clone(), place.join("claude"), vec![place.join("desktop"), place.join("other")]);
        World { project: place.join("claude/projects/-demo"), place, machine, source }
    }

    fn record(&self, name: &str, value: serde_json::Value) {
        write(&self.place.join(format!("claude/sessions/{name}.json")), row(value));
    }

    fn session(&self, id: &str, status: &str) {
        self.record(id, json!({ "sessionId": id, "pid": CLAUDE, "name": id, "status": status, "startedAt": now(), "statusUpdatedAt": now() }));
        let path = self.log(id);
        if !path.exists() {
            write(&path, reply("claude-opus-5-6", Some("high"), "tool_use"));
        }
    }

    fn log(&self, id: &str) -> PathBuf {
        self.project.join(format!("{id}.jsonl"))
    }

    fn all(&mut self, now: Millis) -> Vec<Session> {
        scan(&mut self.source, &self.machine, now)
    }

    fn at(&mut self, id: &str, now: Millis) -> Option<Session> {
        self.all(now).into_iter().find(|session| session.id == id)
    }

    fn find(&mut self, id: &str) -> Option<Session> {
        self.at(id, now())
    }

    fn state(&mut self, id: &str) -> Activity {
        self.find(id).unwrap().state
    }

    fn model(&mut self, id: &str) -> (Option<String>, Option<String>) {
        let used = self.find(id).unwrap().usage;
        (used.model, used.effort)
    }

    fn agent(&self, session: &str, id: &str, meta: serde_json::Value, log: &str) -> PathBuf {
        let base = self.project.join(session).join("subagents");
        write(&base.join(format!("agent-{id}.meta.json")), row(meta));
        write(&base.join(format!("agent-{id}.jsonl")), log);
        base.join(format!("agent-{id}.jsonl"))
    }

    fn flow(&self, session: &str, run: &str, journal: &[serde_json::Value]) -> PathBuf {
        let folder = self.project.join(session).join("subagents/workflows").join(run);
        write(&folder.join("journal.jsonl"), journal.iter().cloned().map(row).collect::<String>());
        folder
    }

    fn workflow(&mut self, run: &str) -> Option<Workflow> {
        self.find("flows")?.workflows.into_iter().find(|flow| flow.id == run)
    }

    fn running(&mut self, run: &str) -> Vec<String> {
        ids(crate::sources::running(&self.workflow(run).unwrap().agents))
    }
}

fn some(model: &str, effort: &str) -> (Option<String>, Option<String>) {
    (Some(model.into()), Some(effort.into()))
}

fn ids<'a>(agents: impl IntoIterator<Item = &'a Agent>) -> Vec<String> {
    agents.into_iter().map(|agent| agent.id.clone()).collect()
}

fn reply(model: &str, effort: Option<&str>, stop: &str) -> String {
    let mut value = json!({ "type": "assistant", "message": { "model": model, "role": "assistant", "stop_reason": stop, "content": [{ "type": "text", "text": "ok" }] } });
    if let Some(effort) = effort {
        value["effort"] = effort.into();
    }
    row(value)
}

fn request(model: &str, effort: &str) -> String {
    row(json!({ "type": "api-request", "params": { "model": model, "output_config": { "effort": effort } } }))
}

fn user(content: &str) -> String {
    row(json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": content }] } }))
}

fn failure() -> String {
    row(json!({ "type": "assistant", "isApiErrorMessage": true, "message": { "model": "<synthetic>", "role": "assistant", "content": [] } }))
}

fn started(agent: &str, key: &str, label: &str) -> serde_json::Value {
    json!({ "type": "started", "agentId": agent, "key": key, "label": label, "phase": "P" })
}

fn opus() -> String {
    reply("claude-opus-5-6", Some("high"), "tool_use")
}

// ───────────── 会话 ─────────────

#[test]
fn models_of_sessions() {
    let mut world = World::new();
    world.record("s1", json!({ "sessionId": "s1", "pid": CLAUDE, "name": "s1", "status": "busy", "startedAt": now(), "hostSessionId": "local_s1" }));
    write(&world.log("s1"), opus());
    let desktop = world.place.join("desktop/claude-code-sessions/a/b/local_s1.json");
    write(&desktop, row(json!({ "model": "claude-haiku-5-5", "effort": "low", "sessionSettings": { "ultracode": true } })));
    let found = world.find("s1").unwrap();
    assert_eq!(usage(&found.usage), (Some("claude-haiku-5-5"), Some("low")), "桌面版会话采用当前设置");
    assert!(found.ultracode && found.openable && found.process == Some(ProcessKey { pid: CLAUDE, started: CLAUDE.into() }));
    assert_eq!((found.usage.model_name.as_str(), found.label.as_str()), ("Haiku 5.5", "运行中"));

    world.session("cli", "busy");
    assert_eq!(world.model("cli"), some("claude-opus-5-6", "high"), "终端会话取自对话记录");
    assert!(!world.find("cli").unwrap().openable);
    append(&world.log("cli"), &(reply("<synthetic>", None, "end_turn") + &reply("claude-sonnet-5-6", Some("medium"), "tool_use")));
    assert_eq!(world.model("cli"), some("claude-sonnet-5-6", "medium"), "新增回复后更新，忽略合成回复");
    let line = reply("claude-opus-5-6", Some("max"), "tool_use");
    let (first, rest) = line.split_at(line.len() - 20);
    append(&world.log("cli"), first);
    assert_eq!(world.model("cli").1.as_deref(), Some("medium"), "未写完的一行暂不处理");
    append(&world.log("cli"), rest);
    assert_eq!(world.model("cli").1.as_deref(), Some("max"), "该行写完后生效");
    append(&world.log("cli"), &(user(&"图".repeat(1_500_000)) + &user("\"type\":\"assistant\",\"effort\":\"low\"")));
    world.source = ClaudeSource::with(world.machine.clone(), world.place.join("claude"), vec![]);
    assert_eq!(world.model("cli").1.as_deref(), Some("max"), "末尾有超长行时仍能找到最近的回复，且不受引文干扰");

    world.session("switch", "busy");
    append(&world.log("switch"), &reply("claude-haiku-4-5", None, "tool_use"));
    assert_eq!(world.model("switch"), (Some("claude-haiku-4-5".into()), None), "换用不记录 effort 的模型后不沿用旧值");
}

#[test]
fn records_of_other_processes() {
    let mut world = World::new();
    world.session("s1", "busy");
    world.record("dead", json!({ "sessionId": "dead", "pid": 99_999_999, "status": "busy", "startedAt": now() }));
    world.record("reused", json!({ "sessionId": "reused", "pid": CLAUDE, "status": "busy", "startedAt": now() - 3_600_000 }));
    world.record("path", json!({ "sessionId": "../../x", "pid": CLAUDE, "status": "busy", "startedAt": now() }));
    write(&world.place.join("claude/sessions/broken.json"), "{\"pid\":");
    write(&world.place.join("claude/sessions/100.x.key"), "不可读取");
    let found = world.all(now());
    assert_eq!(found.iter().map(|session| session.id.as_str()).collect::<Vec<_>>(), ["s1"], "进程已退出、进程号被重新使用、编号有误与损坏的记录都不显示");
    // 重写到一半时沿用上次的内容
    write(&world.place.join("claude/sessions/s1.json"), "{\"pid\":100,");
    assert!(world.find("s1").is_some());
    fs::remove_file(world.place.join("claude/sessions/s1.json")).unwrap();
    assert!(world.all(now()).is_empty());
}

/// 记录中的 procStart 有三种写法，由系统层各自判断；这里核对原样交给系统层，并依其结果取舍
#[test]
fn records_are_matched_by_the_system() {
    struct Strict {
        inner: Arc<Machine>,
        accepts: &'static [&'static str],
    }
    impl Processes for Strict {
        fn list(&self) -> Vec<crate::sys::ProcessInfo> {
            self.inner.list()
        }
        fn arguments(&self, key: ProcessKey) -> crate::sys::Read<Vec<String>> {
            self.inner.arguments(key)
        }
        fn environment(&self, key: ProcessKey, names: &[&str]) -> crate::sys::Read<HashMap<String, String>> {
            self.inner.environment(key, names)
        }
        fn folder(&self, key: ProcessKey) -> crate::sys::Read<PathBuf> {
            self.inner.folder(key)
        }
        fn executable(&self, key: ProcessKey) -> crate::sys::Read<PathBuf> {
            self.inner.executable(key)
        }
        fn application(&self, key: ProcessKey) -> crate::sys::Read<String> {
            self.inner.application(key)
        }
        fn writable(&self, key: ProcessKey) -> crate::sys::Read<Vec<PathBuf>> {
            self.inner.writable(key)
        }
        fn holders(&self, files: &[PathBuf]) -> HashMap<PathBuf, Vec<ProcessKey>> {
            self.inner.holders(files)
        }
        fn listening(&self) -> Option<HashSet<u32>> {
            self.inner.listening()
        }
        fn windowed(&self) -> Option<HashSet<u32>> {
            self.inner.windowed()
        }
        fn gpu(&self) -> Option<HashMap<u32, f64>> {
            self.inner.gpu()
        }
        fn matches_record(&self, _key: ProcessKey, start: Option<&str>, domain: Option<&str>) -> Option<bool> {
            if domain.is_some_and(|domain| domain != "linux:本机:pid:[1]") {
                return Some(false);
            }
            start.map(|start| self.accepts.contains(&start))
        }
    }
    let mut world = World::new();
    // Linux 的滴答数；Windows 的 FILETIME 与 .NET Ticks，后者也可能写成数字
    let forms = ["482913", "134253648000000000", "639183312000000000"];
    let strict = Strict { inner: world.machine.clone(), accepts: &["482913", "134253648000000000", "639183312000000000"] };
    world.source = ClaudeSource::with(Arc::new(strict), world.place.join("claude"), vec![]);
    let record = |id: &str, extra: serde_json::Value| {
        let mut value = json!({ "sessionId": id, "pid": CLAUDE, "status": "busy", "startedAt": 1000 });
        value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        world.record(id, value);
    };
    for (at, form) in forms.iter().enumerate() {
        record(&format!("same{at}"), json!({ "procStart": form }));
    }
    record("number", json!({ "procStart": 639_183_312_000_000_000_i64 }));
    record("here", json!({ "procStart": forms[0], "pidDomain": "linux:本机:pid:[1]" }));
    record("container", json!({ "procStart": forms[0], "pidDomain": "linux:本机:pid:[2]" }));
    record("elsewhere", json!({ "startedAt": now(), "pidDomain": "linux:另一台:pid:[1]" }));
    record("reused", json!({ "procStart": "1" }));
    record("old", json!({}));
    let found: Vec<String> = world.all(now()).into_iter().map(|session| session.id).collect();
    assert_eq!(found, ["here", "number", "same0", "same1", "same2"], "启动时间相符的不再看 startedAt；其他容器、其他电脑与进程号已重新使用的不列出");
}

#[test]
fn start_times_without_a_record() {
    let mut world = World::new();
    let started = now() - 10_000;
    for (id, at) in [("near", started - SLACK + 500), ("far", started - SLACK - 1500), ("later", started + 3000)] {
        world.record(id, json!({ "sessionId": id, "pid": CLAUDE, "status": "busy", "startedAt": at }));
    }
    let found: Vec<String> = world.all(now()).into_iter().map(|session| session.id).collect();
    assert_eq!(found, ["later", "near"]);
}

#[test]
fn names_and_states() {
    let mut world = World::new();
    world.record("a", json!({ "sessionId": "a", "pid": CLAUDE, "name": "", "status": "compacting", "cwd": r"C:\work\项目", "startedAt": now() }));
    let found = world.find("a").unwrap();
    assert_eq!((found.name.as_str(), found.state, found.label.as_str()), ("项目", Activity::Other, "compacting"), "没有名称时取文件夹名；不认识的状态照原文显示");
    assert!(found.state_since.is_some());
    world.record("b", json!({ "sessionId": "b", "pid": CLAUDE, "startedAt": now() }));
    let found = crate::i18n::with(Language::English, || world.find("b")).unwrap();
    assert_eq!((found.name.as_str(), found.raw_name.as_str(), found.state, found.label.as_str()), ("Untitled session", "未命名会话", Activity::Idle, "Idle"));
    // 同一会话留下两份记录时取状态较新的
    world.record("b-1", json!({ "sessionId": "b", "pid": CLAUDE, "name": "旧", "status": "busy", "statusUpdatedAt": now() - 60_000, "startedAt": now() }));
    world.record("b-2", json!({ "sessionId": "b", "pid": CLAUDE, "name": "新", "status": "waiting", "waitingFor": "input needed", "statusUpdatedAt": now() + 1000, "startedAt": now() }));
    let found = world.find("b").unwrap();
    assert_eq!((found.name.as_str(), found.reason, world.all(now()).len()), ("新", Some(WaitReason::Question), 2));
}

#[test]
fn several_desktop_folders() {
    let mut world = World::new();
    world.record("s", json!({ "sessionId": "s", "pid": CLAUDE, "status": "busy", "startedAt": now(), "hostSessionId": "local_s" }));
    let (first, second) = (world.place.join("desktop/claude-code-sessions/a/b/local_s.json"), world.place.join("other/claude-code-sessions/c/d/local_s.json"));
    write(&first, row(json!({ "title": "较旧", "model": "claude-opus-5-6", "effort": "low" })));
    write(&second, row(json!({ "title": "较新", "model": "claude-opus-5-6", "effort": "high" })));
    modified(&first, -60.0);
    assert_eq!(world.find("s").unwrap().name, "较新");
    modified(&first, 5.0);
    assert_eq!(world.find("s").unwrap().name, "较旧", "以修改时间较新的为准");
    write(&first, row(json!({ "title": "另一台电脑", "sshConfig": { "host": "demo" } })));
    modified(&first, 9.0);
    assert_eq!(world.find("s").unwrap().name, "较新", "不在本机的略过");
    fs::remove_file(&second).unwrap();
    fs::remove_file(&first).unwrap();
    assert_eq!(world.find("s").unwrap().raw_name, "未命名会话");
}

#[test]
fn where_the_desktop_application_keeps_its_data() {
    let given = |names: &'static [(&str, &str)]| move |name: &str| names.iter().find(|(known, _)| *known == name).map(|(_, value)| PathBuf::from(value));
    let home = Path::new("/home/x");
    assert_eq!(candidates(false, home, given(&[])), ["/home/x/.config/Claude", "/home/x/.config/Claude-3p"].map(PathBuf::from));
    assert_eq!(candidates(false, home, given(&[("XDG_CONFIG_HOME", "/cfg")]))[0], Path::new("/cfg/Claude"));
    let windows = candidates(true, home, given(&[("LOCALAPPDATA", "/L"), ("APPDATA", "/R")]));
    let expected = [
        "/L/Claude-Data/claude_pzs8sxrjxfjjc",
        "/L/Claude-Data/anthropicpbc.claude_fnn82j28hfe8t",
        "/L/Packages/Claude_pzs8sxrjxfjjc/LocalCache/Roaming/Claude",
        "/L/Packages/AnthropicPBC.Claude_fnn82j28hfe8t/LocalCache/Roaming/Claude",
        "/R/Claude",
        "/L/Claude-3p",
        "/L/Packages/Claude_pzs8sxrjxfjjc/LocalCache/Local/Claude-3p",
    ];
    assert_eq!(windows, expected.map(PathBuf::from));
}

#[test]
fn moved_sessions() {
    let mut world = World::new();
    world.session("s", "busy");
    modified(&world.log("s"), -600.0);
    write(&world.place.join("claude/projects/-moved/s.jsonl"), reply("claude-opus-5-6", Some("max"), "tool_use"));
    assert_eq!(world.model("s").1.as_deref(), Some("max"), "会话移到其他项目后取最近写入的记录");
}

// ───────────── 子代理 ─────────────

#[test]
fn agents() {
    let mut world = World::new();
    world.session("agents", "idle");
    assert_eq!(world.state("agents"), Activity::Idle, "没有代理时为空闲");
    let end = reply("claude-opus-5-6", Some("high"), "end_turn");
    world.agent("agents", "run", json!({ "description": "运行", "model": "opus", "effort": "low" }), &reply("claude-opus-5-6", Some("xhigh"), "tool_use"));
    world.agent("agents", "new", json!({ "description": "刚启动", "model": "haiku", "effort": "medium" }), &user("任务"));
    world.agent("agents", "req", json!({ "description": "已请求", "model": "haiku" }), &(user("任务") + &request("claude-haiku-5-5", "xhigh")));
    world.agent("agents", "fin", json!({ "description": "完成", "finished": true }), &opus());
    world.agent("agents", "stop", json!({ "description": "停止", "stoppedByUser": true }), &opus());
    world.agent("agents", "int", json!({ "description": "中断" }), &(opus() + &user("[Request interrupted by user]")));
    let old = world.agent("agents", "old", json!({ "description": "上个进程" }), &opus());
    set_created(&old, Some(now() - 7_200_000));
    modified(&old, -3600.0);
    world.agent("agents", "end", json!({ "description": "无标记结束" }), &end);
    let parent = world.agent("agents", "parent", json!({ "description": "等待下级" }), &end);
    set_created(&parent, Some(now() - 1000));
    world.agent("agents", "child", json!({ "agentType": "explorer", "parentAgentId": "parent" }), &opus());

    let later = world.at("agents", now() + 60_000).unwrap();
    let mut found = ids(&later.agents);
    let at = |id: &str| later.agents.iter().position(|agent| agent.id == id).unwrap();
    let of = |id: &str| usage(&later.agents[at(id)].usage);
    assert_eq!(at("child"), at("parent") + 1, "下级代理紧随上级");
    assert_eq!((later.agents[at("child")].depth, later.agents[at("child")].title.as_str()), (1, "explorer"));
    found.sort();
    assert_eq!(found, ["child", "new", "parent", "req", "run"], "只保留仍在运行的子代理");
    assert_eq!(of("run"), (Some("claude-opus-5-6"), Some("xhigh")), "以实际请求为准，而非启动参数");
    assert_eq!(of("new"), (Some("haiku"), Some("medium")), "尚未请求时采用启动参数");
    assert_eq!(of("req"), (Some("claude-haiku-5-5"), Some("xhigh")), "首个回复之前即可取得请求参数");
    assert_eq!(later.state, Activity::Background, "会话空闲但有代理时为后台运行");
    assert!(ids(&world.find("agents").unwrap().agents).contains(&"end".to_string()), "刚结束一轮时不立即移除");
}

#[test]
fn stopped_agents() {
    let mut world = World::new();
    world.session("limits", "busy");
    world.agent("limits", "limited", json!({ "description": "达到上限" }), &(opus() + &failure()));
    world.agent("limits", "recovered", json!({ "description": "已恢复" }), &(opus() + &failure() + &user("继续")));
    world.agent("limits", "quoted", json!({ "description": "只是引用" }), &(opus() + &user("见 [Request interrupted by user]")));
    let mut found = ids(&world.find("limits").unwrap().agents);
    found.sort();
    assert_eq!(found, ["quoted", "recovered"], "因请求出错停下的代理不计，恢复后重新计入");
}

/// Windows 上写入方关闭文件之前，修改时间可能没有更新；有的文件系统不记录创建时间
#[test]
fn times_stated_in_the_log() {
    let mut world = World::new();
    world.session("s", "idle");
    let (begun, last) = (now() - 6000, now() - 1000);
    let stamp = |at: Millis| chrono::DateTime::from_timestamp_millis(at).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let line = |at: Millis| row(json!({ "type": "user", "message": { "content": "x" }, "timestamp": stamp(at) }));
    let log = world.agent("s", "a", json!({}), &(row(json!({ "type": "fork-context-ref" })) + &line(begun) + &line(last)));
    modified(&log, -8.0);
    set_created(&log, None);
    let agent = world.find("s").unwrap().agents.remove(0);
    assert_eq!((agent.started_at, agent.last_activity, agent.title.as_str()), (Some(begun), Some(last), "代理 a"));
    // 修改时间早于进程启动，但创建于其后
    modified(&log, -60.0);
    set_created(&log, Some(begun));
    assert_eq!(world.find("s").unwrap().agents.len(), 1);
}

#[test]
fn listings_notice_new_files() {
    let mut world = World::new();
    world.session("s", "idle");
    let first = world.agent("s", "one", json!({ "finished": true }), &opus());
    assert_eq!(world.state("s"), Activity::Idle);
    world.agent("s", "two", json!({}), &opus());
    assert_eq!(ids(&world.find("s").unwrap().agents), ["two"]);
    // 已结束的代理重新启动时，其信息整体替换写入
    let meta = first.with_file_name("agent-one.meta.json");
    write(&meta.with_extension("tmp"), row(json!({ "revivedAt": now() })));
    fs::rename(meta.with_extension("tmp"), &meta).unwrap();
    append(&first, &user("继续"));
    assert_eq!(world.find("s").unwrap().agents.len(), 2);
}

// ───────────── 命令 ─────────────

#[test]
fn background_commands() {
    let mut world = World::new();
    world.session("shell", "idle");
    world.machine.add(with_arguments(process(200, Some(CLAUDE), "zsh", 30), &["zsh", "-c", "sleep 30; true"]));
    assert_eq!(world.state("shell"), Activity::Idle, "其他下级进程不算后台命令");
    world.machine.add(with_arguments(process(201, Some(CLAUDE), "zsh", 0), &["zsh", "-c", "source /tmp/shell-snapshots/snapshot-zsh-x.sh; sleep 30"]));
    let found = world.find("shell").unwrap();
    assert_eq!((found.state, found.commands, found.services), (Activity::Background, 1, 0), "回复结束后仍有后台命令的会话算运行中");
    // 命令的下级开始监听端口；20 秒之内沿用先前的结果
    let mut server = process(202, Some(201), "node", 0);
    server.listening = true;
    world.machine.add(server);
    assert_eq!(world.find("shell").unwrap().services, 0);
    assert_eq!(world.at("shell", now() + 21_000).unwrap().services, 1);
    // 命令以 exec 换成其他程序后，参数中不再有标记，沿用先前的判断
    world.machine.processes.lock().unwrap().iter_mut().find(|process| process.info.key.pid == 201).unwrap().arguments = crate::sys::Read::Value(vec!["make".into()]);
    assert_eq!(world.find("shell").unwrap().commands, 1);
    world.machine.end(202);
    *world.machine.knows_listening.lock().unwrap() = false;
    assert_eq!(world.at("shell", now() + 60_000).unwrap().services, 1, "无法得知时视为正在监听");
    // 有代理运行时无法区分，不计
    world.agent("shell", "a", json!({}), &opus());
    assert_eq!(world.find("shell").unwrap().commands, 0);
    world.session("shell", "busy");
    assert_eq!((world.state("shell"), world.find("shell").unwrap().commands), (Activity::Busy, 0));
}

#[test]
fn finished_commands() {
    let mut world = World::new();
    world.session("shell", "idle");
    world.machine.add(with_arguments(process(201, Some(CLAUDE), "bash", 0), &["bash", "-c", "source /x/shell-snapshots/snapshot-bash-x.sh"]));
    assert_eq!(world.state("shell"), Activity::Background);
    world.machine.end(201);
    assert_eq!(world.state("shell"), Activity::Idle, "后台命令结束后恢复空闲");
    // 进程号由另一程序重新使用
    let mut other = process(201, Some(CLAUDE), "node", 10);
    other.info.key.started = 999;
    world.machine.add(other);
    assert_eq!(world.state("shell"), Activity::Idle);
}

// ───────────── workflow ─────────────

#[test]
fn workflows() {
    let mut world = World::new();
    world.session("flows", "busy");
    let result = |agent: &str, key: &str, kind: &str| json!({ "type": kind, "agentId": agent, "key": key });
    let live = world.flow("flows", "wf_live", &[json!({ "type": "launched" }), started("a", "k1", "甲"), started("b", "k2", "乙"), started("c", "k3", ""), started("d", "k4", ""), result("a", "k1", "result"), result("d", "k4", "failed")]);
    write(&world.project.join("flows/workflows/scripts/demo-wf_live.js"), "");
    write(&live.join("agent-b.jsonl"), reply("claude-haiku-5-5", Some("xhigh"), "tool_use"));
    let flow = world.workflow("wf_live").unwrap();
    assert_eq!(ids(crate::sources::running(&flow.agents)), ["b", "c"], "运行中的 workflow 代理");
    assert_eq!((flow.name.as_str(), flow.finished, flow.failed), ("demo", 1, 1), "名称取自脚本文件；完成与失败计数");
    let listed: Vec<_> = flow.agents.iter().map(|agent| (agent.title.as_str(), agent.outcome)).collect();
    assert_eq!((listed.len(), listed[0], listed[1], listed[3].1), (4, ("甲", Some(Ending::Done)), ("乙", None), Some(Ending::Failed)), "已结束的代理仍然列出，按启动的次序");
    assert_eq!((flow.agents[1].title.as_str(), flow.agents[1].phase.as_deref(), flow.agents[1].usage.effort.as_deref()), ("乙", Some("P"), Some("xhigh")));
    assert!(flow.started_at.is_some() && flow.uses.len() == 2);
    append(&live.join("journal.jsonl"), &row(result("b", "k2", "result")));
    assert_eq!(world.running("wf_live"), ["c"], "journal 新增内容后更新");
    append(&live.join("journal.jsonl"), "{\"type\":\"result\",\"agent");
    assert_eq!(world.running("wf_live"), ["c"], "未写完的一行暂不处理");
    append(&live.join("journal.jsonl"), "Id\":\"c\",\"key\":\"k3\"}\n");
    assert!(world.running("wf_live").is_empty());

    world.flow("flows", "wf_done", &[started("x", "k", "")]);
    write(&world.project.join("flows/workflows/wf_done.json"), row(json!({ "status": "killed" })));
    assert!(world.workflow("wf_done").is_none(), "已结束的 workflow 不显示");

    let journal = world.flow("flows", "wf_crash", &[started("x", "k", "")]).join("journal.jsonl");
    set_created(&journal, Some(now() - 7_200_000));
    modified(&journal, -3600.0);
    assert!(world.workflow("wf_crash").is_none(), "上个进程遗留的 workflow 不显示");

    append(&world.log("flows"), &row(json!({ "type": "user", "toolUseResult": { "runId": "wf_path", "workflowName": "按路径启动" } })));
    world.flow("flows", "wf_path", &[started("x", "k", "")]);
    assert_eq!(world.workflow("wf_path").unwrap().name, "按路径启动", "以 scriptPath 启动时名称取自启动结果");
    world.flow("flows", "wf_unknown", &[started("x", "k", "")]);
    assert_eq!(world.workflow("wf_unknown").unwrap().name, "wf_unknown");
}

#[test]
fn resumed_workflows() {
    let mut world = World::new();
    world.machine.processes.lock().unwrap()[0].info.started_at = now() - 1_000_000;
    world.session("flows", "busy");
    let folder = world.flow("flows", "wf_again", &[started("old", "k1", ""), started("gone", "k2", ""), started("new", "k1", "")]);
    for (name, created, changed) in [("old", -900, -600.0), ("gone", -900, -600.0), ("new", 0, 0.0)] {
        let path = folder.join(format!("agent-{name}.jsonl"));
        write(&path, opus());
        set_created(&path, Some(now() + created * 1000));
        modified(&path, changed);
    }
    let result = world.project.join("flows/workflows/wf_again.json");
    write(&result, row(json!({ "status": "killed", "workflowName": "续跑" })));
    modified(&result, -600.0);
    assert_eq!(world.running("wf_again"), ["new"], "续跑后排除上次遗留的代理");
    assert_eq!(world.workflow("wf_again").unwrap().name, "续跑", "没有脚本副本时取自上次结果");
    append(&folder.join("journal.jsonl"), &row(json!({ "type": "started", "agentId": "queued", "key": "q" })));
    assert_eq!(world.running("wf_again"), ["new"], "续跑时不计上次尚未启动的代理");
}

#[test]
fn repeated_steps() {
    let mut world = World::new();
    world.session("flows", "busy");
    let place = |folder: &Path, name: &str, content: &str, created: i64, changed: i64| {
        let path = folder.join(format!("agent-{name}.jsonl"));
        write(&path, content);
        set_created(&path, Some(now() + created));
        modified(&path, changed as f64 / 1000.0);
    };
    // t2 启动时 t1 仍在写入，二者并行；t4 在 t3 停止之后才创建，是重试
    let twins = world.flow("flows", "wf_twins", &[started("t1", "same", ""), started("t2", "same", ""), started("t3", "retry", ""), started("t4", "retry", "")]);
    place(&twins, "t1", &opus(), -5000, -1000);
    place(&twins, "t2", &opus(), -4900, -3000);
    place(&twins, "t3", &opus(), -5000, -4000);
    place(&twins, "t4", &opus(), -2000, -1000);
    assert_eq!(world.running("wf_twins"), ["t1", "t2", "t4"], "相同步骤并行时都计入，重试后只计新的");

    let retried = world.flow("flows", "wf_retry", &[started("r1", "k", ""), started("r2", "k", ""), json!({ "type": "result", "agentId": "r2", "key": "k" }), started("r3", "z", "")]);
    place(&retried, "r1", &opus(), -5000, -4000);
    place(&retried, "r2", &opus(), -3000, -2000);
    place(&retried, "r3", &(opus() + &failure()), -2000, -1000);
    let flow = world.workflow("wf_retry").unwrap();
    assert_eq!((crate::sources::running(&flow.agents).count(), flow.limited), (0, 1), "重试完成后不再计入先前的代理，受限的代理单列");
}

// ───────────── 大文件 ─────────────

/// 300 MB 的记录：首次只读末尾，之后只读新增
#[test]
fn only_the_ends_of_large_logs_are_read() {
    let mut world = World::new();
    world.session("s", "busy");
    let log = world.log("s");
    let file = fs::File::create(&log).unwrap();
    file.set_len(300 << 20).unwrap();
    append(&log, &("\n".to_string() + &opus()));
    let first = bytes_read(|| assert_eq!(world.model("s"), some("claude-opus-5-6", "high")));
    assert!(first <= 256 << 10, "首次读取 {first} 字节");
    assert_eq!(bytes_read(|| drop(world.find("s"))), 0, "没有变化时不读取");
    let more = reply("claude-opus-5-6", Some("max"), "tool_use");
    append(&log, &more);
    assert_eq!(bytes_read(|| assert_eq!(world.model("s").1.as_deref(), Some("max"))), more.len() as u64, "只读新增的一行");
    // 新增过多时同样只读末尾
    file.set_len(fs::metadata(&log).unwrap().len() + (100 << 20)).unwrap();
    append(&log, &("\n".to_string() + &opus()));
    let jump = bytes_read(|| assert_eq!(world.model("s").1.as_deref(), Some("high")));
    assert!(jump <= 256 << 10, "再次读取 {jump} 字节");
    // 末尾没有回复时逐级加大，至多约 18 MB
    file.set_len(fs::metadata(&log).unwrap().len() + (100 << 20)).unwrap();
    append(&log, "\n");
    let most = bytes_read(|| assert_eq!(world.model("s").1.as_deref(), Some("high"), "沿用已知的"));
    assert!(most <= 19 << 20, "至多读取 {most} 字节");
}

// ───────────── 云端会话 ─────────────

#[test]
fn cloud_tasks() {
    use crate::sources::desktop_cache::tests::{list, remote, table_with, Log, Profile};
    let (mut world, profile) = (World::new(), Profile::new());
    world.source = ClaudeSource::with(world.machine.clone(), world.place.join("claude"), vec![world.place.join("没有安装"), profile.0.to_path_buf()]);
    world.record("cloud", json!({ "sessionId": "cloud", "pid": CLAUDE, "status": "idle", "startedAt": now(), "hostSessionId": "local_cloud" }));
    let tasks = json!([
        { "sessionId": "session_a", "title": "派出时甲" }, { "sessionId": "session_b", "title": "派出时乙" }, { "sessionId": "session_c", "title": "派出时丙" }, { "sessionId": "session_d" },
        { "sessionId": "session_e", "title": "刚派出的" }, { "sessionId": "session_../x", "title": "编号有误" }, { "title": "没有编号" },
    ]);
    write(&profile.0.join("claude-code-sessions/a/b/local_cloud.json"), row(json!({ "title": "本机会话", "cloudSpawnedTasks": tasks })));
    let start = now();
    let mut tasks = |now: Millis| world.at("cloud", now).unwrap().cloud;
    let titles = |tasks: &[CloudTask]| tasks.iter().map(|task| task.title.clone()).collect::<Vec<_>>();
    let found = tasks(start);
    assert_eq!(titles(&found), ["派出时甲", "派出时乙", "派出时丙", "云端会话", "刚派出的"], "没有缓存时沿用派出时的标题");
    assert!(found.iter().all(|task| task.state.is_none() && task.label.is_empty()));
    profile.put("000005.ldb", &table_with(&[list(&[remote("session_a", "先前的名称"), remote("session_c", "丙")], 5)]));
    let current = [remote("session_a", "改名后的甲"), remote("session_c", "丙").status("idle").life("archived"), remote("session_d", "Fourth").status("requires_action"), remote("session_other", "别处派出的")];
    profile.put("000006.log", &Log::of(&[list(&current, 9)]));
    let found = tasks(start + 11_000);
    assert_eq!(titles(&found), ["改名后的甲", "Fourth", "刚派出的"], "改名后以缓存为准；已归档的，以及较早派出而已不在缓存中的不列出；刚派出、尚未写入缓存的沿用原标题");
    assert_eq!(found.iter().map(|task| (task.state, task.label.as_str())).collect::<Vec<_>>(), [(Some(Activity::Busy), "运行中"), (Some(Activity::Waiting), "等待处理"), (None, "")]);
    let later = tasks(start + 1_000_000);
    assert_eq!(titles(&later), ["改名后的甲", "Fourth", "刚派出的"]);
    assert!(later.iter().all(|task| task.state.is_none()), "缓存久未更新时只保留名称");
}
