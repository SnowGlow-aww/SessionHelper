//! DeepSeek Harness。记录的方式见 [`super::dsh_like`]，这里是它自己的部分。数据文件夹为 `~/.dsh`，可由 `DSH_HOME` 指定。
//!
//! 各轮的开始与结束、授权的请求与答复、工具的调用与结果都有记录，至多迟 0.2 秒写入。

use super::dsh_like::{said, Dialect, DshLike, Event, Record};
use super::transcript::text;
use super::{Process, View, Waiting};
use crate::dsh_config;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

pub type Dsh = DshLike<DeepSeek>;

/// 桌面版，以及 Python 软件包中附带的程序
const NAMES: [&str; 6] =
    ["dsh", "deepseek harness", "deepseek-harness", "deepseek-harness-sdk-runtime-linux-x64", "deepseek-harness-sdk-runtime-linux-arm64", "deepseek-harness-sdk-runtime-win-x64"];

pub struct DeepSeek;

impl Dialect for DeepSeek {
    const NAME: &'static str = "DeepSeek Harness";
    const VERSIONS: RangeInclusive<u32> = dsh_config::VERSIONS;

    /// 以 npm 安装的，脚本为 bin 中名为 dsh 的链接；npx、Windows 与桌面版则为软件包中的文件
    fn running<'a>(view: &'a View) -> Vec<&'a Process> {
        view.running(&NAMES, |path| path.ends_with("/dsh") || path.contains("/dsh/") || path.contains("/dsh-desktop-host/"))
    }

    fn home(view: &View, process: &Process) -> PathBuf {
        match view.environment(process, "DSH_HOME").filter(|path| !path.trim().is_empty()) {
            Some(path) if Path::new(&path).is_absolute() => path.into(),
            Some(path) => match path.strip_prefix("~/") {
                Some(rest) => view.home.join(rest),
                None => view.folder(process).unwrap_or_default().join(path),
            },
            None => view.home.join(".dsh"),
        }
    }

    /// 网页版与桌面版
    fn serves(view: &View, process: &Process) -> bool {
        let server = |argument: &String| argument == "web" || argument == "--profile=web" || argument.replace('\\', "/").contains("/dsh-desktop-host/");
        view.arguments(process).iter().any(server)
    }

    fn take(record: &mut Record, event: &Event) {
        let time = event.time;
        match event.kind {
            "turn/start" => record.turn_started(time),
            "turn/end" => record.turn_ended(time),
            "compaction/start" => record.compaction_started(time),
            "compaction/end" => record.compaction_ended(time),
            "approval/asked" => record.asked(event.text("id"), Waiting::Permission, time),
            "approval/decided" => record.answered(event.text("id")),
            "tool/call" | "tool/ptc-dispatch-start" => {
                let id = || event.text(if event.kind == "tool/call" { "callId" } else { "subCallId" });
                match event.name() {
                    Some("ask_user_question") => record.asked(id(), Waiting::Question, time),
                    // 提交计划也是提出请求，由用户批准
                    Some("exit_plan_mode") => record.asked(id(), Waiting::Permission, time),
                    _ => {}
                }
            }
            "tool/result" | "tool/ptc-dispatch" if record.is_asking() => {
                let id = event.data().and_then(|data| text(&data, "subCallId").or_else(|| data.get("message")?["toolCallId"].as_str()).map(str::to_string));
                record.answered(id);
            }
            // 由其他会话分出的，开头有对方的任务
            "job/registered" if event.text("owner").as_ref() == Some(&record.id) => record.job_started(event.text("jobId"), time),
            "job/settled" => record.job_ended(event.text("jobId")),
            "model/selection" => event.data().iter().for_each(|data| record.chose(data)),
            "request/header" => event.data().as_ref().and_then(|data| data.get("header")?.get("config")?.as_object()).into_iter().for_each(|config| record.chose(config)),
            "session/title" => record.titled(event.text("title")),
            "subagent/descriptor" => record.labelled(event.text("label")),
            "workspace-root/change" => record.moved(event.text("cwd")),
            // 自动附上的内容也记作用户的消息，以来源区分
            "user/message" => record.heard(|| event.data().filter(|data| data.get("source").is_some_and(|source| source["kind"] == "user")).as_ref().and_then(said)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::dsh_like::testing::{self, frame};
    use super::super::dsh_like::{LOCK, WINDOW};
    use super::super::transcript::testing::bytes_read;
    use super::super::{Session, State};
    use super::*;
    use serde_json::json;
    use std::io::Write;

    type Bench = testing::Bench<DeepSeek>;

    /// 以 npm 安装的
    const CLI: [&str; 3] = ["node", "/opt/bin/dsh", "headless"];
    const WEB: [&str; 3] = ["node", "/opt/lib/node_modules/@deepseek-ai/dsh/lib/bin.js", "web"];

    #[test]
    fn lists_the_sessions_held_by_a_process() {
        let mut bench = Bench::new(".dsh");
        for id in ["a", "b", "closed"] {
            bench.create(id, "");
            bench.turn(id, " 整理文件\n第二行", 60);
            bench.end(id, 50);
        }
        bench.create("blank", "");
        assert!(bench.scan().is_empty());
        bench.process(10, &WEB, "/", 600, &["a", "b", "blank"]);
        let found = bench.scan();
        assert_eq!(found.iter().map(|session| (session.id.as_str(), session.pid)).collect::<Vec<_>>(), [("a", 10), ("b", 10)], "已关闭的与空白的不列出");
        let first = &found[0];
        assert_eq!((first.state, first.since, first.folder.as_deref(), first.model.as_deref(), first.effort.as_deref()), (State::Idle, Some(bench.at(50)), Some("/work"), Some("m1"), Some("high")));
        assert_eq!(first.title.as_deref(), Some("整理文件\n第二行"));
        bench.append("a", &[
            ("session/title", 40, json!({ "title": "整理", "source": { "kind": "fallback" } })),
            ("session/title", 39, json!({ "title": "整理文件夹", "source": { "kind": "user" } })),
            ("model/selection", 38, json!({ "provider": "x", "model": "m2" })),
            ("workspace-root/change", 37, json!({ "cwd": "/moved" })),
        ]);
        let first = &bench.scan()[0];
        assert_eq!((first.title.as_deref(), first.model.as_deref(), first.effort.as_deref(), first.folder.as_deref()), (Some("整理文件夹"), Some("m2"), None, Some("/moved")));
        // 沿用已列出的名称时，新建的会话仍能得知
        bench.now += 10_000;
        assert_eq!((bench.ids(), bench.ids()), (vec!["a".to_string(), "b".into()], vec!["a".to_string(), "b".into()]));
        bench.create("c", "");
        bench.turn("c", "开始", 5);
        bench.machine.clear();
        bench.process(12, &CLI, "/work", 60, &["c"]);
        assert_eq!(bench.ids(), ["c"]);
        bench.machine.clear();
        assert!(bench.scan().is_empty() && bench.reader.logs.is_empty() && bench.reader.folders.is_empty());
    }

    #[test]
    fn tells_waiting_from_running() {
        let mut bench = Bench::new(".dsh");
        bench.create("a", "");
        bench.process(10, &CLI, "/work", 600, &["a"]);
        bench.turn("a", "开始", 60);
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(60))));
        let call = |id: &str, name: &str| json!({ "turn": 1, "callId": id, "name": name, "arguments": "{\"name\":\"ask_user_question\"}" });
        let result = |id: &str| json!({ "turn": 1, "message": { "role": "tool", "toolCallId": id, "content": [] } });
        // 其他工具执行得再久，也不当作等待处理
        bench.append("a", &[("tool/call", 55, call("c1", "bash"))]);
        assert_eq!(bench.state().0, State::Busy);
        bench.append("a", &[("approval/asked", 50, json!({ "id": "p1", "toolName": "bash", "callId": "c1" })), ("tool/call", 49, call("c2", "read"))]);
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Permission), Some(bench.at(50))));
        bench.append("a", &[("approval/decided", 45, json!({ "id": "p1", "outcome": "allowed-once" }))]);
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(60))));
        bench.append("a", &[("tool/result", 44, result("c1")), ("tool/call", 40, call("c3", "ask_user_question"))]);
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Question), Some(bench.at(40))));
        bench.append("a", &[("tool/result", 39, result("c2"))]);
        assert_eq!(bench.state().1, Some(Waiting::Question));
        bench.append("a", &[("tool/result", 35, result("c3"))]);
        assert_eq!(bench.state().0, State::Busy);
        // 由程序代为调用的
        bench.append("a", &[("tool/ptc-dispatch-start", 34, json!({ "parentCallId": "c4", "subCallId": "c4:ptc:1", "name": "ask_user_question", "arguments": {} }))]);
        assert_eq!(bench.state().1, Some(Waiting::Question));
        bench.append("a", &[("tool/ptc-dispatch", 33, json!({ "parentCallId": "c4", "subCallId": "c4:ptc:1", "name": "ask_user_question", "content": [] }))]);
        assert_eq!(bench.state().0, State::Busy);
        // 提交计划后，等待批准；中止一轮时可能没有答复
        bench.append("a", &[("tool/call", 30, call("c5", "exit_plan_mode"))]);
        assert_eq!(bench.state().1, Some(Waiting::Permission));
        bench.end("a", 20);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(20))));
        // 两轮之间压缩上下文
        bench.append("a", &[("compaction/start", 15, json!({ "compactionId": "k", "turn": null }))]);
        assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(15))));
        bench.append("a", &[("compaction/end", 10, json!({ "compactionId": "k", "turn": null }))]);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(10))));
    }

    #[test]
    fn lists_subagents_and_background_work() {
        let mut bench = Bench::new(".dsh");
        bench.create("main", ",\"agentPreset\":\"standard\"");
        bench.turn("main", "分头查看", 60);
        bench.child("one", "main", "standard", "查看甲", 50);
        bench.child("two", "one", "explore", "查看乙", 40);
        bench.child("done", "main", "standard", "查看丙", 45);
        bench.create("side", ",\"parentSession\":\"main\",\"origin\":\"side\"");
        bench.turn("side", "顺便问", 100);
        bench.end("side", 90);
        bench.end("done", 42);
        bench.append("one", &[("model/selection", 50, json!({ "provider": "x", "model": "m3", "reasoningEffort": "low" }))]);
        bench.process(10, &WEB, "/work", 600, &["main", "one", "two", "done", "side"]);
        let shape = |found: &[Session]| found[0].agents.iter().map(|agent| (agent.id.clone(), agent.parent.clone(), agent.depth)).collect::<Vec<_>>();
        let (one, two) = (("one".to_string(), None, 0), ("two".to_string(), Some("one".to_string()), 1));
        let found = bench.scan();
        assert_eq!((found.len(), found[0].state, shape(&found)), (1, State::Busy, vec![one.clone(), two]));
        let agent = &found[0].agents[0];
        assert_eq!((agent.title.as_deref(), agent.model.as_deref(), agent.effort.as_deref()), (Some("查看甲"), Some("m3"), Some("low")));
        assert_eq!((agent.started, agent.active, agent.kind.as_deref()), (Some(bench.at(50)), Some(bench.at(50)), None), "类型与上级相同的不写明");
        assert_eq!(found[0].agents[1].kind.as_deref(), Some("explore"));
        bench.end("main", 30);
        assert_eq!(bench.state(), (State::Background, None, Some(bench.at(30))));
        // 子代理等待授权，即会话等待处理
        bench.append("two", &[("approval/asked", 25, json!({ "id": "p", "toolName": "bash" }))]);
        assert_eq!(bench.state(), (State::Waiting, Some(Waiting::Permission), Some(bench.at(25))));
        bench.append("two", &[("approval/decided", 24, json!({ "id": "p", "outcome": "rejected" }))]);
        // 上级先结束的，归于再上一级
        bench.end("one", 20);
        assert_eq!(shape(&bench.scan()), [("two".to_string(), None, 0)]);
        bench.end("two", 15);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(30))));
        // 后台命令。其他会话分出时带来的、上次运行遗留的，不算在内
        let job = |id: &str, owner: &str| json!({ "jobId": id, "owner": owner, "kind": "bash", "label": "x" });
        bench.append("main", &[("job/registered", 900, job("old", "main")), ("job/registered", 35, job("other", "origin")), ("job/registered", 34, job("j", "main"))]);
        assert_eq!((bench.scan()[0].state, bench.scan()[0].commands), (State::Background, 1));
        bench.append("main", &[("job/settled", 5, job("j", "main"))]);
        assert_eq!((bench.scan()[0].state, bench.scan()[0].commands), (State::Idle, 0));
        // 编号与上级相同的，内容有误
        bench.create("twin", ",\"id\":\"main\",\"parentSession\":\"main\",\"origin\":\"subagent\"");
        bench.machine.clear();
        bench.process(12, &WEB, "/work", 600, &["main", "twin"]);
        assert_eq!(bench.ids(), ["main"]);
        // 上级没有打开的，不单独列出
        bench.machine.clear();
        bench.process(11, &WEB, "/work", 600, &["one", "two"]);
        assert!(bench.scan().is_empty());
    }

    #[test]
    fn a_crash_leaves_nothing_running() {
        let mut bench = Bench::new(".dsh");
        bench.create("a", "");
        bench.turn("a", "开始", 300);
        bench.append("a", &[("approval/asked", 290, json!({ "id": "p", "toolName": "bash" }))]);
        // 另一会话正在执行，此会话只留下记录
        bench.create("b", "");
        bench.turn("b", "开始", 20);
        bench.process(10, &CLI, "/work", 60, &["b"]);
        assert_eq!(bench.ids(), ["b"]);
        // 再次打开，而上次中断的一轮尚未补上结尾
        bench.machine.clear();
        bench.process(11, &CLI, "/work", 60, &["a"]);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(290))));
        bench.append("a", &[("turn/end", 290, json!({ "turn": 1, "reason": { "kind": "interrupted" } })), ("session/end-seed", 50, json!({}))]);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(290))));
    }

    #[test]
    fn reads_only_what_was_added() {
        let mut bench = Bench::new(".dsh");
        bench.create("a", "");
        bench.turn("a", "开始", 60);
        bench.create("closed", "");
        bench.process(10, &CLI, "/work", 600, &["a"]);
        let size = std::fs::metadata(bench.log("a")).unwrap().len();
        assert_eq!(bytes_read(|| assert_eq!(bench.state().0, State::Busy)), size, "没有打开的不读取");
        assert_eq!(bytes_read(|| assert_eq!(bench.state().0, State::Busy)), 0);
        let added = bench.append("a", &[("tool/call", 50, json!({ "turn": 1, "callId": "c", "name": "bash", "arguments": "" }))]);
        assert_eq!(bytes_read(|| assert_eq!(bench.state().0, State::Busy)), added);
        // 写到一半的一帧留待下次
        let last = frame(&bench.lines(&[("turn/end", 40, json!({ "turn": 1 }))]));
        let mut file = std::fs::OpenOptions::new().append(true).open(bench.log("a")).unwrap();
        file.write_all(&last[..last.len() - 3]).unwrap();
        assert_eq!(bench.state().0, State::Busy);
        file.write_all(&last[last.len() - 3..]).unwrap();
        assert_eq!(bytes_read(|| assert_eq!(bench.state().0, State::Idle)), last.len() as u64);
        // 写入失败时，对方截去最后一批再写；不论此时比读过的短还是长，都从头读起
        for (longer, ago) in [(false, 30), (true, 20)] {
            let before = bench.reader.logs[&bench.log("a")].offset;
            // Windows 上只能追加的句柄不能截短文件
            std::fs::OpenOptions::new().write(true).open(bench.log("a")).unwrap().set_len(size).unwrap();
            let noise: String = (0..if longer { 900u32 } else { 0 }).map(|at| char::from_u32(0x4E00 + at * 7).unwrap()).collect();
            bench.append("a", &[("session/title", ago, json!({ "title": "改写", "noise": noise })), ("turn/start", ago, json!({ "turn": 2 }))]);
            assert_eq!(std::fs::metadata(bench.log("a")).unwrap().len() > before, longer);
            assert_eq!(bench.state(), (State::Busy, None, Some(bench.at(ago))));
        }
    }

    #[test]
    fn large_records_are_read_in_parts() {
        let mut bench = Bench::new(".dsh");
        bench.create("a", "");
        bench.turn("a", "开始", 60);
        // 难以压缩的内容，一帧即超过每次读取的长度
        let mut seed = 1u64;
        let noise: String = (0..WINDOW + WINDOW / 2)
            .map(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                char::from(b'0' + (seed >> 33) as u8 % 64).to_ascii_lowercase()
            })
            .filter(|letter| *letter != '\\')
            .collect();
        for _ in 0..2 {
            bench.append("a", &[("assistant/message", 50, json!({ "text": noise }))]);
        }
        bench.end("a", 40);
        bench.process(10, &CLI, "/work", 600, &["a"]);
        assert!(std::fs::metadata(bench.log("a")).unwrap().len() > 2 * WINDOW);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(40))));
    }

    #[test]
    fn guesses_the_process_without_a_lock() {
        let mut bench = Bench::new(".dsh");
        for (id, ago) in [("busy", 20), ("early", 500), ("last", 60), ("other", 70), ("stale", 7200)] {
            bench.create(id, "");
            std::fs::remove_file(bench.folder(id).join(LOCK)).unwrap();
            bench.turn(id, "开始", ago);
            if id != "busy" {
                bench.end(id, ago - 5);
            }
        }
        bench.append("other", &[("workspace-root/change", 66, json!({ "cwd": "/elsewhere" }))]);
        for (id, ago) in [("busy", 20), ("early", 495), ("last", 30), ("other", 65), ("stale", 7195)] {
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(bench.at(ago) as u64);
            std::fs::OpenOptions::new().append(true).open(bench.log(id)).unwrap().set_modified(time).unwrap();
        }
        // 每个进程对应最近的一个，正在执行的一律列出
        bench.process(10, &CLI, "/work", 400, &[]);
        assert_eq!(bench.ids(), ["busy"]);
        bench.end("busy", 35);
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(bench.at(35) as u64);
        std::fs::OpenOptions::new().append(true).open(bench.log("busy")).unwrap().set_modified(time).unwrap();
        assert_eq!(bench.ids(), ["last"]);
        // 网页版执行各处的会话，其中只取近来有改动的
        bench.process(11, &["node", r"C:\npm\node_modules\@deepseek-ai\dsh\lib\bin.js", "web"], "/", 9000, &[]);
        assert_eq!(bench.scan().iter().map(|session| (session.id.as_str(), session.pid)).collect::<Vec<_>>(), [("busy", 11), ("early", 11), ("last", 10), ("other", 11)]);
    }

    #[test]
    fn follows_the_folder_given_to_the_process() {
        let mut bench = Bench::new(".dsh");
        bench.create("a", "");
        bench.turn("a", "旧", 60);
        // 关闭压缩，且格式更新后旧的文件仍在
        std::fs::rename(bench.log("a"), bench.folder("a").join("session.v3.jsonl.zstd")).unwrap();
        let plain = bench.folder("a").join("session.v4.jsonl");
        let turn = bench.lines(&[("turn/start", 9, json!({})), ("turn/end", 8, json!({}))]);
        std::fs::write(&plain, format!("{{\"type\":\"session\",\"id\":\"a\",\"cwd\":\"/work\"}}\n{turn}{{\"type\":\"turn/st")).unwrap();
        std::fs::write(bench.folder("a").join("session.v5.jsonl.0a1b.tmp"), "").unwrap();
        std::fs::create_dir_all(bench.place.join("moved")).unwrap();
        std::fs::rename(bench.place.join(".dsh"), bench.place.join("moved/dsh")).unwrap();
        let lock = bench.place.join("moved/dsh/sessions/--work--/a").join(LOCK);
        let folder = bench.place.to_string_lossy().into_owned();
        bench.machine.add(10, &CLI, &folder, bench.at(600), vec![lock.clone()]);
        // 与此工具无关的，即使打开着也不算
        bench.machine.add(11, &["node", "/work/dsh.js"], "/work", bench.at(600), vec![lock]);
        assert!(bench.scan().is_empty());
        for path in [bench.place.join("moved/dsh").to_string_lossy().as_ref(), "moved/dsh", "~/moved/dsh"] {
            bench.machine.set(10, "DSH_HOME", path);
            let found = bench.scan();
            assert_eq!((found.len(), found[0].pid, found[0].state, found[0].since), (1, 10, State::Idle, Some(bench.at(8))), "{path}");
        }
    }
    #[test]
    fn a_newer_format_is_not_guessed() {
        let mut bench = Bench::new(".dsh");
        bench.create("a", "");
        bench.turn("a", "开始", 60);
        bench.process(10, &CLI, "/work", 600, &["a"]);
        assert_eq!(bench.state().0, State::Busy);
        // 旧的文件仍停在执行中，不能据以推断
        std::fs::copy(bench.log("a"), bench.folder("a").join("session.v5.jsonl.zstd")).unwrap();
        bench.now += 10_000;
        assert_eq!(bytes_read(|| assert!(bench.scan().is_empty())), 0);
    }
}
