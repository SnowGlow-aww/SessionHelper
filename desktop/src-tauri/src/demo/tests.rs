use super::*;
use crate::sources::tally;

/// 各文件的字段与类型完全相同：读入再写出后不多不少
fn exact<T: DeserializeOwned + serde::Serialize>(name: &str, text: &str) {
    let value: Value = serde_json::from_str(text).unwrap();
    let typed: T = serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{name}: {error}"));
    compare(name, &serde_json::to_value(typed).unwrap(), &value);
}

/// 1 与 1.0 视为相同
fn compare(at: &str, a: &Value, b: &Value) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let keys = |map: &Map<String, Value>| map.keys().cloned().collect::<std::collections::BTreeSet<_>>();
            assert_eq!(keys(a), keys(b), "{at}");
            a.iter().for_each(|(key, value)| compare(&format!("{at}.{key}"), value, &b[key]));
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{at}");
            a.iter().zip(b).enumerate().for_each(|(index, (a, b))| compare(&format!("{at}[{index}]"), a, b));
        }
        (Value::Number(a), Value::Number(b)) => assert_eq!(a.as_f64(), b.as_f64(), "{at}"),
        _ => assert_eq!(a, b, "{at}"),
    }
}

#[test]
fn fixtures_match_the_types() {
    macro_rules! check {
        ($($file:literal: $type:ty),* $(,)?) => { $(exact::<$type>($file, include_str!(concat!("../../../fixtures/demo/", $file)));)* };
    }
    check! {
        "app.json": AppInfo, "settings.json": SettingsState, "form.json": Form, "theme-editor.json": ThemeEditor, "icons.json": Vec<ToolIcon>, "sessions.json": SessionsState,
        "performance.json": PerformanceState, "usage-status.json": UsageStatus, "reports.json": Vec<UsageReport>, "requests.json": Vec<RequestRow>, "pricing.json": PricingTable,
        "catalog-state.json": CatalogState, "catalog-page.json": CatalogPage, "phone.json": PhoneState, "phone-codes.json": PhoneCodes, "backup.json": BackupState, "updates.json": UpdateState, "notify.json": NotifyState,
    }
}

/// 手机的清单与桌面的为同一类型
#[test]
fn the_phone_form_has_the_same_type() {
    exact::<Form>("phone/settings.json", include_str!("../../../fixtures/phone/settings.json"));
    exact::<Form>("phone/settings.en.json", include_str!("../../../fixtures/phone/settings.en.json"));
}

#[test]
fn moments_follow_the_clock() {
    let sessions = sessions();
    let since = sessions.sessions[0].state_since.unwrap();
    assert!((now() - since - 48 * 60_000).abs() < 5000, "{since}");
    let agents = sessions.sessions.iter().flat_map(|session| session.agents.iter().chain(session.workflows.iter().flat_map(|flow| crate::sources::running(&flow.agents))));
    assert_eq!(tally(agents), sessions.summary.uses);
    // 以天分段的，起点仍是本地的零点（夏令时前后可能相差一小时）
    let query = UsageQuery { range: UsageRange::Week, app: None, session: None, metric: UsageMetric::Cost, compact: false };
    let report = report(&query);
    assert_eq!((report.query.clone(), report.bars.len(), report.unit), (query, 7, BarUnit::Day));
    let last = Local.timestamp_millis_opt(report.bars[6].at).unwrap();
    assert!((last.date_naive() - Local::now().date_naive()).num_days().abs() <= 1, "{last}");
}

#[test]
fn every_query_has_an_answer() {
    for metric in [UsageMetric::Tokens, UsageMetric::HitRate, UsageMetric::Duration] {
        for (range, app, session) in [(UsageRange::All, None, None), (UsageRange::Custom { from: 0, to: None }, Some("codex"), None), (UsageRange::Month, None, Some("3")), (UsageRange::Today, Some("none"), Some("none"))] {
            let query = UsageQuery { range, app: app.map(String::from), session: session.map(String::from), metric, compact: true };
            let found = report(&query);
            assert_eq!(found.additive, metric == UsageMetric::Tokens);
            assert!(!found.bars.is_empty() && !found.models.is_empty());
        }
    }
    let page = requests(1, 50);
    assert_eq!((page.rows.len(), page.total, page.page), (50, 120, 1));
}

#[test]
fn english() {
    i18n::with(Language::English, || {
        let text = serde_json::to_string(&(sessions(), performance(), form(), phone())).unwrap();
        let left: String = text.chars().filter(|c| ('\u{3400}'..='\u{9fff}').contains(c)).collect();
        // 语言的名称在任何语言下都不译；内置主题的 name 随设置保存
        assert_eq!(left, "简体中文"); // 不译
    });
}
