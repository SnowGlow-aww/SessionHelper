//! 手机页面所需的数据：会话、性能与用量，字段与原版 `PhoneData.swift` 相同（由 fixtures/phone/ 核对）。数值的写法用 `usage::format`。
//!
//! 文字按手机的语言写成，因此凡由状态中取得的说明，都据其含义重新写出。

use crate::context::App;
use crate::contract::*;
use crate::i18n::{self, recorded};
use crate::sources::tool_name;
use crate::usage::format::{self, elapsed, memory, percent};
use crate::{t, tc, themes};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// 两组字段合为一个对象
fn merged(mut first: Value, second: Value) -> Value {
    if let (Some(first), Value::Object(second)) = (first.as_object_mut(), second) {
        first.extend(second);
    }
    first
}

/// 图标的名称与样式
fn tool(app: &App, name: &str) -> Value {
    json!({ "tool": crate::icons::key(name), "look": app.icons.look(name) })
}

fn tool_key(tool: Tool) -> &'static str {
    ["claude", "codex", "antigravity"][tool as usize]
}

/// 颜色的序号 → 浅色与深色下的颜色
fn palette(app: &App) -> impl Fn(u32) -> Value {
    let theme = themes::current(&app.settings.get().app.appearance);
    let (light, dark) = (themes::series(&theme.light, false), themes::series(&theme.dark, true));
    move |index| json!([light[index as usize % light.len()], dark[index as usize % dark.len()]])
}

fn seconds(at: Option<Millis>) -> Value {
    at.map_or(Value::Null, |at| json!(at as f64 / 1000.0))
}

// ───────────── 会话 ─────────────

pub fn sessions(app: &App) -> Value {
    let (settings, now) = (app.settings.get(), crate::demo::now());
    let (state, options) = (app.sessions.state().borrow().clone(), &settings.app.sessions);
    let color = palette(app);
    let used = |usage: &ModelUse| json!({ "model": usage.model_name, "effort": usage.effort_name, "color": color(usage.color) });
    let tally = |uses: &[UseCount]| uses.iter().map(|item| merged(used(&item.usage), json!({ "count": item.count }))).collect::<Vec<_>>();
    let agent = |agent: &Agent| {
        let mut item = merged(used(&agent.usage), json!({ "id": agent.id, "title": agent.title, "depth": agent.depth, "since": seconds(agent.started_at) }));
        if let Some(phase) = &agent.phase {
            item["phase"] = json!(phase);
        }
        let quiet = i64::from(options.quiet_minutes) * 60_000;
        if let Some(last) = agent.last_activity.filter(|last| quiet > 0 && now - last > quiet) {
            item["quiet"] = json!(elapsed(Some(last), now));
        }
        item
    };
    let session = |session: &Session| {
        let label = match session.state {
            Activity::Waiting => t!("等待处理"),
            Activity::Background => t!("后台"),
            Activity::Other => session.label.clone(),
            state => activity(state),
        };
        let mut item = merged(used(&session.usage), tool(app, tool_key(session.tool)));
        item = merged(item, json!({
            "id": session.id, "name": name(session), "toolName": tool_name(session.tool), "state": key(session.state), "label": label, "since": seconds(session.state_since),
            "ultracode": session.ultracode, "commands": session.commands, "agents": session.agents.iter().map(agent).collect::<Vec<_>>(),
        }));
        if session.state == Activity::Waiting {
            item["reason"] = json!(match session.reason {
                Some(WaitReason::Question) => t!("等待回答"),
                Some(WaitReason::Permission) => tc!("请求授权", "简短"),
                _ => tc!("等待处理", "简短"),
            });
        }
        item["workflows"] = session.workflows.iter().map(|flow| json!({
            "id": flow.id, "name": flow.name, "running": flow.running.len(), "finished": flow.finished, "failed": flow.failed, "limited": flow.limited, "since": seconds(flow.started_at),
            "uses": tally(&flow.uses), "agents": flow.running.iter().map(agent).collect::<Vec<_>>(),
        })).collect();
        let cloud = if options.show_cloud { session.cloud.as_slice() } else { &[] };
        item["cloud"] = cloud.iter().map(|task| json!({
            "title": recorded(&task.title), "link": app.sessions.cloud_link(&task.id).unwrap_or_default(), "state": task.state.map(key), "label": task.state.map(activity).unwrap_or_default(),
        })).collect();
        item
    };
    json!({
        "agents": state.summary.agents, "workflows": state.summary.workflows, "running": state.summary.running, "open": state.summary.open,
        "waiting": state.sessions.iter().filter(|session| session.state == Activity::Waiting).map(name).collect::<Vec<_>>(),
        "uses": tally(&state.summary.uses),
        "sessions": state.sessions.iter().filter(|session| options.show_idle || session.state != Activity::Idle).map(session).collect::<Vec<_>>(),
    })
}

