//! FtAi。记录的方式见 [`super::dsh_like`]，这里是它自己的部分。数据文件夹为 `~/.ftai/harness`，可由 `FTAI_HOST_HOME` 指定，
//! 开发版即为 `~/.ftai/harness-dev`。
//!
//! 界面与命令行都连接后台常驻的 `ftai-rust-host`，由它执行全部会话。会话空闲五六分钟、又没有界面打开着它时，它会放掉锁文件，
//! 此后不再列出。
//!
//! 后台执行的命令与由插件发起的提问只存在于内存，得不到：前者运行期间，会话显示为空闲。

use super::dsh_like::{said, Dialect, DshLike, Event, Record};
use super::transcript::Object;
use super::{Process, View, Waiting};
use crate::ftai_config;
use std::ops::RangeInclusive;
use std::path::PathBuf;

pub type Ftai = DshLike<FtAi>;

pub struct FtAi;

impl Dialect for FtAi {
    const NAME: &'static str = "FtAi";
    const VERSIONS: RangeInclusive<u32> = ftai_config::VERSIONS;

    fn running<'a>(view: &'a View) -> Vec<&'a Process> {
        view.running(&["ftai-rust-host"], |_| false)
    }

    /// 相对的路径按启动时所在的文件夹解析
    fn home(view: &View, process: &Process) -> PathBuf {
        match view.environment(process, "FTAI_HOST_HOME") {
            Some(path) => view.folder(process).unwrap_or_default().join(path),
            None => view.home.join(".ftai").join("harness"),
        }
    }

    fn serves(_: &View, _: &Process) -> bool {
        true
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
            // 与 DeepSeek Harness 不同，exit_plan_mode 是把计划交给另一模型执行，不需要用户批准
            "tool/call" if event.name() == Some("ask_user_question") => record.asked(event.text("callId"), Waiting::Question, time),
            "tool/result" if record.is_asking() => {
                record.answered(event.data().and_then(|data| data.get("message")?["toolCallId"].as_str().map(str::to_string)));
            }
            "model/selection" => event.data().iter().for_each(|data| choose(record, data)),
            "request/header" => event.data().as_ref().and_then(|data| data.get("header")?.get("config")?.as_object()).into_iter().for_each(|config| choose(record, config)),
            "session/title" => record.titled(event.text("title")),
            "subagent/descriptor" => record.labelled(event.text("label")),
            "working-directory/change" => record.moved(event.text("cwd")),
            // 自动附上的内容也记作用户的消息，以来源区分
            "user/message" => record.heard(|| event.data().filter(|data| data.get("source").is_some_and(|source| source["kind"] == "user")).as_ref().and_then(said)),
            _ => {}
        }
    }
}

/// 模型名称带有路由，全部显示时会挤掉其后的 effort
fn choose(record: &mut Record, config: &Object) {
    record.chose(config);
    if let Some(model) = &mut record.model {
        *model = ftai_config::bare_model(model).into();
    }
}

#[cfg(test)]
mod tests {
    use super::super::dsh_like::testing::{self, frame};
    use super::super::dsh_like::LOCK;
    use super::super::transcript::testing::bytes_read;
    use super::super::{Millis, State};
    use super::*;
    use serde_json::{json, Value};
    use std::io::Write;

    type Bench = testing::Bench<FtAi>;

    const HOME: &str = ".ftai/harness";
    const HOST: [&str; 2] = ["/Applications/FtAi Desktop.app/Contents/Resources/binaries/ftai-rust-host", "--serve"];
    /// 虚构的内容，各项与 FtAi 0.16.8 实际写入的一致。用量统计的测试也用它
    const SAMPLE: &str = include_str!("../../tests/fixtures/sessions/ftai.v4.jsonl");

    /// 逐条写入，每次都与应有的状态核对
    #[test]
    fn follows_the_sample() {
        let mut bench = Bench::new(HOME);
        let rows: Vec<Value> = SAMPLE.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        let created = rows[0]["createdAt"].as_i64().unwrap();
        bench.create("a", "");
        std::fs::write(bench.log("a"), "").unwrap();
        bench.machine.add(10, &HOST, "/", created - 60_000, vec![bench.folder("a").join(LOCK)]);
        let mut states: Vec<(&str, State, Option<Waiting>, Millis)> = vec![];
        for (line, row) in SAMPLE.lines().zip(&rows) {
            std::fs::OpenOptions::new().append(true).open(bench.log("a")).unwrap().write_all(&frame(&format!("{line}\n"))).unwrap();
            let found = bench.scan();
            let Some(session) = found.first() else {
                assert!(states.is_empty(), "开始第一轮之前不列出，之后一直列出");
                continue;
            };
            let state = (session.state, session.waiting, session.since.unwrap() - created);
            if states.last().map(|(_, state, waiting, since)| (*state, *waiting, *since)) != Some(state) {
                states.push((row["type"].as_str().unwrap(), state.0, state.1, state.2));
            }
        }
        assert_eq!(states, [
            ("turn/start", State::Busy, None, 1000),
            ("approval/asked", State::Waiting, Some(Waiting::Permission), 5020),
            ("approval/decided", State::Busy, None, 1000),
            ("tool/call", State::Waiting, Some(Waiting::Question), 12010),
            ("tool/result", State::Busy, None, 1000),
            // 其间的 exit_plan_mode 不是等待用户
            ("turn/end", State::Idle, None, 23000),
            ("compaction/start", State::Busy, None, 30000),
            ("compaction/end", State::Idle, None, 34010),
        ]);
        let session = &bench.scan()[0];
        assert_eq!((session.title.as_deref(), session.folder.as_deref(), session.model.as_deref(), session.effort.as_deref()), (Some("周报"), Some("/work/site"), Some("model-b"), Some("medium")));
    }

