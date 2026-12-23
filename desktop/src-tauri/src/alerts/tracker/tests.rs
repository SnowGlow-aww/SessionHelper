//! 由原版 `tests/alerts.swift` 逐条移植，断言中的说明与原版相同。

use super::*;
use crate::contract::ModelUse;
use crate::settings::defaults;
use AlertKind::*;

const START: Millis = 1_000_000_000;

fn unknown() -> ModelUse {
    ModelUse { model: None, effort: None, model_name: "—".into(), effort_name: "—".into(), color: 0 }
}

fn session(id: &str, state: Activity, since: Millis) -> Session {
    Session {
        id: id.into(),
        tool: Tool::Claude,
        pid: 1,
        name: id.into(),
        raw_name: id.into(),
        state,
        label: String::new(),
        state_since: Some(since),
        usage: unknown(),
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

fn snapshot(sessions: Vec<Session>) -> Snapshot {
    Snapshot { sessions, hidden: vec![] }
}

#[derive(Default)]
struct Scene {
    tracker: AlertTracker,
}

/// 一次扫描；时刻为距开始的秒数
#[derive(Clone)]
struct Scan {
    state: Option<Activity>,
    at: Millis,
    since: Millis,
    settings: AppSettings,
    commands: u32,
    services: u32,
    undeliverable: bool,
}

fn at(state: Activity, at: Millis) -> Scan {
    Scan { state: Some(state), at, since: 0, settings: defaults(), commands: 0, services: 0, undeliverable: false }
}

fn gone(moment: Millis) -> Scan {
    Scan { state: None, ..at(Activity::Idle, moment) }
}

impl Scan {
    fn since(self, since: Millis) -> Self {
        Scan { since, ..self }
    }
    fn with(self, settings: &AppSettings) -> Self {
        Scan { settings: settings.clone(), ..self }
    }
    fn commands(self, commands: u32, services: u32) -> Self {
        Scan { commands, services, ..self }
    }
}

impl Scene {
    fn step(&mut self, scan: Scan) -> Update {
        let sessions = scan.state.map(|state| Session { commands: scan.commands, services: scan.services, ..session("a", state, START + scan.since * 1000) });
        self.tracker.update(&snapshot(sessions.into_iter().collect()), &scan.settings, START + scan.at * 1000, |_| !scan.undeliverable)
    }

    fn quiet(&mut self, scan: Scan) -> bool {
        self.step(scan) == Update::default()
    }

    fn kinds(&mut self, scan: Scan) -> Vec<AlertKind> {
        kinds(self.step(scan))
    }

    fn finished(&mut self, scan: Scan) -> bool {
        self.kinds(scan).iter().any(|kind| matches!(kind, Finished(_)))
    }
}

fn kinds(update: Update) -> Vec<AlertKind> {
    update.alerts.into_iter().map(|alert| alert.kind).collect()
}

use Activity::{Background, Busy, Idle, Waiting};

#[test]
fn waiting_and_finished() {
    let mut s = Scene::default();
    s.step(at(Busy, 0));
    assert!(s.quiet(at(Waiting, 101).since(100)), "刚开始等待时不立即提醒");
    assert_eq!(s.kinds(at(Waiting, 103).since(100)), [NeedsAction], "等待持续片刻后提醒");
    assert!(s.quiet(at(Waiting, 105).since(100)), "同一次等待只提醒一次");
    assert_eq!(s.step(at(Busy, 106).since(106)).resolved, ["a"], "处理后撤回提醒");
    assert_eq!(s.kinds(at(Waiting, 120).since(117)).len(), 1, "再次等待时重新提醒");
    s.step(at(Busy, 121).since(121));
    assert!(s.quiet(at(Idle, 200).since(200)), "刚空闲时不视为结束");
    assert!(s.quiet(at(Busy, 204).since(204)) && s.quiet(at(Idle, 300).since(300)), "随即开始新一轮则不提醒");
    assert_eq!(s.kinds(at(Idle, 309).since(300)), [Finished(300_000)], "全部结束后提醒，并给出总时长");
    assert!(s.quiet(at(Idle, 400).since(300)), "结束只提醒一次");
    s.step(at(Busy, 500).since(500));
    s.step(at(Idle, 520).since(520));
    assert!(!s.finished(at(Idle, 530).since(520)), "运行时长不足时不提醒");
    s.step(at(Busy, 600).since(600));
    s.step(at(Background, 700).since(650).commands(1, 0));
    s.step(at(Idle, 710).since(710));
    assert!(s.finished(at(Idle, 719).since(710)), "后台任务结束后才算运行结束");
    s.step(at(Waiting, 800).since(790));
    assert!(s.quiet(gone(801)) && s.quiet(at(Waiting, 803).since(790)), "记录暂时缺失时，既不撤回也不重复提醒");
    assert!(s.quiet(gone(804)) && s.step(gone(813)).resolved == ["a"], "会话关闭后撤回提醒");
    let mut off = defaults();
    (off.alerts.question, off.alerts.permission, off.alerts.finished) = (false, false, false);
    s.step(at(Busy, 900).with(&off));
    assert!(s.kinds(at(Waiting, 910).since(900).with(&off)).is_empty(), "关闭后不提醒");
    s.step(gone(980).with(&off));
    s.step(gone(989).with(&off));
    let mut again = defaults();
    again.alerts.repeat_minutes = 1;
    assert!(
        s.kinds(at(Waiting, 1000).since(990).with(&again)).len() == 1 && s.kinds(at(Waiting, 1030).since(990).with(&again)).is_empty() && s.kinds(at(Waiting, 1061).since(990).with(&again)).len() == 1,
        "仍未处理时按设定间隔再次提醒"
    );
    s.step(gone(1070).with(&again));
    s.step(gone(1085).with(&again));
    let mut muted = defaults();
    muted.alerts.muted = vec!["A".into()];
    assert!(s.kinds(at(Waiting, 1100).since(1090).with(&muted)).is_empty(), "已静音的会话不提醒");
}

#[test]
fn edge_cases() {
    let mut s = Scene::default();
    s.step(at(Waiting, 0));
    assert!(
        s.kinds(at(Waiting, 5)).len() == 1 && s.quiet(at(Waiting, 12).since(11)) && s.kinds(at(Waiting, 14).since(11)).len() == 1,
        "处理后随即再次等待，两次扫描之间没有间隔时，同样再次提醒"
    );
    let mut s = Scene::default();
    s.step(at(Waiting, 0));
    assert!(s.quiet(Scan { undeliverable: true, ..at(Waiting, 5) }) && s.kinds(at(Waiting, 900)).len() == 1, "暂时不能送达的，待可以送达而仍在等待时再提醒");
    let mut s = Scene::default();
    s.step(at(Busy, 0));
    s.step(at(Busy, 600));
    assert!(s.quiet(gone(602)) && s.kinds(gone(611)) == [Exited(602_000)] && s.quiet(gone(700)), "运行结束后随即退出的会话同样提醒");
    let mut s = Scene::default();
    s.step(at(Busy, 0));
    let mut hidden = defaults();
    hidden.sessions.hidden = vec!["a".into()];
    assert!(s.quiet(gone(600).with(&hidden)) && s.quiet(gone(620).with(&hidden)), "因更改显示范围而消失的会话不算退出");
    let mut s = Scene::default();
    s.step(at(Busy, 0));
    s.step(at(Background, 600).commands(1, 1));
    assert!(s.finished(at(Background, 609).commands(1, 1)), "只剩正在监听端口的服务时视为结束");
    let mut s = Scene::default();
    let mut eager = defaults();
    eager.alerts.finished_ignores_commands = true;
    s.step(at(Busy, 0).with(&eager));
    s.step(at(Background, 600).with(&eager).commands(1, 0));
    assert!(s.finished(at(Background, 609).with(&eager).commands(1, 0)), "可设为不等待后台命令");
}

fn flow(id: &str, name: &str, running: Vec<Agent>, finished: u32, limited: u32) -> Workflow {
    Workflow { id: id.into(), name: name.into(), agents: running, finished, failed: 0, limited, started_at: None, uses: vec![] }
}

fn everything() -> AppSettings {
    let mut all = defaults();
    (all.alerts.workflow_finished, all.alerts.quiet) = (true, true);
    all
}

/// workflow 与代理
#[test]
fn workflows_and_agents() {
    let (mut tracker, all) = (AlertTracker::default(), everything());
    let mut scene = |at: Millis, running: usize, limited: u32, gone: bool, quiet: Millis| {
        let now = START + at * 1000;
        let agents = (0..running).map(|n| Agent {
            id: format!("g{n}"),
            title: format!("代理{n}"),
            phase: None,
            usage: unknown(),
            started_at: None,
            last_activity: Some(now - quiet * 1000),
            parent: None,
            depth: 0,
            outcome: None,
            ended_at: None,
        });
        let flow = flow("w", "审查", agents.collect(), 3, limited);
        let session = Session { workflows: if gone { vec![] } else { vec![flow] }, ..session("b", Busy, START) };
        kinds(tracker.update(&snapshot(vec![session]), &all, now, |_| true))
    };
    assert!(scene(0, 2, 0, false, 0).is_empty(), "运行中的 workflow 不提醒");
    assert!(scene(10, 0, 2, false, 0) == [Limited(2)] && scene(20, 0, 2, false, 0).is_empty(), "代理受限时提醒一次");
    assert!(scene(30, 1, 0, false, 700) == [Quiet("代理0".into())] && scene(40, 1, 0, false, 710).is_empty(), "代理长时间没有输出时提醒一次");
    assert_eq!(scene(50, 0, 0, true, 0), [WorkflowFinished("审查".into(), 4)], "workflow 结束时提醒");

    // 多个 workflow 先后受限
    let mut several = AlertTracker::default();
    let mut limited = |at: Millis, counts: [u32; 2]| {
        let list = counts.iter().enumerate().map(|(index, count)| flow(&format!("w{index}"), "w", vec![], 0, *count));
        let session = Session { workflows: list.collect(), ..session("c", Busy, START) };
        kinds(several.update(&snapshot(vec![session]), &all, START + at * 1000, |_| true))
    };
    assert!(limited(0, [1, 0]) == [Limited(1)] && limited(10, [2, 0]).is_empty() && limited(20, [2, 3]) == [Limited(3)], "另一个 workflow 受限时再次提醒");
}

/// 一个工具的会话同时全部消失，多为用户退出了整个应用
#[test]
fn leaving_together() {
    let run = |left: &[&str]| {
        let mut tracker = AlertTracker::default();
        let (all, settings) = (["a", "b"].map(|id| session(id, Busy, START)), defaults());
        tracker.update(&snapshot(all.to_vec()), &settings, START, |_| true);
        let rest: Vec<Session> = all.iter().filter(|session| !left.contains(&session.id.as_str())).cloned().collect();
        tracker.update(&snapshot(rest.clone()), &settings, START + 600_000, |_| true);
        kinds(tracker.update(&snapshot(rest), &settings, START + 610_000, |_| true)).len()
    };
    assert_eq!((run(&["a", "b"]), run(&["a"])), (0, 1));
}

/// 请求授权与提问分别设置
#[test]
fn permission_and_question() {
    let mut settings = defaults();
    settings.alerts.permission = false;
    let run = |reason: Option<WaitReason>| {
        let session = Session { reason, ..session("a", Waiting, START) };
        kinds(AlertTracker::default().update(&snapshot(vec![session]), &settings, START + 60_000, |_| true)).len()
    };
    assert_eq!((run(Some(WaitReason::Permission)), run(Some(WaitReason::Question)), run(None)), (0, 1, 1));
}
