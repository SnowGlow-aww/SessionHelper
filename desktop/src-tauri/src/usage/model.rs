//! 由核心库的统计得出 `UsageReport`。移植自原版 `UsageModel`；手机的 `/api/usage` 也由它得出。

use super::buckets::{self, Calendar};
use super::client::{Client, Log, Scope, SessionStats, Slice, Summary, Timings};
use super::{axis, catalog, format, pricing};
use crate::contract::*;
use crate::sources::{model_name, NameEntry};
use crate::t;
use chrono::TimeZone;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::thread::ScopedJoinHandle;

const DAY: i64 = 86_400;

/// 核心库所用的起止（秒）。多日范围从本地日历的零点算起；全部从 0 开始
pub fn resolve<Z: TimeZone>(range: &UsageRange, now: Millis, calendar: &Calendar<Z>) -> (i64, i64) {
    let end = now.div_euclid(1000);
    let start = match range {
        UsageRange::Today => calendar.midnight(end, 0),
        UsageRange::Day => end - DAY,
        UsageRange::Week => calendar.midnight(end, 6),
        UsageRange::TwoWeeks => calendar.midnight(end, 13),
        UsageRange::Month => calendar.midnight(end, 29),
        UsageRange::All => 0,
        UsageRange::Custom { from, to } => return (from.div_euclid(1000), to.map_or(end, |to| to.div_euclid(1000))),
    };
    (start, end)
}

/// 紧接在前、同样长的时段；“当天”与昨天同一时刻之前相比，全部没有
pub fn previous(range: &UsageRange, start: i64, end: i64) -> Option<(i64, i64)> {
    let days = match range {
        UsageRange::All => return None,
        UsageRange::Day | UsageRange::Custom { .. } => return Some((start - (end - start), start - 1)),
        UsageRange::Today => 1,
        UsageRange::Week => 7,
        UsageRange::TwoWeeks => 14,
        UsageRange::Month => 30,
    };
    Some((start - days * DAY, end - days * DAY))
}

/// 有用量统计的工具，次序即筛选栏的次序，取自 cc-switch 的 KNOWN_APP_TYPES
pub const APPS: [(&str, &str); 17] = [
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("gemini", "Gemini CLI"),
    ("grokbuild", "Grok Build"),
    ("opencode", "OpenCode"),
    ("pi", "Pi"),
    ("mcode", "MiniMax Code"),
    ("kimi", "Kimi Code"),
    ("dsh", "DeepSeek Harness"),
    ("ftai", "FtAi"),
    ("agy", "Antigravity"),
    ("omp", "Oh My Pi"),
    ("copilot", "GitHub Copilot CLI"),
    ("workbuddy", "WorkBuddy"),
    ("codebuddy", "CodeBuddy"),
    ("zcode", "ZCode"),
    ("qoder", "Qoder CLI"),
];

/// 核心库中各工具的名称；不认识的原样返回
pub fn app_name(app: &str) -> String {
    let known = APPS.iter().find(|(id, _)| *id == app).map(|(_, name)| *name);
    known.unwrap_or(if app == "claude-desktop" { "Claude Desktop" } else { app }).into()
}

/// 可以相加的指标。比率与时间不能相加，走势图只画一条线，排序与占比以 Token 代替
pub fn is_additive(metric: UsageMetric) -> bool {
    matches!(metric, UsageMetric::Tokens | UsageMetric::Cost | UsageMetric::Requests)
}

fn weigh(metric: UsageMetric, tokens: u64, cost: f64, requests: u64) -> f64 {
    match metric {
        UsageMetric::Cost => cost,
        UsageMetric::Requests => requests as f64,
        _ => tokens as f64,
    }
}

pub fn sliced(metric: UsageMetric, slice: &Slice) -> f64 {
    weigh(metric, slice.total_tokens, slice.total_cost, slice.request_count)
}

