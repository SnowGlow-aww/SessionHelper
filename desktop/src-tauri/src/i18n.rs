//! 界面文字：以中文原文为键取得译文，规则与 macOS 版的 `Live/Language.swift`、`Live/Recorded.swift` 相同。
//!
//! - `t!("{0} 个 workflow", n)`：插入处写作 `{0}`、`{1}`；译文可调换次序，单复数写作 `{0|workflow|workflows}`，恰为 1 时取前者。
//! - `tc!("关闭", "状态")`：同一个词在不同场合译法不同时，另写明场合；词典中的键为 `关闭#状态`，没有时按原文查找。
//! - `recorded!("{0} 秒后结束，可选择继续运行", n)`：会存盘或参与匹配的文字，一律为中文原文；显示时以 [`recorded`] 译出。
//!
//! 键须为字面量，`scripts/locales.py --check` 据此核对译文。TypeScript 一侧为 `src/i18n/`，两者用同一组测试（fixtures/phrases.json）。

use crate::contract::Language;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::LazyLock;

#[macro_export]
macro_rules! t {
    ($text:literal $(, $value:expr)* $(,)?) => { $crate::i18n::text($text, None, &[$(&$value.to_string()),*]) };
}

#[macro_export]
macro_rules! tc {
    ($text:literal, $context:literal $(, $value:expr)* $(,)?) => { $crate::i18n::text($text, Some($context), &[$(&$value.to_string()),*]) };
}

#[macro_export]
macro_rules! recorded {
    ($text:literal $(, $value:expr)* $(,)?) => { $crate::i18n::fill($text, &[$(&$value.to_string()),*]) };
}

static APPLICATION: AtomicU8 = AtomicU8::new(Language::Chinese as u8);

tokio::task_local! {
    /// 应答手机时所用的语言，可能与应用不同
    static OVERRIDE: Option<Language>;
}

/// 应用目前的语言，随设置改变，由 `settings::Store` 更新
pub fn application() -> Language {
    if APPLICATION.load(Ordering::Relaxed) == Language::English as u8 { Language::English } else { Language::Chinese }
}

/// 用量核心的错误信息随之改变
pub fn set_application(language: Language) {
    APPLICATION.store(language as u8, Ordering::Relaxed);
    usage_core::set_language(tag(language));
}

/// 当前应当使用的语言
pub fn current() -> Language {
    OVERRIDE.try_with(|language| *language).ok().flatten().unwrap_or_else(application)
}

/// 以指定的语言应答手机的请求
pub async fn answer_in<F: std::future::Future>(language: Language, work: F) -> F::Output {
    OVERRIDE.scope(Some(language), work).await
}

pub fn with<R>(language: Language, work: impl FnOnce() -> R) -> R {
    OVERRIDE.sync_scope(Some(language), work)
}

/// 应答手机时，凡会改动应用自身的都在此中进行：由此发出的通知与记录仍用应用的语言
pub fn as_application<R>(work: impl FnOnce() -> R) -> R {
    OVERRIDE.sync_scope(None, work)
}

pub fn tag(language: Language) -> &'static str {
    match language {
        Language::Chinese => "zh-Hans",
        Language::English => "en",
    }
}

/// 由系统或浏览器的语言（按优先次序）得出：首选为中文，或没有首选时用中文，其余用英文
pub fn resolve(preferred: &[String]) -> Language {
    match preferred.first() {
        Some(first) if !first.to_lowercase().starts_with("zh") => Language::English,
        _ => Language::Chinese,
    }
}

type Table = HashMap<String, String>;

/// 各部分自己的译文优先于由原版生成的 en.json。增加部分时在此登记
static ENGLISH: LazyLock<Table> = LazyLock::new(|| {
    let mut table = Table::new();
    for text in [
        include_str!("../../locales/en.json"),
        include_str!("../../locales/desktop.en.json"),
        include_str!("../../locales/usage.en.json"),
        include_str!("../../locales/sources.en.json"),
        include_str!("../../locales/linux.en.json"),
        include_str!("../../locales/windows.en.json"),
        include_str!("../../locales/watch.en.json"),
        include_str!("../../locales/phone.en.json"),
        include_str!("../../locales/ui.en.json"),
        include_str!("../../locales/main.en.json"),
        include_str!("../../locales/shell.en.json"),
        include_str!("../../locales/updates.en.json"),
    ] {
        table.extend(serde_json::from_str::<Table>(text).expect("词典不是有效的 JSON")); // 不译
    }
    table
});

/// 会存盘的文字，供由整句找回原来的键
static RECORDED: LazyLock<Table> = LazyLock::new(|| {
    let mut table: Table = serde_json::from_str(include_str!("../../locales/recorded.json")).expect("词典不是有效的 JSON"); // 不译
    // 桌面版另有的写入 watch.en.json，以“记录:”开头
    table.extend(ENGLISH.iter().filter_map(|(key, value)| Some((key.strip_prefix("记录:")?.to_string(), value.clone())))); // 不译
    table
});

pub fn text(key: &str, context: Option<&str>, values: &[&str]) -> String {
    let source = match current() {
        Language::Chinese => key,
        Language::English => {
            let special = context.and_then(|context| ENGLISH.get(&format!("{key}#{context}")));
            special.or_else(|| ENGLISH.get(key)).map_or(key, String::as_str)
        }
    };
    fill(source, values)
}

