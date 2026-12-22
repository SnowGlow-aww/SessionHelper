//! 各种通知的文字，与原版 `Notifier.swift` 相同。均以当前语言写成；token 由 [`super::Alerts`] 另行填入。

use super::tracker::{Alert, AlertKind};
use crate::contract::{AppSettings, InterventionKind, Millis, Response, WaitReason};
use crate::i18n::recorded;
use crate::sources::tool_name;
use crate::sys::Note;
use crate::t;
use crate::usage::format::{elapsed, memory};
use crate::watch::watchdog::{Finding, Notice};
use crate::watch::{log::Record, pauses::Item};
use std::time::Duration;

pub fn session(alert: &Alert, settings: &AppSettings) -> Note {
    let (session, id) = (&alert.session, &alert.session.id);
    let lasted = |duration: &Millis| elapsed(Some(0), *duration);
    let (body, name) = match &alert.kind {
        AlertKind::NeedsAction => {
            let reason = match session.reason {
                Some(WaitReason::Question) => t!("有提问等待回答"),
                Some(WaitReason::Permission) => t!("请求授权"),
                _ => t!("等待处理"),
            };
            (t!("{0}，请前往 {1} 处理。", reason, tool_name(session.tool)), action_id(id))
        }
        AlertKind::Finished(duration) => (t!("运行已结束，历时 {0}。", lasted(duration)), format!("finished-{id}")),
        AlertKind::Exited(duration) => (t!("会话已退出，运行历时 {0}。", lasted(duration)), format!("finished-{id}")),
        AlertKind::WorkflowFinished(name, count) => (t!("workflow “{0}” 已结束，共 {1} 个代理。", name, count), format!("workflow-{id}-{name}")),
        AlertKind::Limited(count) => (t!("{0} 个代理因请求出错停下，多为达到用量上限。", count), format!("limited-{id}")),
        AlertKind::Quiet(agent) => (t!("代理“{0}”已超过 {1} 分钟没有新输出。", agent, settings.sessions.quiet_minutes), format!("quiet-{id}-{agent}")),
    };
    let sound = if alert.kind == AlertKind::NeedsAction { &settings.alerts.waiting_sound } else { &settings.alerts.finished_sound };
    Note { id: name, group: id.clone(), title: session.name.clone(), body, sound: sound.clone(), ..Note::default() }
}

/// “需要操作”一类的通知，处理后撤回
pub fn action_id(session: &str) -> String {
    format!("action-{session}")
}