/// 速度为每秒 Token，等待时间为秒；其他指标没有
pub fn timed(metric: UsageMetric, timing: Option<&Timings>) -> Option<f64> {
    let seconds = |value: Option<u64>| value.map(|ms| ms as f64 / 1000.0);
    match metric {
        UsageMetric::Speed => timing?.speed(),
        UsageMetric::FirstToken => seconds(timing?.first_token_ms),
        UsageMetric::Duration => seconds(timing?.duration_ms),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Totals {
    cost: f64,
    tokens: u64,
    requests: u64,
    fresh: u64,
    output: u64,
    written: u64,
    cached: u64,
}

impl Totals {
    fn new(summary: &Summary) -> Self {
        Totals {
            cost: summary.total_cost,
            tokens: summary.real_total_tokens,
            requests: summary.total_requests,
            fresh: summary.total_input_tokens,
            output: summary.total_output_tokens,
            written: summary.total_cache_creation_tokens,
            cached: summary.total_cache_read_tokens,
        }
    }

    fn cacheable(&self) -> u64 {
        self.fresh + self.written + self.cached
    }

    fn value(&self, metric: UsageMetric) -> f64 {
        weigh(metric, self.tokens, self.cost, self.requests)
    }
}

/// 按各种方式分组的速度与等待时间，键为分组的方式与其值
type Timed = HashMap<(String, Vec<String>), Timings>;

/// 一次读取的全部内容，与所选的指标、币种和语言无关：更换指标时只重新整理，不再查询
pub struct Data {
    pub start: i64,
    pub end: i64,
    /// 所选的会话；不在范围内的已清除
    pub session: Option<String>,
    sessions: Vec<SessionStats>,
    names: HashMap<String, NameEntry>,
    /// 整个范围的合计，不限于所选的会话
    totals: Totals,
    previous: Option<Totals>,
    apps: Vec<&'static (&'static str, &'static str)>,
    slices: Vec<Slice>,
    timings: Timed,
    /// 价格表中的模型
    priced: HashSet<String>,
    logged: u64,
}

/// 会阻塞。同时发出几个查询，核心库为此备有数条只读连接
pub fn load<Z: TimeZone>(client: &Client, query: &UsageQuery, now: Millis, calendar: &Calendar<Z>, names: impl FnOnce(&[(String, String)]) -> HashMap<String, NameEntry>) -> Result<Data, String> {
    let (start, end) = resolve(&query.range, now, calendar);
    let scope = Scope { start, end, app: query.app.as_deref() };
    let before = previous(&query.range, start, end);
    // 面板不列出会话，只在选定了会话时核对它是否仍在范围内
    let listed = !query.compact || query.session.is_some();
    let (sessions, totals, tools, earlier) = std::thread::scope(|threads| {
        let sessions = threads.spawn(|| if listed { client.sessions(scope) } else { Ok(vec![]) });
        let tools = threads.spawn(|| client.summary_by_app(start, end));
        let earlier = threads.spawn(|| before.map(|(start, end)| client.summary(Scope { start, end, ..scope })).transpose());
        let totals = client.summary(scope);
        Ok::<_, String>((finish(sessions)?, totals?, finish(tools)?, finish(earlier)?))
    })?;
    let session = query.session.clone().filter(|id| sessions.iter().any(|item| item.session_id == *id));
    let chosen = session.as_deref();
    let (slices, timings, prices, logged) = std::thread::scope(|threads| {
        let timings = threads.spawn(|| client.timings(scope, chosen));
        let prices = threads.spawn(|| client.pricing());
        let logged = threads.spawn(|| if query.compact { Ok(0) } else { client.logs(scope, chosen, 0, 1).map(|logs| logs.total) });
        let slices = client.slices(scope, chosen);
        // 计时与价格取不到时不影响其余内容
        Ok::<_, String>((slices?, finish(timings).unwrap_or_default(), finish(prices).unwrap_or_default(), finish(logged)?))
    })?;
    let ids: Vec<(String, String)> = sessions.iter().map(|item| (item.app_type.clone(), item.session_id.clone())).collect();
    Ok(Data {
        start,
        end,
        names: if ids.is_empty() { HashMap::new() } else { names(&ids) },
        session,
        sessions,
        totals: Totals::new(&totals),
        previous: earlier.filter(|summary| summary.total_requests > 0).map(|summary| Totals::new(&summary)),
        apps: APPS.iter().filter(|(id, _)| tools.iter().any(|item| item.app_type == *id && item.summary.total_requests > 0)).collect(),
        slices,
        timings: timings.into_iter().map(|item| ((item.level.clone(), item.key.clone()), item)).collect(),
        priced: prices.iter().map(|price| catalog::normalized(&price.model_id)).collect(),
        logged,
    })
}

fn finish<T>(thread: ScopedJoinHandle<Result<T, String>>) -> Result<T, String> {
    thread.join().unwrap_or_else(|_| Err("thread".into()))
}

/// 模型与 effort 的一个组合
#[derive(Clone, Debug, Default)]
struct Combination {
    id: String,
    app: String,
    model: String,
    effort: Option<String>,
    amounts: Amounts,
    /// 有用量而没有价格；价格设为 0 的与免费渠道不算
    unpriced: bool,
}

#[derive(Clone, Debug, Default)]
struct Amounts {
    tokens: u64,
    cost: f64,
    requests: u64,
    /// 命中缓存的输入，与全部可缓存的输入
    cached: u64,
    cacheable: u64,
}

impl Amounts {
    fn sum<'a>(items: impl IntoIterator<Item = &'a Amounts>) -> Self {
        items.into_iter().fold(Amounts::default(), |mut sum, item| {
            sum.tokens += item.tokens;
            sum.cost += item.cost;
            sum.requests += item.requests;
            sum.cached += item.cached;
            sum.cacheable += item.cacheable;
            sum
        })
    }

    fn value(&self, metric: UsageMetric) -> f64 {
        weigh(metric, self.tokens, self.cost, self.requests)
    }

    fn figures(&self, all: u64, timing: Option<&Timings>) -> UsageFigures {
        UsageFigures {
            tokens: self.tokens,
            cost: self.cost,
            requests: self.requests,
            hit_rate: (self.cacheable > 0).then(|| self.cached as f64 / self.cacheable as f64),
            share: if all > 0 { self.tokens as f64 / all as f64 } else { 0.0 },
            timing: Timing {
                speed: timed(UsageMetric::Speed, timing),
                first_token: timed(UsageMetric::FirstToken, timing),
                duration: timed(UsageMetric::Duration, timing),
                estimated: timing.is_some_and(|timing| timing.estimated),
                samples: timing.map_or(0, |timing| timing.duration_samples),
            },
        }
    }
}

impl From<&Totals> for Amounts {
    fn from(totals: &Totals) -> Self {
        Amounts { tokens: totals.tokens, cost: totals.cost, requests: totals.requests, cached: totals.cached, cacheable: totals.cacheable() }
    }
}

impl From<&SessionStats> for Amounts {
    fn from(item: &SessionStats) -> Self {
        Amounts { tokens: item.total_tokens, cost: item.total_cost, requests: item.request_count, cached: item.cache_read_tokens, cacheable: item.cacheable_input_tokens }
    }
}

/// 由大到小；相同时按编号
fn descending(a: (f64, &str), b: (f64, &str)) -> std::cmp::Ordering {
    b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1))
}

