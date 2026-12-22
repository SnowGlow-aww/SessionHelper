//! 图表的分段：一天以内按小时，两个月以内按天，一年以内按周，更长按月。没有用量的时段同样列出。移植自原版 `UsageBuckets` 与 `UsageDates`。

use super::client::{Slice, Timings};
use super::{format, model};
use crate::contract::{BarUnit, Language, UsageMetric};
use crate::{i18n, t};
use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Timelike, Weekday};
use std::collections::HashMap;

/// 本地的日历。时刻均为自 1970 年起的秒数
#[derive(Clone, Copy, Debug)]
pub struct Calendar<Z> {
    pub zone: Z,
    pub first_weekday: Weekday,
}

impl Calendar<Local> {
    pub fn current() -> Self {
        Calendar { zone: Local, first_weekday: crate::usage::region::first_weekday() }
    }
}

impl<Z: TimeZone> Calendar<Z> {
    pub fn local(&self, at: i64) -> NaiveDateTime {
        self.zone.timestamp_opt(at, 0).earliest().map_or_else(NaiveDateTime::default, |time| time.naive_local())
    }

    /// 夏令时开始时不存在的钟点，取其后第一个存在的；结束时重复的，取较早的一个
    pub fn at(&self, local: NaiveDateTime) -> i64 {
        // chrono 给出的两个不一定按先后排列
        let both = |local: NaiveDateTime| {
            let found = self.zone.from_local_datetime(&local);
            [found.clone().earliest(), found.latest()].map(|time| time.map(|time| time.timestamp()))
        };
        if let Some(time) = both(local).into_iter().flatten().min() {
            return time;
        }
        // 以调整之前的时差计算，正好落在调整之后
        let before = (1..=24).find_map(|hours| Some(both(local.checked_sub_signed(TimeDelta::hours(hours))?).into_iter().flatten().max()? + hours * 3600));
        before.unwrap_or_else(|| local.and_utc().timestamp())
    }

    fn day(&self, date: NaiveDate) -> i64 {
        self.at(date.and_time(Default::default()))
    }

    /// 前 days 天的零点；为 0 即当天的零点
    pub fn midnight(&self, at: i64, days: u64) -> i64 {
        let date = self.local(at).date();
        self.day(date.checked_sub_days(Days::new(days)).unwrap_or(date))
    }

    pub fn same_day(&self, a: i64, b: i64) -> bool {
        self.local(a).date() == self.local(b).date()
    }

    /// 所在时段的开始
    pub fn floor(&self, at: i64, unit: BarUnit) -> i64 {
        let local = self.local(at);
        let date = local.date();
        match unit {
            BarUnit::Hour => at - i64::from(local.minute() * 60 + local.second()),
            BarUnit::Day => self.day(date),
            BarUnit::Week => self.day(date.week(self.first_weekday).checked_first_day().unwrap_or(date)),
            BarUnit::Month => self.day(date.with_day(1).unwrap_or(date)),
        }
    }

    /// 下一个时段的开始。at 须为某一时段的开始
    fn next(&self, at: i64, unit: BarUnit) -> i64 {
        let date = self.local(at).date();
        let next = match unit {
            BarUnit::Hour => return self.floor(at + 3600, unit),
            BarUnit::Day => date.checked_add_days(Days::new(1)),
            BarUnit::Week => date.checked_add_days(Days::new(7)),
            BarUnit::Month => date.checked_add_months(Months::new(1)),
        };
        next.map_or(at, |date| self.day(date))
    }

    /// 核心库所写的时段：2026-12-22、2026-12-22T21
    pub fn parse(&self, bucket: &str) -> Option<i64> {
        let parts: Vec<u32> = bucket.split(['-', 'T']).filter_map(|part| part.parse().ok()).collect();
        let [year, month, day, rest @ ..] = &parts[..] else { return None };
        let date = NaiveDate::from_ymd_opt(*year as i32, *month, *day)?;
        Some(self.at(date.and_hms_opt(*rest.first().unwrap_or(&0), 0, 0)?))
    }

