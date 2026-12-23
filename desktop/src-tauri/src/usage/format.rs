//! 数字、金额与时间的写法，与原版 `Usage/UsageFormat.swift` 等相同。TypeScript 一侧为 `src/lib/format.ts`，两者用同一组测试（fixtures/format.json）。

use crate::contract::{Currency, Language, Millis, Money, UsageMetric, UsageSettings};
use crate::{i18n, t, tc};
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};

/// 设置所选的币种与汇率
pub fn money(settings: &UsageSettings) -> Money {
    let currency = settings.currency;
    Money { currency, symbol: currency.symbol().into(), rate: settings.rate(currency), fewer_digits: currency.fewer_digits() }
}

/// 固定小数位：$1.23、¥8.36。换算后的金额最多两位小数；过小的金额改写两位有效数字，避免显示为 0。usd 为美元
pub fn full(usd: f64, digits: u32, money: &Money) -> String {
    if !usd.is_finite() {
        return "--".into();
    }
    let value = usd * money.rate;
    let shown = if money.currency == Currency::Usd { digits } else { digits.saturating_sub(money.fewer_digits).min(2) } as usize;
    let fixed = format!("{value:.shown$}");
    let text = if shown < digits as usize && value != 0.0 && fixed.parse() == Ok(0.0) { significant(value, 2) } else { grouped(&fixed) };
    money.symbol.clone() + &text
}

/// 按大小取位数并去掉末尾的 0：$0.0081、$0.012、$1.25
pub fn compact(usd: f64, money: &Money) -> String {
    let value = usd * money.rate;
    money.symbol.clone() + &if value < 0.01 { trimmed(value, 4) } else if value < 1.0 { trimmed(value, 3) } else { grouped(&format!("{value:.2}")) }
}

/// 用于狭窄处：100 以上不带小数
pub fn short(usd: f64, money: &Money) -> String {
    full(usd, if (usd * money.rate).abs() >= 100.0 { 0 } else { 2 }, money)
}

/// 至多 digits 位小数，去掉末尾的 0
pub fn trimmed(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    if !text.contains('.') {
        return text;
    }
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

fn significant(value: f64, count: i32) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let digits = (count - 1 - value.abs().log10().floor() as i32).clamp(0, 12);
    trimmed(value, digits as usize)
}

/// 整数部分每三位加一个逗号
pub fn grouped(fixed: &str) -> String {
    let (sign, rest) = fixed.strip_prefix('-').map_or(("", fixed), |rest| ("-", rest));
    let (whole, fraction) = rest.split_once('.').map_or((rest, None), |(whole, fraction)| (whole, Some(fraction)));
    let mut text = String::from(sign);
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    match fraction {
        Some(fraction) => text + "." + fraction,
        None => text,
    }
}

pub fn integer(value: u64) -> String {
    grouped(&value.to_string())
}

/// 1 万以下写全，以上最多 3 位有效数字：48.2K、189K、18.2M
pub fn tokens(value: u64) -> String {
    const UNITS: [(f64, &str); 3] = [(1e9, "B"), (1e6, "M"), (1e3, "K")];
    let number = value as f64;
    if number < 10_000.0 {
        return integer(value);
    }
    let three = |value: f64| {
        let factor = 10f64.powf(2.0 - value.abs().log10().floor());
        (value * factor).round() / factor
    };
    let index = UNITS.iter().position(|(unit, _)| number >= *unit).unwrap_or(2);
    let scaled = three(number / UNITS[index].0);
    // 999.95K 进位为 1000K 时改用上一级单位
    if scaled >= 1000.0 && index > 0 {
        return trimmed(three(number / UNITS[index - 1].0), 3) + UNITS[index - 1].1;
    }
    trimmed(scaled, 3) + UNITS[index].1
}

/// 比率，0–1；四舍五入到 100.0 时写作 100%
pub fn rate(value: f64) -> String {
    let percent = (value * 100.0).clamp(0.0, 100.0);
    if percent >= 99.95 { format!("{percent:.0}%") } else { format!("{percent:.1}%") }
}

/// 每秒的 Token，不含单位
pub fn speed(value: f64) -> String {
    if value >= 1.0 { format!("{}", value.round() as i64) } else { format!("{value:.1}") }
}

/// 1.9 秒、2 分 5 秒
pub fn seconds(value: f64) -> String {
    if value < 60.0 {
        let text = if value < 10.0 { format!("{value:.1}") } else { format!("{value:.0}") };
        return tc!("{0} 秒", "用时", text);
    }
    t!("{0} 分 {1} 秒", value as i64 / 60, value as i64 % 60)
}

/// 首字延迟，参数为秒：1.9s
pub fn first_token(seconds: f64) -> String {
    t!("{0}s", format!("{seconds:.1}"))
}

/// 某一指标的数值。费用为美元，速度为每秒 Token，等待时间为秒
pub fn metric(metric: UsageMetric, value: f64, money: &Money) -> String {
    match metric {
        UsageMetric::Cost => full(value, 2, money),
        UsageMetric::Tokens => tokens(value as u64),
        UsageMetric::Requests => integer(value as u64),
        UsageMetric::HitRate => rate(value),
        UsageMetric::Speed => format!("{} tok/s", speed(value)),
        UsageMetric::FirstToken | UsageMetric::Duration => seconds(value),
    }
}

