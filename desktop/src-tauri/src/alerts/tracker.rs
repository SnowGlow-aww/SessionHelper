//! 比较相邻两次扫描，得出应当发出与应当撤回的提醒。移植自原版 `Live/Alerts.swift`。

use crate::sources::running;
use crate::contract::{Activity, Agent, AppSettings, Millis, Session, Tool, ToolOptions, WaitReason, Workflow};
use crate::settings::matches;
use crate::sources::Snapshot;
use std::collections::{HashMap, HashSet};

/// 时长为毫秒
#[derive(Clone, Debug, PartialEq)]
pub enum AlertKind {
    NeedsAction,
    /// 附本次运行的时长
    Finished(Millis),
    /// 运行途中或刚结束时会话随进程退出，附运行时长
    Exited(Millis),
    /// 附 workflow 名称与完成的代理数
    WorkflowFinished(String, u32),
    /// 附因请求出错停下的代理数
    Limited(u32),
    /// 附代理名称
    Quiet(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub session: Session,
    pub kind: AlertKind,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub alerts: Vec<Alert>,
    /// 已处理或已关闭的会话：撤回其“需要操作”提醒
    pub resolved: Vec<String>,
}

struct Track {
    session: Session,
    /// 从扫描结果中消失的时间。记录可能暂时无法读取，片刻后仍未出现才算关闭
    missing_since: Option<Millis>,
    /// 与多个会话同时消失：多为用户退出了整个应用
    left_together: bool,
    /// 已提醒的是哪一次等待
    wait: Option<(Option<Millis>, Option<String>)>,
    run_started: Option<Millis>,
    idle_since: Option<Millis>,
    announced: bool,
    announced_at: Option<Millis>,
    workflows: Vec<Workflow>,
    limited: HashSet<String>,
    quiet: HashSet<String>,
}

impl Track {
    fn new(session: Session) -> Self {
        Track {
            session,
            missing_since: None,
            left_together: false,
            wait: None,
            run_started: None,
            idle_since: None,
            announced: false,
            announced_at: None,
            workflows: vec![],
            limited: HashSet::new(),
            quiet: HashSet::new(),
        }
    }
}

/// 后台任务结束后，会话常会随即开始新一轮；空闲持续片刻才算结束
const IDLE_DELAY: Millis = 8000;
const MINUTE: Millis = 60_000;

#[derive(Default)]
pub struct AlertTracker {
    tracks: HashMap<String, Track>,
    scope: Option<(Vec<String>, ToolOptions)>,
}

impl AlertTracker {
    /// can_deliver 为假时，“需要操作”的提醒暂缓，待可以送达而会话仍在等待时再发出
    pub fn update(&mut self, snapshot: &Snapshot, settings: &AppSettings, now: Millis, can_deliver: impl Fn(&Session) -> bool) -> Update {
        let options = &settings.alerts;
        // 用户更改了显示范围，由此消失的会话并没有退出
        let current = (settings.sessions.hidden.clone(), settings.tools.clone());
        let rescoped = self.scope.as_ref().is_some_and(|scope| *scope != current);
        self.scope = Some(current);
        let mut result = Update::default();
        let mut earlier = std::mem::take(&mut self.tracks);
        for session in &snapshot.sessions {
            let known = earlier.remove(&session.id);
            let is_new = known.is_none();
            let mut track = known.unwrap_or_else(|| Track::new(session.clone()));
            (track.session, track.missing_since) = (session.clone(), None);
            let muted = matches(&session.raw_name, &options.muted);
            let mut alert = |kind: AlertKind| result.alerts.push(Alert { session: session.clone(), kind });
            if session.state == Activity::Waiting {
                let since = session.state_since.unwrap_or(now);
                let wait = Some((session.state_since, session.waiting_for.clone()));
                // 处理后随即再次等待，两次扫描之间没有间隔：按新的一次重新计时
                if track.wait != wait {
                    (track.wait, track.announced_at) = (wait, None);
                }
                let due = match track.announced_at {
                    Some(at) => options.repeat_minutes > 0 && now - at >= Millis::from(options.repeat_minutes) * MINUTE,
                    None => now - since >= Millis::from(options.waiting_delay) * 1000,
                };
                let wanted = if session.reason == Some(WaitReason::Permission) { options.permission } else { options.question };
                if due && !muted && wanted && can_deliver(session) {
                    track.announced = true;
                    track.announced_at = Some(now);
                    alert(AlertKind::NeedsAction);
                }
            } else {
                if track.announced {
                    result.resolved.push(session.id.clone());
                }
                (track.announced, track.announced_at, track.wait) = (false, None, None);
            }
            if is_running(session, options.finished_ignores_commands) {
                track.run_started.get_or_insert(if is_new { session.state_since.unwrap_or(now) } else { now });
                track.idle_since = None;
            } else if let Some(started) = track.run_started {
                let idle = *track.idle_since.get_or_insert(now);
                if now - idle >= IDLE_DELAY {
                    let duration = idle - started;
                    if options.finished && !muted && duration >= Millis::from(options.minimum_run_minutes) * MINUTE {
                        alert(AlertKind::Finished(duration));
                    }
                    (track.run_started, track.idle_since) = (None, None);
                }
            }
            if options.workflow_finished && !muted {
                for flow in track.workflows.iter().filter(|flow| !session.workflows.iter().any(|current| current.id == flow.id)) {
                    alert(AlertKind::WorkflowFinished(flow.name.clone(), flow.finished + running(&flow.agents).count() as u32));
                }
            }
            track.workflows = session.workflows.clone();
            let limited: Vec<&Workflow> = session.workflows.iter().filter(|flow| flow.limited > 0).collect();
            let fresh: u32 = limited.iter().filter(|flow| !track.limited.contains(&flow.id)).map(|flow| flow.limited).sum();
            if options.limited && !muted && fresh > 0 {
                alert(AlertKind::Limited(fresh));
            }
            track.limited = limited.iter().map(|flow| flow.id.clone()).collect();
            let quiet_after = Millis::from(settings.sessions.quiet_minutes) * MINUTE;
            let quiet: Vec<&Agent> = agents(session).filter(|agent| quiet_after > 0 && agent.last_activity.is_some_and(|at| now - at > quiet_after)).collect();
            if options.quiet && !muted {
                for agent in quiet.iter().filter(|agent| !track.quiet.contains(&agent.id)) {
                    alert(AlertKind::Quiet(agent.title.clone()));
                }
            }
            track.quiet = quiet.iter().map(|agent| agent.id.clone()).collect();
            self.tracks.insert(session.id.clone(), track);
        }

        // 一起消失、且该工具再没有其他会话的，多为用户退出了整个应用
        let mut leaving: HashMap<Tool, usize> = HashMap::new();
        for track in earlier.values().filter(|track| track.missing_since.is_none()) {
            *leaving.entry(track.session.tool).or_default() += 1;
        }
        let mut gone: Vec<(String, Track)> = earlier.into_iter().collect();
        gone.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, mut track) in gone {
            let tool = track.session.tool;
            let since = track.missing_since.unwrap_or_else(|| {
                track.left_together = rescoped || leaving.get(&tool).is_some_and(|count| *count > 1) && !snapshot.sessions.iter().any(|session| session.tool == tool);
                now
            });
            track.missing_since = Some(since);
            if now - since < IDLE_DELAY {
                self.tracks.insert(id, track);
                continue;
            }
            if track.announced {
                result.resolved.push(id);
            }
            let Some(started) = track.run_started.filter(|_| !track.left_together && options.finished && !matches(&track.session.raw_name, &options.muted)) else { continue };
            let duration = track.idle_since.unwrap_or(since) - started;
            if duration >= Millis::from(options.minimum_run_minutes) * MINUTE {
                result.alerts.push(Alert { session: track.session, kind: AlertKind::Exited(duration) });
            }
        }
        result
    }
}

/// 正在运行的全部代理，含各 workflow 中的
fn agents(session: &Session) -> impl Iterator<Item = &Agent> {
    session.agents.iter().chain(session.workflows.iter().flat_map(|flow| running(&flow.agents)))
}

/// 是否仍在运行。只剩监听端口的服务时视为已结束，否则启动过开发服务器的会话永远不会“结束”
fn is_running(session: &Session, ignoring_commands: bool) -> bool {
    match session.state {
        Activity::Idle => false,
        Activity::Background => agents(session).next().is_some() || !session.workflows.is_empty() || !(ignoring_commands || session.commands <= session.services),
        _ => true,
    }
}

#[cfg(test)]
mod tests;