/// 图中单独着色的模型数；其余合为“其他”
pub const SHOWN_MODELS: usize = 6;

/// 整理为页面所需的内容，文字按当前语言写成
pub fn report<Z: TimeZone>(data: &Data, query: &UsageQuery, money: &Money, revision: u32, calendar: &Calendar<Z>) -> UsageReport {
    let metric = query.metric;
    let timing = |level: &str, key: &[&str]| data.timings.get(&(level.to_string(), key.iter().map(|part| part.to_string()).collect::<Vec<_>>()));

    let (mut order, mut combined) = (Vec::<String>::new(), HashMap::<String, Combination>::new());
    let mut weights = HashMap::<&str, f64>::new();
    let mut totals = Totals::default();
    for slice in &data.slices {
        let id = format!("{}|{}|{}", slice.app_type, slice.model, slice.reasoning_effort.as_deref().unwrap_or_default());
        let item = combined.entry(id).or_insert_with_key(|id| {
            order.push(id.clone());
            Combination { id: id.clone(), app: slice.app_type.clone(), model: slice.model.clone(), effort: slice.reasoning_effort.clone(), ..Default::default() }
        });
        let cacheable = slice.fresh_input_tokens + slice.cache_read_tokens + slice.cache_creation_tokens;
        item.amounts.requests += slice.request_count;
        item.amounts.tokens += slice.total_tokens;
        item.amounts.cost += slice.total_cost;
        item.amounts.cached += slice.cache_read_tokens;
        item.amounts.cacheable += cacheable;
        *weights.entry(&slice.model).or_default() += sliced(metric, slice);
        totals.cost += slice.total_cost;
        totals.tokens += slice.total_tokens;
        totals.requests += slice.request_count;
        totals.fresh += slice.fresh_input_tokens;
        totals.output += slice.output_tokens;
        totals.written += slice.cache_creation_tokens;
        totals.cached += slice.cache_read_tokens;
    }
    let mut combinations: Vec<Combination> = order.iter().filter_map(|id| combined.remove(id)).collect();
    for item in &mut combinations {
        item.unpriced = item.amounts.tokens > 0 && item.amounts.cost == 0.0 && !pricing::is_free(&item.model) && !data.priced.contains(&catalog::normalized(&item.model));
    }
    combinations.sort_by(|a, b| descending((a.amounts.value(metric), &a.id), (b.amounts.value(metric), &b.id)));

    // 图例与颜色
    let mut ranked: Vec<(&str, f64)> = weights.into_iter().collect();
    ranked.sort_by(|a, b| descending((a.1, a.0), (b.1, b.0)));
    let mut groups: Vec<String> = ranked.into_iter().map(|(model, _)| model.to_string()).collect();
    if groups.len() > SHOWN_MODELS {
        groups.truncate(SHOWN_MODELS - 1);
        groups.push(t!("其他"));
    }
    let color = |model: &str| groups.iter().position(|group| group == model).unwrap_or(groups.len().saturating_sub(1)) as u32;

    let (additive, scale) = (is_additive(metric), if metric == UsageMetric::Cost { money.rate } else { 1.0 });
    // 中位数合并时的结果与次序有关，因此按时间先后
    let mut timings: Vec<&Timings> = data.timings.values().filter(|timing| timing.level == "bucket").collect();
    timings.sort_by(|a, b| a.key.cmp(&b.key));
    let (bars, unit) = buckets::make(calendar, &data.slices, &groups, metric, (data.start, data.end), timings);
    let heights: Vec<Option<f64>> = bars.iter().map(|bar| if additive { Some(bar.total() * scale) } else { bar.ratio(metric) }).collect();
    let sums: Vec<f64> = (0..groups.len()).map(|layer| bars.iter().fold(0.0, |sum, bar| sum + bar.values[layer])).collect();
    let sum = sums.iter().fold(0.0, |sum, value| sum + value).max(f64::MIN_POSITIVE);

    let all = totals.tokens;
    let row = |item: &SessionStats| {
        let entry = data.names.get(&item.session_id);
        UsageSessionRow {
            id: item.session_id.clone(),
            app: item.app_type.clone(),
            name: entry.map_or_else(|| t!("未命名会话 · {0}", format::day(item.first_at * 1000)), |entry| entry.name.clone()),
            named: entry.is_some(),
            openable: entry.is_some_and(|entry| entry.link.is_some()),
            first_at: item.first_at * 1000,
            last_at: item.last_at * 1000,
            figures: Amounts::from(item).figures(data.totals.tokens, timing("session", &[&item.session_id])),
        }
    };
    let unpriced: BTreeSet<String> = combinations.iter().filter(|item| item.unpriced).map(|item| model_name(Some(&item.model))).collect();
    UsageReport {
        revision,
        query: UsageQuery { session: data.session.clone(), ..query.clone() },
        start: data.start * 1000,
        end: data.end * 1000,
        totals: Amounts::from(&totals).figures(all, timing("total", &[])),
        parts: TokenParts { fresh: totals.fresh, output: totals.output, written: totals.written, cached: totals.cached },
        comparison: data.previous.as_ref().filter(|_| data.session.is_none() && additive).and_then(|before| compare(&query.range, data.totals.value(metric), before.value(metric))),
        unit,
        additive,
        groups: groups.iter().enumerate().map(|(index, name)| UsageGroup { name: model_name(Some(name)), color: index as u32, share: sums[index] / sum }).collect(),
        ticks: axis::ticks(metric, &heights, money),
        bars: bars
            .into_iter()
            .map(|bar| UsageBar {
                at: bar.at * 1000,
                ratio: bar.ratio(metric).filter(|_| !additive),
                label: bar.label,
                title: bar.title,
                values: if additive { bar.values.iter().map(|value| value * scale).collect() } else { vec![] },
            })
            .collect(),
        models: models(&combinations, metric).into_iter().map(|efforts| {
            let (app, model) = (&efforts[0].app, &efforts[0].model);
            UsageModelRow {
                app: app.clone(),
                model: model.clone(),
                name: model_name(Some(model)),
                color: color(model),
                figures: Amounts::sum(efforts.iter().map(|item| &item.amounts)).figures(all, timing("model", &[app, model])),
                unpriced: efforts.iter().any(|item| item.unpriced),
                efforts: efforts.iter().map(|item| UsageEffort {
                    effort: item.effort.clone(),
                    figures: item.amounts.figures(all, timing("effort", &[app, model, item.effort.as_deref().unwrap_or_default()])),
                    unpriced: item.unpriced,
                }).collect(),
            }
        }).collect(),
        tools: if query.compact { vec![] } else {
            let apps: BTreeSet<&str> = combinations.iter().map(|item| item.app.as_str()).collect();
            apps.into_iter().map(|app| UsageToolRow {
                app: app.into(),
                name: app_name(app),
                figures: Amounts::sum(combinations.iter().filter(|item| item.app == app).map(|item| &item.amounts)).figures(all, timing("app", &[app])),
            }).collect()
        },
        sessions: if query.compact { vec![] } else { data.sessions.iter().map(row).collect() },
        older: if query.compact { None } else { older(data) },
        apps: data.apps.iter().map(|(app, name)| AppName { app: app.to_string(), name: name.to_string() }).collect(),
        logged: data.logged,
        unpriced: unpriced.into_iter().collect(),
        selected: data.session.as_ref().and_then(|id| data.sessions.iter().find(|item| item.session_id == *id)).map(row),
    }
}