/// 占用的百分比，以一个核心为 100：<1%、12%
pub fn percent(value: f64) -> String {
    if value > 0.0 && value < 0.5 { "<1%".into() } else { format!("{}%", value.round() as i64) }
}

/// 不足 1000 MB 时以 MB 计
pub fn memory(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1000.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{} MB", mb.round() as i64) }
}

/// 自 start 起的时长；未知为“—”
pub fn elapsed(start: Option<Millis>, now: Millis) -> String {
    let Some(start) = start else { return "—".into() };
    let s = (now - start).max(0) / 1000;
    match s {
        0..60 => t!("{0} 秒", s),
        60..3600 => t!("{0} 分", s / 60),
        3600..86_400 if s % 3600 / 60 == 0 => t!("{0} 时", s / 3600),
        3600..86_400 => t!("{0} 时 {1} 分", s / 3600, s % 3600 / 60),
        _ => t!("{0} 天", s / 86_400),
    }
}

/// 刚刚、3 分钟前、2 小时前、5 天前
pub fn ago(at: Millis, now: Millis) -> String {
    let minutes = (now - at).max(0) / 60_000;
    match minutes {
        0 => t!("刚刚"),
        1..60 => t!("{0} 分钟前", minutes),
        60..1440 => t!("{0} 小时前", minutes / 60),
        _ => t!("{0} 天前", minutes / 1440),
    }
}

fn local(at: Millis) -> DateTime<Local> {
    Local.timestamp_millis_opt(at).earliest().unwrap_or_default()
}

/// 中文为数字，英文为缩写
pub fn month(number: u32) -> String {
    const NAMES: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    if i18n::current() == Language::English { NAMES[number as usize - 1].into() } else { number.to_string() }
}

/// 12 月 23 日
pub fn day(at: Millis) -> String {
    let time = local(at);
    t!("{0} 月 {1} 日", month(time.month()), time.day())
}

/// 当天只写时刻，其他另写日期：21:04:05、12/22 21:04:05
pub fn moment(at: Millis, now: Millis) -> String {
    let time = local(at);
    let clock = format!("{:02}:{:02}:{:02}", time.hour(), time.minute(), time.second());
    if time.date_naive() == local(now).date_naive() { clock } else { format!("{}/{} {clock}", time.month(), time.day()) }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::Value;

    /// fixtures/format.json 中某一函数的各组参数与当前语言的结果，由原版算出
    pub fn cases(name: &str) -> Vec<(Vec<Value>, String)> {
        let file: Value = serde_json::from_str(include_str!("../../../fixtures/format.json")).unwrap();
        let list = file[name].as_array().unwrap_or_else(|| panic!("{name}")).clone();
        let key = i18n::tag(i18n::current());
        list.into_iter().map(|case| (case["args"].as_array().unwrap().clone(), case[key].as_str().unwrap().to_string())).collect()
    }

    fn check(name: &str, work: impl Fn(&[Value]) -> String) {
        for language in [Language::Chinese, Language::English] {
            i18n::with(language, || {
                for (args, result) in cases(name) {
                    assert_eq!(work(&args), result, "{name} {args:?}");
                }
            });
        }
    }

    #[test]
    fn same_as_the_original() {
        let real = |value: &Value| value.as_f64().unwrap();
        let whole = |value: &Value| value.as_i64().unwrap();
        let currency = |code: &Value, rate: &Value| {
            let currency: Currency = serde_json::from_value(code.clone()).unwrap();
            Money { currency, symbol: currency.symbol().into(), rate: real(rate), fewer_digits: currency.fewer_digits() }
        };
        check("full", |a| full(real(&a[0]), whole(&a[1]) as u32, &currency(&a[2], &a[3])));
        check("compact", |a| compact(real(&a[0]), &currency(&a[1], &a[2])));
        check("short", |a| short(real(&a[0]), &currency(&a[1], &a[2])));
        check("tokens", |a| tokens(whole(&a[0]) as u64));
        check("integer", |a| integer(whole(&a[0]) as u64));
        check("rate", |a| rate(real(&a[0])));
        check("speed", |a| speed(real(&a[0])));
        check("seconds", |a| seconds(real(&a[0])));
        check("firstToken", |a| first_token(real(&a[0])));
        check("percent", |a| percent(real(&a[0])));
        check("memory", |a| memory(whole(&a[0]) as u64));
        check("elapsed", |a| elapsed(Some(0), whole(&a[0])));
        check("ago", |a| ago(0, whole(&a[0])));
        check("month", |a| month(whole(&a[0]) as u32));
    }

    #[test]
    fn moments() {
        let at = Local.with_ymd_and_hms(2026, 3, 4, 5, 6, 7).unwrap().timestamp_millis();
        assert_eq!((moment(at, at + 60_000), moment(at, at + 86_400_000), day(at)), ("05:06:07".into(), "3/4 05:06:07".into(), "3 月 4 日".into())); // 不译
        assert_eq!(i18n::with(Language::English, || day(at)), "Mar 4");
    }
}