/// can_act 为本机能否干预，决定是否说明正在处理
pub fn performance(notice: &Notice, settings: &AppSettings, can_act: bool) -> Note {
    let minutes = |span: &Duration| (span.as_secs_f64() / 60.0) as u64;
    let name = || notice.process.clone().unwrap_or_else(|| t!("进程"));
    let subject = format!("{}-{}", notice.root.map_or(0, |root| root.pid), notice.process.as_deref().unwrap_or_default());
    let (title, body, id) = match &notice.finding {
        Finding::Leak { from, to, span, exhausted_in } => {
            let span = (span.as_secs_f64() / 60.0).round() as u64;
            let body = match exhausted_in.filter(|time| time.as_secs() < 3600) {
                Some(time) => t!("{0} 的内存在 {1} 分钟内由 {2} 增至 {3}，仍在增长，约 {4} 分钟后用尽可用内存。", name(), span, memory(*from), memory(*to), minutes(&time).max(1)),
                None => t!("{0} 的内存在 {1} 分钟内由 {2} 增至 {3}，仍在增长。", name(), span, memory(*from), memory(*to)),
            };
            (t!("疑似内存泄漏"), body, format!("leak-{subject}"))
        }
        Finding::Leftovers { count, memory: used } => {
            (t!("残留进程占用内存"), t!("{0} 共 {1} 个进程已闲置 {2} 分钟以上，占用 {3}。", name(), count, settings.watch.leftover_minutes, memory(*used)), format!("leftover-{subject}"))
        }
        Finding::Limit { total, limit } => (t!("会话内存超过上限"), t!("全部会话共占用 {0}，上限为 {1}。", memory(*total), memory(*limit)), "limit".into()),
        Finding::SessionLimit { memory: used, limit } => {
            (t!("会话内存超过上限"), t!("该会话共占用 {0}，上限为 {1}。", memory(*used), memory(*limit)), format!("session-limit-{}", notice.root.map_or(0, |root| root.pid)))
        }
        Finding::Shortage { percent, swap } => (t!("系统内存不足"), t!("内存压力持续偏高，目前为 {0}%，已使用交换空间 {1}。", percent.min(&100), memory(*swap)), "shortage".into()),
        Finding::Cpu { percent, cores, span } => {
            let mut body = t!("会话占用处理器 {0}%（共 {1} 核），已持续 {2} 分钟。", *percent as u64, cores, minutes(span));
            if can_act && settings.watch.cpu == Response::LowerPriority {
                body += &t!("正在降低占用较多的命令的优先级。");
            }
            (t!("处理器持续占满"), body, "cpu".into())
        }
        Finding::Gpu { percent, span } => (t!("图形处理器持续占满"), t!("会话占用图形处理器 {0}%，已持续 {1} 分钟。", *percent as u64, minutes(span)), "gpu".into()),
        Finding::Elsewhere => {
            (t!("系统内存仍然不足"), t!("已处理占用最多的进程，内存仍然告急。其余会话进程没有增长，暂不处理；请检查会话以外的程序，或结束已暂停的进程。"), "elsewhere".into())
        }
    };
    let urgent = matches!(notice.finding, Finding::Shortage { .. } | Finding::Elsewhere);
    Note { id, title, subtitle: notice.session.as_deref().map(recorded), body, sound: settings.alerts.performance_sound.clone(), urgent, ..Note::default() }
}

/// 例如“已暂停 node（3 个进程） · 文档站改版”
pub fn title(record: &Record) -> String {
    let name = processes(&record.process, record.pids.len());
    let done = match record.kind {
        InterventionKind::LowerPriority => t!("已降低优先级 {0}", name),
        InterventionKind::Pause => t!("已暂停 {0}", name),
        InterventionKind::Resume => t!("已恢复 {0}", name),
        InterventionKind::Terminate => t!("已结束 {0}", name),
    };
    format!("{done} · {}", recorded(&record.session))
}

/// 同名进程不止一个时注明数量
pub fn processes(name: &str, count: usize) -> String {
    if count > 1 { t!("{0}（{1} 个进程）", name, count) } else { name.into() }
}

pub fn intervention(record: &Record, settings: &AppSettings) -> Note {
    let body = t!("{0}。涉及内存 {1}。", recorded(&record.reason), memory(record.memory));
    Note { id: format!("intervention-{}", record.id), title: title(record), body, sound: settings.alerts.performance_sound.clone(), urgent: true, ..Note::default() }
}

/// 暂停没有生效
pub fn slipped(item: &Item, settings: &AppSettings) -> Note {
    let body = t!("该进程暂停后随即又继续运行，之后不再尝试暂停。{0}。", recorded(&item.reason));
    Note { id: paused_id(item), title: t!("未能暂停 {0} · {1}", item.process, recorded(&item.session)), body, sound: settings.alerts.performance_sound.clone(), ..Note::default() }
}

/// 仍处于暂停状态，或原定的结束已取消
pub fn remind(item: &Item, text: &str, settings: &AppSettings) -> Note {
    Note { id: paused_id(item), title: t!("{0} 已暂停 · {1}", item.process, recorded(&item.session)), body: text.into(), sound: settings.alerts.performance_sound.clone(), ..Note::default() }
}

fn paused_id(item: &Item) -> String {
    format!("paused-{}", item.id)
}