/// 填入插入的值；`{0|agent|agents}` 在该值恰为 1 时取前者。不认识的原样保留。
pub fn fill(source: &str, values: &[&str]) -> String {
    if values.is_empty() {
        return source.to_string();
    }
    let (mut result, mut rest) = (String::with_capacity(source.len() + 16), source);
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|at| open + at) else { break };
        result.push_str(&rest[..open]);
        let parts: Vec<&str> = rest[open + 1..close].split('|').collect();
        match (parts[0].parse::<usize>().ok().and_then(|index| values.get(index)), parts.len()) {
            (Some(value), 1) => result.push_str(value),
            (Some(value), 3) => result.push_str(if *value == "1" { parts[1] } else { parts[2] }),
            _ => result.push_str(&rest[open..=close]),
        }
        rest = &rest[close + 1..];
    }
    result + rest
}

/// 译出已保存的中文原文：据其中的数字与工具名称找回原来的键。找不到的原样返回。
pub fn recorded(original: &str) -> String {
    if current() == Language::Chinese {
        return original.to_string();
    }
    // 原因之后可能附有另一句
    let parts: Option<Vec<String>> = original.split('；').map(translate).collect(); // 不译
    parts.map_or_else(|| original.to_string(), |parts| parts.join("; "))
}

fn translate(text: &str) -> Option<String> {
    if let Some(found) = RECORDED.get(text) {
        return Some(found.clone());
    }
    // macOS 版更名之前保存的
    if let Some(rest) = text.strip_prefix("SessionHelper ") {
        return translate(&format!("Sessions Helper {rest}"));
    }
    const NAMES: [&str; 3] = ["Claude Code", "Codex", "Antigravity"];
    let (mut key, mut values, mut rest) = (String::new(), Vec::new(), text);
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let length = NAMES.iter().find(|name| rest.starts_with(**name)).map_or(digits, |name| name.len());
        if length > 0 {
            key.push_str(&format!("{{{}}}", values.len()));
            values.push(&rest[..length]);
            rest = &rest[length..];
        } else {
            let next = rest.chars().next()?;
            key.push(next);
            rest = &rest[next.len_utf8()..];
        }
    }
    RECORDED.get(&key).filter(|_| !values.is_empty()).map(|source| fill(source, &values))
}

/// 名称的次序：不分大小写，数字按大小。中文按字符编码，需要读音次序时由界面以 `Intl.Collator` 再排一次
pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    fn next(text: &str) -> (u64, &str, &str) {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        let length = if digits > 0 { digits } else { text.chars().next().map_or(0, char::len_utf8) };
        (text[..digits].parse().unwrap_or(u64::MAX), &text[..length], &text[length..])
    }
    let (first, second) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (first.as_str(), second.as_str());
    while !x.is_empty() && !y.is_empty() {
        let ((m, p, restx), (n, q, resty)) = (next(x), next(y));
        let both = p.as_bytes()[0].is_ascii_digit() && q.as_bytes()[0].is_ascii_digit();
        let order = if both { m.cmp(&n) } else { p.cmp(q) };
        if order.is_ne() {
            return order;
        }
        (x, y) = (restx, resty);
    }
    x.len().cmp(&y.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases() {
        #[derive(serde::Deserialize)]
        struct Case { source: String, values: Vec<String>, result: String }
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../fixtures/phrases.json")).unwrap();
        for case in cases {
            let values: Vec<&str> = case.values.iter().map(String::as_str).collect();
            assert_eq!(fill(&case.source, &values), case.result, "{}", case.source);
        }
    }

    #[test]
    fn languages() {
        let english = |work: fn() -> String| with(Language::English, work);
        assert_eq!(english(|| t!("{0} 个 workflow", 1)), "1 workflow");
        assert_eq!(english(|| t!("{0} 个 workflow", 2)), "2 workflows");
        assert_eq!(english(|| tc!("关闭", "状态")), "Off");
        assert_eq!(english(|| t!("关闭")), "Close");
        assert_eq!(english(|| t!("没有译文的原文")), "没有译文的原文"); // 不译
        assert_eq!(with(Language::Chinese, || t!("{0} 个 workflow", 2)), "2 个 workflow");
        assert_eq!(english(|| as_application(|| t!("关闭"))), if application() == Language::Chinese { "关闭" } else { "Close" });
        for (preferred, language) in [(vec![], Language::Chinese), (vec!["zh-Hant-TW"], Language::Chinese), (vec!["en-US", "zh-CN"], Language::English), (vec!["ja-JP"], Language::English)] {
            assert_eq!(resolve(&preferred.iter().map(|text| text.to_string()).collect::<Vec<_>>()), language);
        }
    }

    #[test]
    fn saved_text_is_translated_back() {
        let reason = recorded!("系统内存告急，该进程占用最多") + "；" + &recorded!("{0} 秒后结束，可选择继续运行", 60);
        assert_eq!(recorded(&reason), reason, "中文原样");
        with(Language::English, || {
            assert_eq!(recorded(&reason), "System memory is critical and this process uses the most; it ends in 60 seconds unless you resume it");
            assert_eq!(recorded("Codex（3 个会话）"), "Codex (3 sessions)"); // 不译
            assert_eq!(recorded("SessionHelper 退出"), "Sessions Helper quit"); // 不译
            for text in ["修复；重构", "整理 3 份文档"] { assert_eq!(recorded(text), text); } // 不译
            for key in RECORDED.keys() {
                let values: &[&str] = if key.contains("个会话") { &["Codex", "3"] } else { &["15"] }; // 不译
                let shown = recorded(&fill(key, values));
                assert!(!shown.contains('{') && !shown.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)), "{key} → {shown}");
            }
        });
    }

    #[test]
    fn names_are_ordered_naturally() {
        let mut names = vec!["b10", "B2", "a", "b", "会话 12", "会话 3"]; // 不译
        names.sort_by(|a, b| compare(a, b));
        assert_eq!(names, ["a", "b", "B2", "b10", "会话 3", "会话 12"]); // 不译
    }
}
