//! 移植自 cc-switch（MIT）的 src-tauri/src/proxy/usage/peak_pricing.rs，只保留用量统计用到的部分。
//!
//! DeepSeek 峰谷计价：高峰时段的单价是空闲时段的两倍。
//! https://api-docs.deepseek.com/quick_start/pricing
//!
//! 上游按供应商的配置判断是否分峰谷；这里不保存供应商配置，只有能从日志确认扣的是
//! DeepSeek 开放平台余额的请求（DSH 账号登录）分峰谷，已入库的行沿用当时的档位。价格表里
//! 每个模型只有一行，存的可能是高峰价（内置）也可能是空闲价（models.dev 同步），
//! [`adjust`] 认出是哪一档再换算，所以两边都不用改价格表。

use super::calculator::ModelPricing;
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc, Weekday};
use rust_decimal::Decimal;

/// 峰谷从北京时间 2026-08-17 零点起生效，更早的请求（首次导入旧日志）不分时段。
const STARTED_AT: i64 = 1_786_896_000;

/// DSH 用 DeepSeek 账号登录时的占位供应商：扣的是 DeepSeek 开放平台的余额，按官方时段。
pub(crate) const DSH_ACCOUNT_PROVIDER_ID: &str = "_dsh_account_session";

/// 中国法定节假日里落在周一到周五的日子，官方全天按空闲价；调休上班的周末也是空闲价，
/// 不用列。国务院办公厅每年 11 月公布下一年的安排，届时补上；没有列出的年份只看星期几。
/// 2026 年只列峰谷生效之后的。2027 年：https://www.gov.cn/zhengce/content/202611/content_7085101.htm
#[rustfmt::skip]
const HOLIDAYS: &[(i32, u32, u32)] = &[
    (2026, 9, 25),
    (2026, 10, 1), (2026, 10, 2), (2026, 10, 5), (2026, 10, 6), (2026, 10, 7),
    (2027, 1, 1),
    (2027, 2, 5), (2027, 2, 8), (2027, 2, 9), (2027, 2, 10), (2027, 2, 11), (2027, 2, 12),
    (2027, 4, 5),
    (2027, 5, 3), (2027, 5, 4), (2027, 5, 5),
    (2027, 6, 9),
    (2027, 9, 15),
    (2027, 10, 1), (2027, 10, 4), (2027, 10, 5), (2027, 10, 6), (2027, 10, 7),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PeakTier {
    Peak,
    OffPeak,
}

impl PeakTier {
    /// 存进 `proxy_request_logs.pricing_tier` 的值
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Peak => "peak",
            Self::OffPeak => "off_peak",
        }
    }

    pub(crate) fn parse(tier: Option<&str>) -> Option<Self> {
        match tier {
            Some("peak") => Some(Self::Peak),
            Some("off_peak") => Some(Self::OffPeak),
            _ => None,
        }
    }
}

/// 各家的高峰时段（UTC）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Schedule {
    /// DeepSeek 官方：周一到周五 01:00–04:00、06:00–10:00，中国法定节假日除外
    DeepSeek,
}

impl Schedule {
    fn is_peak(self, at: DateTime<Utc>) -> bool {
        let hour = at.hour();
        let weekday = !matches!(at.weekday(), Weekday::Sat | Weekday::Sun);
        let window = (1..4).contains(&hour) || (6..10).contains(&hour);
        match self {
            Self::DeepSeek => window && weekday && !is_holiday(at.date_naive()),
        }
    }

    /// 请求在 `started_at`（Unix 秒）开始时算哪一档；峰谷生效之前是 `None`。
    pub(crate) fn tier_at(self, started_at: i64) -> Option<PeakTier> {
        if started_at < STARTED_AT {
            return None;
        }
        let at = DateTime::<Utc>::from_timestamp(started_at, 0)?;
        Some(if self.is_peak(at) {
            PeakTier::Peak
        } else {
            PeakTier::OffPeak
        })
    }
}