    #[test]
    fn lists_subagents_and_forks() {
        let mut bench = Bench::new(HOME);
        bench.create("main", ",\"agentPreset\":\"ftai\"");
        bench.turn("main", "分头查看", 60);
        bench.child("one", "main", "ftai", "查看甲", 50);
        // 分叉出的会话也写明上级，但自成一个会话
        bench.create("fork", ",\"parentSession\":\"main\",\"isSeeded\":true");
        bench.turn("fork", "另作尝试", 40);
        bench.end("fork", 30);
        bench.process(10, &HOST, "/", 600, &["main", "one", "fork"]);
        let found = bench.scan();
        assert_eq!(found.iter().map(|session| (session.id.as_str(), session.state, session.agents.len())).collect::<Vec<_>>(), [("fork", State::Idle, 0), ("main", State::Busy, 1)]);
        assert_eq!((found[1].agents[0].title.as_deref(), found[1].agents[0].kind.as_deref()), (Some("查看甲"), None));
        bench.end("main", 20);
        assert_eq!(bench.scan()[1].state, State::Background);
        // 结算后即放掉锁文件
        bench.machine.clear();
        bench.process(10, &HOST, "/", 600, &["main", "fork"]);
        assert_eq!(bench.scan()[1].state, State::Idle);
        // 宿主重新启动后，上次中断的一轮不算在执行
        bench.append("main", &[("turn/start", 15, json!({ "turn": 2 }))]);
        bench.machine.clear();
        bench.process(11, &HOST, "/", 5, &["main"]);
        assert_eq!(bench.state(), (State::Idle, None, Some(bench.at(20))));
    }

    #[test]
    fn follows_the_folder_given_to_the_process() {
        let mut bench = Bench::new(HOME);
        bench.create("a", "");
        bench.turn("a", "开始", 60);
        std::fs::rename(bench.place.join(".ftai/harness"), bench.place.join(".ftai/harness-dev")).unwrap();
        let lock = bench.place.join(".ftai/harness-dev/sessions/--work--/a").join(LOCK);
        let folder = bench.place.to_string_lossy().into_owned();
        bench.machine.add(10, &HOST, &folder, bench.at(600), vec![lock]);
        assert!(bench.scan().is_empty());
        for path in [bench.place.join(".ftai/harness-dev").to_string_lossy().as_ref(), ".ftai/harness-dev"] {
            bench.machine.set(10, "FTAI_HOST_HOME", path);
            assert_eq!(bench.ids(), ["a"], "{path}");
        }
        // 另一种工具的进程与它无关
        bench.machine.clear();
        bench.machine.add(11, &["dsh"], &folder, bench.at(600), vec![bench.place.join(".ftai/harness-dev/sessions/--work--/a").join(LOCK)]);
        assert!(bench.scan().is_empty());
    }

    /// Windows 上没有锁文件
    #[test]
    fn lists_recent_sessions_without_a_lock() {
        let mut bench = Bench::new(HOME);
        for (id, ago) in [("busy", 7200), ("recent", 600), ("stale", 7200)] {
            bench.create(id, "");
            std::fs::remove_file(bench.folder(id).join(LOCK)).unwrap();
            bench.turn(id, "开始", ago);
            if id != "busy" {
                bench.end(id, ago - 5);
            }
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(bench.at(ago - 5) as u64);
            std::fs::OpenOptions::new().append(true).open(bench.log(id)).unwrap().set_modified(time).unwrap();
        }
        bench.process(10, &HOST, "/", 9000, &[]);
        assert_eq!(bench.ids(), ["busy", "recent"]);
    }

    #[test]
    fn a_newer_format_is_not_guessed() {
        let mut bench = Bench::new(HOME);
        bench.create("a", "");
        bench.turn("a", "开始", 60);
        bench.process(10, &HOST, "/", 600, &["a"]);
        assert_eq!(bench.state().0, State::Busy);
        // 旧的文件仍停在执行中，不能据以推断
        std::fs::copy(bench.log("a"), bench.folder("a").join("session.v5.jsonl.zstd")).unwrap();
        bench.now += 10_000;
        assert_eq!(bytes_read(|| assert!(bench.scan().is_empty())), 0);
    }
}