    /// 一段的标签与提示中的标题；today 所在的一天写作“今天”
    pub fn label(&self, at: i64, unit: BarUnit, today: i64) -> (String, String) {
        let (time, english) = (self.local(at), i18n::current() == Language::English);
        let short = format!("{}/{}", time.month(), time.day());
        let month = format::month(time.month());
        let day = t!("{0} 月 {1} 日", month, time.day());
        match unit {
            BarUnit::Hour => {
                let clock = format!("{:02}:00", time.hour());
                let title = day + if english { ", " } else { " " } + &clock;
                (clock, title)
            }
            BarUnit::Day => {
                const CHINESE: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"]; // 不译
                const ENGLISH: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
                let index = time.weekday().num_days_from_sunday() as usize;
                let title = if english { format!("{}, {day}", ENGLISH[index]) } else { format!("{day} {}", CHINESE[index]) };
                (if self.same_day(at, today) { t!("今天") } else { short }, title)
            }
            BarUnit::Week => (short, t!("{0}起的一周", day)),
            BarUnit::Month => (t!("{0} 月", month), t!("{0} 年 {1} 月", time.year(), month)),
        }
    }
}

/// 图中的一段
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub at: i64,
    pub label: String,
    pub title: String,
    /// 与 groups 的次序一致；费用为美元
    pub values: Vec<f64>,
    pub cached: u64,
    pub cacheable: u64,
    pub timing: Option<Timings>,
}

impl Bar {
    pub fn total(&self) -> f64 {
        // Rust 的 sum 以 -0.0 为起点
        self.values.iter().fold(0.0, |sum, value| sum + value)
    }

    /// 不能相加的指标在该时段的取值；没有数据时为 None
    pub fn ratio(&self, metric: UsageMetric) -> Option<f64> {
        match metric {
            UsageMetric::HitRate => (self.cacheable > 0).then(|| self.cached as f64 / self.cacheable as f64),
            _ => model::timed(metric, self.timing.as_ref()),
        }
    }
}

/// 起止为秒
pub fn unit(start: i64, end: i64) -> BarUnit {
    match (end - start) as f64 / 86_400.0 {
        days if days <= 1.0 => BarUnit::Hour,
        days if days <= 62.0 => BarUnit::Day,
        days if days <= 370.0 => BarUnit::Week,
        _ => BarUnit::Month,
    }
}

/// 至多列出的段数
const LIMIT: usize = 1000;

/// 各段与其长短。groups 之外的模型并入最后一组
pub fn make<'a, Z: TimeZone>(calendar: &Calendar<Z>, slices: &[Slice], groups: &[String], metric: UsageMetric, (start, end): (i64, i64), timings: impl IntoIterator<Item = &'a Timings>) -> (Vec<Bar>, BarUnit) {
    let dated: Vec<(&Slice, i64)> = slices.iter().filter_map(|slice| Some((slice, calendar.parse(&slice.bucket)?))).collect();
    let Some(first) = dated.iter().map(|(_, at)| *at).min() else { return (vec![], unit(start, end)) };
    // “全部”从 1970 年算起，改从最早的记录开始
    let from = if start == 0 { first.max(0) } else { start };
    let unit = unit(from, end);
    let (mut index, mut bars) = (HashMap::new(), Vec::<Bar>::new());
    let mut at = calendar.floor(from, unit);
    while at <= end && bars.len() < LIMIT {
        index.insert(at, bars.len());
        let (label, title) = calendar.label(at, unit, end);
        bars.push(Bar { at, label, title, values: vec![0.0; groups.len()], cached: 0, cacheable: 0, timing: None });
        let next = calendar.next(at, unit);
        if next <= at {
            break;
        }
        at = next;
    }
    if !groups.is_empty() {
        for (slice, at) in dated {
            let Some(bar) = index.get(&calendar.floor(at, unit)).map(|index| &mut bars[*index]) else { continue };
            let layer = groups.iter().position(|group| *group == slice.model).unwrap_or(groups.len() - 1);
            bar.values[layer] += model::sliced(metric, slice);
            bar.cached += slice.cache_read_tokens;
            bar.cacheable += slice.fresh_input_tokens + slice.cache_read_tokens + slice.cache_creation_tokens;
        }
    }
    for timing in timings {
        let at = timing.key.first().and_then(|bucket| calendar.parse(bucket));
        let Some(bar) = at.and_then(|at| index.get(&calendar.floor(at, unit))).map(|index| &mut bars[*index]) else { continue };
        match &mut bar.timing {
            Some(known) => known.merge(timing),
            None => bar.timing = Some(timing.clone()),
        }
    }
    (bars, unit)
}