/// 高峰都在 UTC 01:00–10:00，和北京时间是同一天，直接比 UTC 日期。
fn is_holiday(date: NaiveDate) -> bool {
    HOLIDAYS.contains(&(date.year(), date.month(), date.day()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Flash,
    Pro,
}

/// 有峰谷的只有 V4 起的 Flash 和 Pro；V3、R1 等旧模型各家都不分时段。各家写法不同：
/// `deepseek-flash`、`deepseek/deepseek-v4.1-flash`、`deepseek-v4-1-flash-261214`、
/// `global:deepseek-v4-pro`。
fn family(model: &str) -> Option<Family> {
    let model = model.to_ascii_lowercase();
    let rest = model.rsplit_once("deepseek-")?.1;
    let rest = match rest.strip_prefix("v4") {
        Some(rest) => [".1", "-1", "p1"]
            .iter()
            .find_map(|minor| rest.strip_prefix(minor))
            .unwrap_or(rest)
            .strip_prefix('-')?,
        None => rest,
    };
    let name = rest.split(['-', ':', '[', '@']).next()?;
    match name {
        "flash" => Some(Family::Flash),
        "pro" => Some(Family::Pro),
        _ => None,
    }
}

pub(crate) fn has_peak_hours(model: &str) -> bool {
    family(model).is_some()
}

/// 官方高峰价：输入、输出、缓存读，美元 / 百万 token。和 `schema.rs` 的内置价格相同
/// （`seeded_prices_are_the_peak_rates` 锁住），官方调价时两处一起改。
fn peak_rates(family: Family) -> [Decimal; 3] {
    match family {
        Family::Flash => [Decimal::new(3, 1), Decimal::new(12, 1), Decimal::new(6, 3)],
        Family::Pro => [
            Decimal::new(132, 2),
            Decimal::new(396, 2),
            Decimal::new(44, 3),
        ],
    }
}

/// 把价格表里的单价换成 `tier` 这一档。表里正好是官方高峰价时，空闲时段减半；否则
/// （同步来的空闲价、用户自己填的价）当作空闲价，高峰时段翻倍。改的是每次请求的副本。
pub(crate) fn adjust(price: &mut ModelPricing, model: &str, tier: PeakTier) {
    let Some(family) = family(model) else {
        return;
    };
    let table_is_peak = [
        price.input_cost_per_million,
        price.output_cost_per_million,
        price.cache_read_cost_per_million,
    ] == peak_rates(family);
    let factor = match (tier, table_is_peak) {
        (PeakTier::Peak, false) => Decimal::TWO,
        (PeakTier::OffPeak, true) => Decimal::new(5, 1),
        _ => return,
    };
    price.input_cost_per_million *= factor;
    price.output_cost_per_million *= factor;
    price.cache_read_cost_per_million *= factor;
    price.cache_creation_cost_per_million *= factor;
}

/// 会话日志里的请求算哪一档；不是有峰谷的模型，或不能确认供应商分峰谷时是 `None`。
pub(crate) fn session_tier(provider_id: &str, model: &str, started_at: i64) -> Option<PeakTier> {
    family(model)?;
    (provider_id == DSH_ACCOUNT_PROVIDER_ID)
        .then_some(Schedule::DeepSeek)?
        .tier_at(started_at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{lock_conn, Database};
    use crate::error::AppError;
    use PeakTier::{OffPeak, Peak};

    fn at(text: &str) -> i64 {
        DateTime::parse_from_rfc3339(text).unwrap().timestamp()
    }

    #[test]
    fn official_windows_skip_weekends_and_holidays() {
        for (time, expected) in [
            // 2026-12-21 是周一，时间都写北京时间
            ("2026-12-21T08:59:59+08:00", Some(OffPeak)),
            ("2026-12-21T09:00:00+08:00", Some(Peak)),
            ("2026-12-21T11:59:59+08:00", Some(Peak)),
            ("2026-12-21T12:00:00+08:00", Some(OffPeak)),
            ("2026-12-21T14:00:00+08:00", Some(Peak)),
            ("2026-12-21T17:59:59+08:00", Some(Peak)),
            ("2026-12-21T18:00:00+08:00", Some(OffPeak)),
            // 周六；国庆；调休上班的周日
            ("2026-12-19T10:00:00+08:00", Some(OffPeak)),
            ("2026-10-01T10:00:00+08:00", Some(OffPeak)),
            ("2026-09-20T10:00:00+08:00", Some(OffPeak)),
            ("2027-02-12T10:00:00+08:00", Some(OffPeak)),
            ("2027-02-15T10:00:00+08:00", Some(Peak)),
            // 峰谷从 08-17（周一）起
            ("2026-08-14T10:00:00+08:00", None),
            ("2026-08-17T00:00:00+08:00", Some(OffPeak)),
            ("2026-08-17T10:00:00+08:00", Some(Peak)),
        ] {
            assert_eq!(Schedule::DeepSeek.tier_at(at(time)), expected, "{time}");
        }
        // 列出来的都得是工作日，周末不用列
        for (year, month, day) in HOLIDAYS {
            let date = NaiveDate::from_ymd_opt(*year, *month, *day).unwrap();
            assert!(
                !matches!(date.weekday(), Weekday::Sat | Weekday::Sun),
                "{date}"
            );
        }
    }

    #[test]
    fn only_v4_generation_models_have_peak_hours() {
        for model in [
            "deepseek-flash",
            "DeepSeek-V4-Flash",
            "deepseek/deepseek-v4.1-flash",
            "deepseek-v4-1-flash-261214",
            "deepseek-v4-flash-0731",
            "deepseek-v4-flash-vision-exp",
            "global:deepseek-v4.1-flash",
            "accounts/fireworks/models/deepseek-v4p1-flash",
        ] {
            assert_eq!(family(model), Some(Family::Flash), "{model}");
        }
        for model in ["deepseek-v4-pro", "deepseek-pro", "deepseek-v4-pro[1m]"] {
            assert_eq!(family(model), Some(Family::Pro), "{model}");
        }
        for model in [
            "deepseek-v3.2",
            "deepseek-r1",
            "deepseek-chat",
            "deepseek-v4",
            "deepseek-v5-flash",
            "gemini-3.5-flash",
            "gpt-6-pro",
        ] {
            assert_eq!(family(model), None, "{model}");
        }
    }

    fn price(values: [&str; 3]) -> ModelPricing {
        ModelPricing::from_strings(values[0], values[1], values[2], "0").unwrap()
    }

    fn adjusted(values: [&str; 3], model: &str, tier: PeakTier) -> [String; 3] {
        let mut price = price(values);
        adjust(&mut price, model, tier);
        [
            price.input_cost_per_million,
            price.output_cost_per_million,
            price.cache_read_cost_per_million,
        ]
        .map(|value| value.normalize().to_string())
    }

    #[test]
    fn table_price_is_read_as_whichever_rate_it_is() {
        let model = "deepseek-v4.1-flash";
        let (peak, off_peak) = (["0.3", "1.2", "0.006"], ["0.15", "0.6", "0.003"]);
        for table in [peak, off_peak] {
            assert_eq!(adjusted(table, model, Peak), peak);
            assert_eq!(adjusted(table, model, OffPeak), off_peak);
        }
        // 用户自己填的价当作空闲价
        assert_eq!(adjusted(["1", "2", "0.1"], model, Peak), ["2", "4", "0.2"]);
        assert_eq!(
            adjusted(["1", "2", "0.1"], model, OffPeak),
            ["1", "2", "0.1"]
        );
        assert_eq!(adjusted(peak, "deepseek-v3.2", Peak), peak);
    }

    #[test]
    fn seeded_prices_are_the_peak_rates() -> Result<(), AppError> {
        let db = Database::memory()?;
        let conn = lock_conn!(db.conn);
        for model in [
            "deepseek-v4.1-flash",
            "deepseek-v4-flash",
            "deepseek-v4-pro",
        ] {
            let price = crate::services::usage_stats::find_model_pricing(&conn, model).unwrap();
            assert_eq!(
                [
                    price.input_cost_per_million,
                    price.output_cost_per_million,
                    price.cache_read_cost_per_million
                ],
                peak_rates(family(model).unwrap()),
                "{model}"
            );
        }
        Ok(())
    }

    #[test]
    fn only_deepseek_account_requests_have_tiers() {
        let peak = at("2026-12-21T10:00:00+08:00");
        assert_eq!(
            session_tier(DSH_ACCOUNT_PROVIDER_ID, "deepseek-flash", peak),
            Some(Peak)
        );
        assert_eq!(session_tier(DSH_ACCOUNT_PROVIDER_ID, "glm-5", peak), None);
        assert_eq!(session_tier("_session", "deepseek-flash", peak), None);
    }

    /// 入库后重算、补全流式中间值、缺价回填，三条路都按同一档。
    #[test]
    fn session_rows_keep_their_tier() -> Result<(), AppError> {
        let db = Database::memory()?;
        {
            let conn = lock_conn!(db.conn);
            let insert = |id: &str, model: &str, time: &str| {
                conn.execute(
                    "INSERT INTO proxy_request_logs (
                        request_id, provider_id, app_type, model, request_model,
                        input_tokens, output_tokens, cache_read_tokens, total_cost_usd,
                        latency_ms, status_code, created_at, data_source
                     ) VALUES (?1, '_dsh_account_session', 'dsh', ?2, ?2, 1000000, 1000000, 1000000,
                        '9', 60000, 200, ?3, 'dsh_session')",
                    rusqlite::params![id, model, at(time)],
                )
                .unwrap();
                Database::apply_session_peak_pricing(&conn, id, model, None, None).unwrap();
            };
            // 12:00:30 结束、跑了一分钟：开始时还在高峰
            insert("peak", "deepseek-v4.1-flash", "2026-12-21T12:00:30+08:00");
            insert("off", "deepseek-v4.1-flash", "2026-12-21T13:00:00+08:00");
            insert(
                "unpriced",
                "deepseek-v4.1-flash",
                "2026-12-21T10:00:00+08:00",
            );
            insert("other", "glm-5", "2026-12-21T10:00:00+08:00");
            conn.execute(
                "UPDATE proxy_request_logs SET total_cost_usd = '0' WHERE request_id = 'unpriced'",
                [],
            )?;
            conn.execute(
                "UPDATE proxy_request_logs SET output_tokens = 2000000 WHERE request_id = 'peak'",
                [],
            )?;
            Database::apply_session_peak_pricing(&conn, "peak", "deepseek-v4.1-flash", None, None)?;
        }
        db.backfill_missing_usage_costs()?;
        let conn = lock_conn!(db.conn);
        let row = |id: &str| -> (Option<String>, f64) {
            conn.query_row(
                "SELECT pricing_tier, CAST(total_cost_usd AS REAL) FROM proxy_request_logs
                 WHERE request_id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
        };
        for (id, tier, total) in [
            ("peak", Some("peak"), 2.706),
            ("off", Some("off_peak"), 0.753),
            ("unpriced", Some("peak"), 1.506),
            ("other", None, 9.0),
        ] {
            let (stored, cost) = row(id);
            assert_eq!(stored.as_deref(), tier, "{id}");
            assert!((cost - total).abs() < 1e-9, "{id}: {cost}");
        }
        Ok(())
    }
}
