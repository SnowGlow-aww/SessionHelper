//! 运行期间更改系统时区后，时段随之改变。时区对整个进程有效，因此单独成为一个测试程序；Windows 不能以环境变量指定时区。
#![cfg(unix)]

use serde_json::json;

#[test]
fn periods_follow_a_changed_time_zone() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("CC_SWITCH_TEST_HOME", home.path());
    std::env::set_var("TZ", "Asia/Singapore");
    let path = home.path().join("usage.db");
    usage_core::open(&path).unwrap();
    // 2026-12-22 11:30 UTC
    let at = 1_797_939_000;
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO proxy_request_logs (request_id, provider_id, app_type, model, input_tokens, output_tokens,
                total_cost_usd, latency_ms, status_code, created_at, data_source)
             VALUES ('r', '_session', 'claude', 'm', 1, 1, '1', 1000, 200, ?1, 'session_log')",
            [at],
        )
        .unwrap();
    let period = |command: &str| {
        let args = json!({ "startDate": at - 60, "endDate": at + 60, "hourly": true });
        let rows = usage_core::call(command, args).unwrap();
        let rows = rows.as_array().unwrap();
        let bucket = rows.iter().find_map(|row| match command {
            "get_usage_slices" => row["bucket"].as_str(),
            _ if row["level"] == "bucket" => row["key"][0].as_str(),
            _ => None,
        });
        bucket.unwrap().to_owned()
    };
    for (zone, expected) in [
        ("Asia/Singapore", "2026-12-22T19"),
        ("America/New_York", "2026-12-22T06"),
        ("Asia/Tokyo", "2026-12-22T20"),
    ] {
        std::env::set_var("TZ", zone);
        for command in ["get_usage_slices", "get_usage_timing"] {
            assert_eq!(period(command), expected, "{zone} {command}");
        }
    }
}