/// 同一工具中的同一模型为一组，其下为各 effort；组与组之间同样按所选指标排序
fn models(combinations: &[Combination], metric: UsageMetric) -> Vec<Vec<&Combination>> {
    let mut groups: Vec<Vec<&Combination>> = vec![];
    for item in combinations {
        match groups.iter_mut().find(|group| group[0].app == item.app && group[0].model == item.model) {
            Some(group) => group.push(item),
            None => groups.push(vec![item]),
        }
    }
    let mut keyed: Vec<(f64, String, Vec<&Combination>)> =
        groups.into_iter().map(|group| (group.iter().fold(0.0, |sum, item| sum + item.amounts.value(metric)), format!("{}|{}", group[0].app, group[0].model), group)).collect();
    keyed.sort_by(|a, b| descending((a.0, &a.1), (b.0, &b.1)));
    keyed.into_iter().map(|(_, _, group)| group).collect()
}

/// 超过明细保留天数的请求只有每日合计，无法归到会话
fn older(data: &Data) -> Option<UsageFigures> {
    let (listed, all) = (Amounts::sum(&data.sessions.iter().map(Amounts::from).collect::<Vec<_>>()), Amounts::from(&data.totals));
    let rest = Amounts {
        tokens: all.tokens.saturating_sub(listed.tokens),
        cost: (all.cost - listed.cost).max(0.0),
        requests: all.requests.saturating_sub(listed.requests),
        cached: all.cached.saturating_sub(listed.cached),
        cacheable: all.cacheable.saturating_sub(listed.cacheable),
    };
    (rest.requests > 0).then(|| rest.figures(all.tokens, None))
}