/// 没有名称的会话，其名称随语言而定
fn name(session: &Session) -> String {
    if session.raw_name.is_empty() { session.name.clone() } else { recorded(&session.raw_name) }
}

fn key(state: Activity) -> &'static str {
    match state {
        Activity::Busy | Activity::Other => "busy",
        Activity::Background => "background",
        Activity::Waiting => "waiting",
        Activity::Idle => "idle",
    }
}

fn activity(state: Activity) -> String {
    match state {
        Activity::Busy | Activity::Other => t!("运行中"),
        Activity::Waiting => t!("等待处理"),
        Activity::Background => t!("后台运行中"),
        Activity::Idle => t!("空闲"),
    }
}

// ───────────── 性能 ─────────────

pub fn performance(app: &App) -> Value {
    i18n::as_application(|| app.monitor.watch_remotely());
    let (sample, state) = (app.monitor.sample().borrow().clone(), app.monitor.state().borrow().clone());
    let mut rows: Vec<&PerformanceRow> = sample.rows.iter().collect();
    rows.sort_by(|a, b| b.figures.cpu.total_cmp(&a.figures.cpu).then_with(|| b.figures.memory.cmp(&a.figures.memory)));
    let measured = |value: Option<f64>| value.filter(|_| sample.measured).map_or_else(|| "—".to_string(), percent);
    let figures = |figures: &Figures| json!({ "cpu": measured(Some(figures.cpu)), "memory": memory(figures.memory), "gpu": measured(figures.gpu) });
    // 占本机全部能力的比例，0–1
    let share = |figures: &Figures| {
        let part = |value: f64| (value.clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
        let (cpu, gpu) = if sample.measured { (figures.cpu, figures.gpu.unwrap_or_default()) } else { (0.0, 0.0) };
        json!({ "cpu": part(cpu / f64::from(sample.cores.max(1) * 100)), "memory": part(figures.memory as f64 / sample.load.memory.max(1) as f64), "gpu": part(gpu / 100.0) })
    };
    let total = Figures {
        cpu: rows.iter().map(|row| row.figures.cpu).sum(),
        memory: rows.iter().map(|row| row.figures.memory).sum(),
        gpu: rows.iter().filter_map(|row| row.figures.gpu).reduce(|a, b| a + b),
    };
    let (level, title) = match sample.load.level {
        PressureLevel::Normal => ("normal", t!("正常")),
        PressureLevel::Warning => ("warning", t!("偏高")),
        PressureLevel::Critical => ("critical", t!("告急")),
    };
    let text = if sample.load.level == PressureLevel::Normal { t!("内存压力 {0}%", sample.load.percent) } else { t!("内存压力 {0}%，{1}", sample.load.percent, title) };
    let row = |row: &PerformanceRow| {
        let processes = row.processes.iter().take(12).map(|process| merged(figures(&process.figures), json!({ "name": process.name, "pid": process.key.pid, "paused": process.paused })));
        let item = json!({ "id": row.id, "name": recorded(&row.name), "share": share(&row.figures), "processes": processes.collect::<Vec<_>>() });
        merged(merged(figures(&row.figures), tool(app, tool_key(row.tool))), item)
    };
    json!({
        "total": figures(&total), "share": share(&total), "cores": sample.cores, "installed": memory(sample.load.memory), "swap": memory(sample.load.swap),
        "pressure": { "level": level, "title": title, "percent": sample.load.percent, "text": text },
        "rows": rows.into_iter().map(row).collect::<Vec<_>>(),
        "paused": state.paused.iter().map(|item| json!({ "name": item.process, "session": recorded(&item.session), "memory": memory(item.memory), "at": seconds(Some(item.at)), "reason": recorded(&item.reason) })).collect::<Vec<_>>(),
        "history": state.history.iter().take(20).map(|item| json!({ "title": retold(item), "at": seconds(Some(item.at)), "reason": recorded(&item.reason) })).collect::<Vec<_>>(),
    })
}

/// 干预记录的标题已按应用的语言写成，如“已暂停 node（3 个进程） · 文档站改版”；手机的语言不同时，据同样的写法拆开，重新写出
fn retold(item: &Intervention) -> String {
    let done = |name: &str| match item.kind {
        InterventionKind::LowerPriority => t!("已降低优先级 {0}", name),
        InterventionKind::Pause => t!("已暂停 {0}", name),
        InterventionKind::Resume => t!("已恢复 {0}", name),
        InterventionKind::Terminate => t!("已结束 {0}", name),
    };
    let several = |name: &str, count: &str| t!("{0}（{1} 个进程）", name, count);
    let take = || -> Option<String> {
        let (left, session) = item.title.rsplit_once(" · ")?;
        let (before, after) = split(&i18n::as_application(|| done("\u{1}")), "\u{1}")?;
        let name = left.strip_prefix(&before)?.strip_suffix(&after)?;
        // 同名进程不止一个时注明了数量
        let (open, close) = split(&i18n::as_application(|| several("", "\u{1}")), "\u{1}")?;
        let counted = name.strip_suffix(&close).and_then(|name| name.rsplit_once(&open)).filter(|(_, count)| count.parse::<u32>().is_ok());
        let name = counted.map_or_else(|| name.to_string(), |(name, count)| several(name, count));
        Some(format!("{} · {}", done(&name), recorded(session)))
    };
    if i18n::current() == i18n::application() { item.title.clone() } else { take().unwrap_or_else(|| item.title.clone()) }
}

fn split(text: &str, mark: &str) -> Option<(String, String)> {
    text.split_once(mark).map(|(before, after)| (before.into(), after.into()))
}

// ───────────── 用量 ─────────────

/// 与电脑上可选的范围一致。自定义时另有 from 与 to（秒）；没有 to 则直到现在。无法识别的为 `None`
pub fn range(query: &HashMap<String, String>, now: Millis) -> Option<UsageRange> {
    let moment = |key: &str| {
        let at = query.get(key)?.parse::<f64>().ok()?;
        (0.0..=now as f64 / 1000.0 + 366.0 * 86_400.0).contains(&at).then(|| at.round() as Millis * 1000)
    };
    match query.get("range").map_or("today", String::as_str) {
        "custom" => {
            let from = moment("from")?;
            if !query.contains_key("to") {
                return (from < now).then_some(UsageRange::Custom { from, to: None });
            }
            let to = moment("to")?;
            (from < to).then_some(UsageRange::Custom { from, to: Some(to) })
        }
        "today" => Some(UsageRange::Today),
        "day" => Some(UsageRange::Day),
        "week" => Some(UsageRange::Week),
        "twoWeeks" => Some(UsageRange::TwoWeeks),
        "month" => Some(UsageRange::Month),
        "all" => Some(UsageRange::All),
        _ => None,
    }
}

/// 无法识别的采用 Tokens
pub fn metric(query: &HashMap<String, String>) -> UsageMetric {
    query.get("metric").and_then(|metric| serde_json::from_value(json!(metric)).ok()).unwrap_or(UsageMetric::Tokens)
}

pub async fn usage(app: &App, range: UsageRange, metric: UsageMetric) -> Value {
    let query = UsageQuery { range, app: None, session: None, metric, compact: true };
    match app.usage.report(query).await {
        Ok(report) => written(app, &report, &app.usage.status().borrow().money.clone()),
        Err(error) => json!({ "problem": error.message }),
    }
}

fn written(app: &App, report: &UsageReport, money: &Money) -> Value {
    let (metric, totals, none) = (report.query.metric, &report.totals, || "—".to_string());
    let color = palette(app);
    // 图中的费用已换算为显示币种
    let shown = Money { rate: 1.0, ..money.clone() };
    // 没有请求时写“—”：0 表示有数据而结果为零
    let when = |text: String| if totals.requests > 0 { text } else { none() };
    let marked = |timing: &Timing, text: Option<String>| text.map_or_else(none, |text| if timing.estimated { format!("≈{text}") } else { text });
    let timing = |metric: UsageMetric, value: Option<f64>| when(marked(&totals.timing, value.map(|value| format::metric(metric, value, money))));
    let average = when(format::full(totals.cost / totals.requests.max(1) as f64, 3, money));
    // 数额较大时略去小数，以免挤占位置
    let cost = when(format::full(totals.cost, if totals.cost * money.rate >= 10_000.0 { 0 } else { 2 }, money));
    let tile = |title: String, value: String, detail: String| json!({ "title": title, "value": value, "detail": detail });
    let tiles = [
        tile("Tokens".into(), when(format::tokens(totals.tokens)), t!("输出 {0}", when(format::tokens(report.parts.output)))),
        tile(t!("费用"), cost, t!("每次 {0}", average)),
        tile(t!("请求"), when(format::integer(totals.requests)), t!("每次 {0}", timing(UsageMetric::Duration, totals.timing.duration))),
        tile(t!("缓存命中率"), when(totals.hit_rate.map_or_else(none, format::rate)), t!("命中 {0}", when(format::tokens(report.parts.cached)))),
        tile("TPS".into(), timing(UsageMetric::Speed, totals.timing.speed), t!("输出速度")),
        tile("TTFT".into(), timing(UsageMetric::FirstToken, totals.timing.first_token), t!("首字延迟")),
    ];
    let bar = |bar: &UsageBar| {
        let sum: f64 = bar.values.iter().sum();
        let total = match metric {
            UsageMetric::Tokens | UsageMetric::Requests => format::integer(sum as u64),
            UsageMetric::Cost => format::full(sum, 2, &shown),
            _ => bar.ratio.map_or_else(none, |ratio| format::metric(metric, ratio, money)),
        };
        let short = |value: &f64| if metric == UsageMetric::Cost { format::short(*value, &shown) } else { format::metric(metric, *value, money) };
        let (values, texts) = if report.additive { (bar.values.clone(), bar.values.iter().map(short).collect()) } else { (vec![bar.ratio.unwrap_or_default()], vec![]) };
        json!({ "label": bar.label, "title": bar.title, "total": total, "values": values, "texts": texts })
    };
    let row = |figures: &UsageFigures, unpriced: bool| -> Map<String, Value> {
        let timing = &figures.timing;
        let fields = json!({
            "tokens": format::tokens(figures.tokens), "cost": if unpriced { t!("未定价") } else { format::full(figures.cost, 2, money) }, "requests": format::integer(figures.requests),
            "speed": marked(timing, timing.speed.map(format::speed)), "first": marked(timing, timing.first_token.map(format::first_token)),
        });
        fields.as_object().cloned().unwrap_or_default()
    };
    let model = |model: &UsageModelRow| {
        let efforts = model.efforts.iter().map(|item| {
            merged(row(&item.figures, item.unpriced).into(), json!({ "name": item.effort.clone().unwrap_or_else(|| t!("未记录 effort")), "known": item.effort.is_some() }))
        });
        let item = json!({ "id": format!("{}|{}", model.app, model.model), "name": model.name, "color": color(model.color), "efforts": efforts.collect::<Vec<_>>() });
        merged(merged(row(&model.figures, model.unpriced).into(), tool(app, &model.app)), item)
    };
    let unit = match report.unit {
        _ if report.bars.len() < 2 => t!("合计"),
        BarUnit::Hour => t!("按小时"),
        BarUnit::Day => t!("按天"),
        BarUnit::Week => t!("按周"),
        BarUnit::Month => t!("按月"),
    };
    json!({
        "empty": totals.requests == 0, "unit": unit, "tiles": tiles, "ticks": report.ticks, "layered": report.additive,
        "groups": report.groups.iter().map(|group| json!({ "name": group.name, "color": color(group.color) })).collect::<Vec<_>>(),
        "bars": report.bars.iter().map(bar).collect::<Vec<_>>(),
        "models": report.models.iter().map(model).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn demo() -> App {
        let app = App::demo(crate::sys::demo::system());
        // 与 fixtures/phone/ 生成时相同：图标均用内置的
        app.settings.update(|settings, _| settings.appearance.language = LanguageChoice::System).unwrap();
        app
    }

    /// 字段与类型相同；列表逐个比较其元素的字段
    fn same_shape(at: &str, a: &Value, b: &Value) {
        match (a, b) {
            (Value::Object(a), Value::Object(b)) => {
                let keys = |map: &Map<String, Value>| map.keys().cloned().collect::<BTreeSet<_>>();
                assert_eq!(keys(a), keys(b), "{at}");
                a.iter().for_each(|(key, value)| same_shape(&format!("{at}.{key}"), value, &b[key]));
            }
            (Value::Array(a), Value::Array(b)) => {
                assert_eq!(a.len(), b.len(), "{at}");
                a.iter().zip(b).for_each(|(a, b)| same_shape(&format!("{at}[]"), a, b));
            }
            // 原版以数字标识各行，这里为文字，页面只用来对应
            (Value::String(_), Value::Number(_)) if at.ends_with(".id") => {}
            _ => assert_eq!(std::mem::discriminant(a), std::mem::discriminant(b), "{at}: {a} {b}"),
        }
    }

    /// 去掉因生成的时刻、颜色的分配次序与标识的写法而不同的
    fn settled(mut value: Value) -> Value {
        match &mut value {
            Value::Object(map) => {
                for key in ["since", "at", "color", "label", "title", "id"] {
                    // 时段的名称随日期而定；会话的状态与各格的标题则应相同
                    if !["title", "label"].contains(&key) || map.contains_key("texts") {
                        map.shift_remove(key);
                    }
                }
                map.values_mut().for_each(|value| *value = settled(value.take()));
            }
            Value::Array(list) => list.iter_mut().for_each(|value| *value = settled(value.take())),
            // 1 与 1.0 相同，且不计末位的误差
            Value::Number(number) => value = json!((number.as_f64().unwrap() * 1e6).round() / 1e6),
            _ => {}
        }
        value
    }

    /// 与原版的应答逐项相同，中英文各一次
    #[tokio::test]
    async fn same_as_the_original() {
        macro_rules! fixture {
            ($name:literal) => { [serde_json::from_str::<Value>(include_str!(concat!("../../../fixtures/phone/", $name, ".json"))).unwrap(), serde_json::from_str::<Value>(include_str!(concat!("../../../fixtures/phone/", $name, ".en.json"))).unwrap()] };
        }
        let [sessions_, performance_] = [fixture!("sessions"), fixture!("performance")];
        let usages = [("today", "tokens", fixture!("usage-today-tokens")), ("week", "tokens", fixture!("usage-week-tokens")), ("week", "cost", fixture!("usage-week-cost")), ("week", "speed", fixture!("usage-week-speed")), ("month", "hitRate", fixture!("usage-month-hitRate")), ("all", "requests", fixture!("usage-all-requests"))];
        for (index, language) in [Language::Chinese, Language::English].into_iter().enumerate() {
            i18n::answer_in(language, async {
                let app = demo();
                let given = sessions(&app);
                same_shape("sessions", &given, &sessions_[index]);
                assert_eq!(settled(given), settled(sessions_[index].clone()));
                let given = performance(&app);
                same_shape("performance", &given, &performance_[index]);
                if language == Language::Chinese {
                    assert_eq!(settled(given), settled(performance_[index].clone()));
                }
                for (name, metric_, fixtures) in &usages {
                    let query = HashMap::from([("range".to_string(), name.to_string()), ("metric".to_string(), metric_.to_string())]);
                    let given = usage(&app, range(&query, crate::demo::now()).unwrap(), metric(&query)).await;
                    same_shape(name, &given, &fixtures[index]);
                    assert_eq!(settled(given), settled(fixtures[index].clone()), "{name} {metric_}");
                }
            }).await;
        }
    }

    #[test]
    fn titles_are_retold() {
        let item = |kind, title: &str| Intervention { id: "1".into(), at: 0, kind, title: title.into(), session: String::new(), memory: 0, reason: String::new(), automatic: true };
        i18n::with(Language::English, || {
            assert_eq!(retold(&item(InterventionKind::Pause, "已暂停 node（3 个进程） · 文档站改版")), "Paused node (3 processes) · 文档站改版");
            assert_eq!(retold(&item(InterventionKind::Terminate, "已结束 a · b · 未命名会话")), "Ended a · b · Untitled session");
            assert_eq!(retold(&item(InterventionKind::Resume, "别的写法")), "别的写法");
        });
        assert_eq!(i18n::with(Language::Chinese, || retold(&item(InterventionKind::Pause, "已暂停 node · x"))), "已暂停 node · x");
    }

    #[test]
    fn ranges() {
        let now = 1_797_960_000_000;
        let read = |given: &[(&str, &str)]| range(&given.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect(), now);
        assert_eq!([read(&[]), read(&[("range", "twoWeeks")]), read(&[("range", "day")]), read(&[("range", "别的")])], [Some(UsageRange::Today), Some(UsageRange::TwoWeeks), Some(UsageRange::Day), None]);
        let (from, to) = (now / 1000 - 3 * 86_400, now / 1000 - 86_400);
        let (first, last, later) = (from.to_string(), to.to_string(), (now / 1000 + 60).to_string());
        assert_eq!(read(&[("range", "custom"), ("from", &first), ("to", &last)]), Some(UsageRange::Custom { from: from * 1000, to: Some(to * 1000) }));
        assert_eq!(read(&[("range", "custom"), ("from", &first)]), Some(UsageRange::Custom { from: from * 1000, to: None }), "没有结束时间时直到现在");
        for bad in [vec![("from", last.as_str()), ("to", &first)], vec![("to", &last)], vec![("from", "昨天")], vec![("from", "-5")], vec![("from", "nan")], vec![("from", "1e300")], vec![("from", &later)]] {
            assert_eq!(read(&[&[("range", "custom")], bad.as_slice()].concat()), None, "{bad:?}");
        }
        assert_eq!([metric(&HashMap::new()), metric(&HashMap::from([("metric".into(), "firstToken".into())])), metric(&HashMap::from([("metric".into(), "x".into())]))], [UsageMetric::Tokens, UsageMetric::FirstToken, UsageMetric::Tokens]);
    }
}