fn compare(range: &UsageRange, now: f64, before: f64) -> Option<String> {
    if before <= 0.0 {
        return None;
    }
    let change = (now - before) / before * 100.0;
    let than = match range {
        UsageRange::Today => t!("昨天此时"),
        UsageRange::Week => t!("上一个 7 天"),
        UsageRange::Month => t!("上一个 30 天"),
        _ => t!("上一时段"),
    };
    if change >= 200.0 {
        return Some(t!("为{0}的 {1} 倍", than, format::trimmed(now / before, 1)));
    }
    if change.abs() < 1.0 {
        return Some(t!("与{0}相当", than));
    }
    let percent = format::grouped(&format!("{:.0}", change.abs()));
    Some(if change > 0.0 { t!("比{0}多 {1}%", than, percent) } else { t!("比{0}少 {1}%", than, percent) })
}

/// 请求明细的一行
pub fn request(log: Log) -> RequestRow {
    // 由会话日志导入，而非路由服务记录
    let logged = log.data_source.as_deref().is_some_and(|source| !source.is_empty() && source != "proxy");
    let succeeded = (200..300).contains(&log.status_code);
    let tokens = log.input_tokens + log.output_tokens + log.cache_read_tokens + log.cache_creation_tokens;
    let tier = |tier: &str| Some(match tier {
        "fast" => t!("快速模式加价"),
        "long_context" => t!("长上下文加价"),
        "peak" => t!("高峰时段价格"),
        "off_peak" => t!("空闲时段价格"),
        _ => return None,
    });
    RequestRow {
        at: log.created_at * 1000,
        app_name: app_name(&log.app_type),
        model_name: model_name(Some(log.pricing_model.as_deref().unwrap_or(&log.model))),
        request_model: log.request_model.clone().filter(|asked| *asked != log.model),
        tiers: log.pricing_tier.iter().flat_map(|tiers| tiers.split(',')).filter_map(tier).collect(),
        multiplier: log.cost_multiplier,
        fresh: log.fresh_input_tokens,
        output: log.output_tokens,
        cache_read: log.cache_read_tokens,
        cache_write: log.cache_creation_tokens,
        costs: RequestCosts { input: log.input_cost_usd, output: log.output_cost_usd, cache_read: log.cache_read_cost_usd, cache_write: log.cache_creation_cost_usd, total: log.total_cost_usd },
        unpriced: succeeded && tokens > 0 && log.cost_multiplier != 0.0 && log.total_cost_usd == 0.0,
        timing: Timing {
            speed: succeeded.then(|| speed(&log, logged)).flatten(),
            first_token: log.first_token_ms.map(|ms| ms as f64 / 1000.0),
            duration: (log.latency_ms > 0).then_some(log.latency_ms as f64 / 1000.0),
            estimated: logged,
            samples: 1,
        },
        status: log.status_code,
        error: log.error_message.filter(|text| !text.is_empty()),
        effort: log.reasoning_effort,
        id: log.request_id,
        app: log.app_type,
        model: log.model,
    }
}

/// 有首字计时的按首字之后计算；会话日志没有首字计时，按整段耗时估算。输出过少、过短或快得不合理的不算
fn speed(log: &Log, logged: bool) -> Option<f64> {
    let (least, shortest, span) = if logged { (200, 1000, log.latency_ms) } else { (100, 100, log.latency_ms.checked_sub(log.first_token_ms?)?) };
    (log.output_tokens >= least && span >= shortest && log.output_tokens * 1000 <= 10_000 * span).then(|| log.output_tokens as f64 / (span as f64 / 1000.0))
}
