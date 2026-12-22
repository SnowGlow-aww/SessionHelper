//! 按会话的用量，以及按时段、模型与思考强度拆分的用量。cc-switch 没有这两种统计，为本项目所加；
//! 筛选、去重、模型归并与金额口径都沿用 usage_stats，因此各项之和与其他统计一致。

use super::*;

/// 一个会话在所选范围内的用量。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStats {
    pub session_id: String,
    pub app_type: String,
    pub request_count: u64,
    pub total_tokens: u64,
    pub total_cost: String,
    pub cache_read_tokens: u64,
    pub cacheable_input_tokens: u64,
    pub first_at: i64,
    pub last_at: i64,
}

/// 一个时段内，同一工具、模型与思考强度的用量。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSlice {
    /// 本地时间：`2026-12-22`，或按小时的 `2026-12-22T21`
    pub bucket: String,
    pub app_type: String,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub request_count: u64,
    pub total_tokens: u64,
    pub fresh_input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub total_cost: String,
}

/// 一组请求的速度与等待时间。每日合计没有逐条计时，不含在内。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTiming {
    /// 分组方式：`total`、`bucket`、`app`、`model`、`effort`、`session`
    pub level: &'static str,
    /// 分组的值：时段；工具；工具与模型；工具、模型与思考强度；会话标识
    pub key: Vec<String>,
    /// 速度的分子与分母，可以相加；速度 = 输出 Token ÷ 毫秒 × 1000
    pub speed_output_tokens: u64,
    pub speed_duration_ms: u64,
    /// 首字延迟与单次耗时的中位数（毫秒）
    pub first_token_ms: Option<u64>,
    pub first_token_samples: u64,
    pub duration_ms: Option<u64>,
    pub duration_samples: u64,
    /// 由会话日志的时间戳推算，而非实际计时
    pub estimated: bool,
}

/// 实际计时与推算的口径不同，分开累计；有实际计时的以它为准。
#[derive(Default)]
struct TimingSamples {
    exact_speed: (u64, u64),
    estimated_speed: (u64, u64),
    exact_first: Vec<u64>,
    estimated_first: Vec<u64>,
    durations: Vec<u64>,
}

/// Antigravity 把思考强度写在模型名末尾（`gemini-4-neon-high`）。名称归并会去掉它，因此先取出来。
fn split_effort(model: String, effort: Option<String>) -> (String, Option<String>) {
    if effort.is_none() && model.starts_with("gemini-") {
        if let Some((base, tier)) = model.rsplit_once('-') {
            if matches!(tier, "minimal" | "low" | "medium" | "high" | "xhigh" | "max") {
                return (base.to_string(), Some(tier.to_string()));
            }
        }
    }
    (model, effort)
}

fn count(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    row.get::<_, i64>(index).map(|value| value.max(0) as u64)
}

impl Database {
    /// 有请求明细的会话，按费用从高到低。明细过期、已并入每日合计的用量不含在内。
    pub fn get_session_stats(
        &self,
        start_date: Option<i64>,
        end_date: Option<i64>,
        app_type: Option<&str>,
    ) -> Result<Vec<SessionStats>, AppError> {
        let conn = self.read_conn()?;
        let filter = UsageFilter {
            app_type,
            provider_name: None,
            model: None,
            pricing: OnceCell::new(),
        };
        let mut conditions = filter.detail_where(&conn, start_date, end_date)?;
        conditions.push_condition("COALESCE(l.session_id, '') <> ''");
        let (where_clause, params) = conditions.into_where();
        let join = filter.join("l", "p");
        let app = folded_app_type_sql("l.app_type");
        let tokens = real_total_tokens_sql("l");
        let fresh = fresh_input_sql("l");
        let sql = format!(
            "SELECT l.session_id, {app}, COUNT(*), COALESCE(SUM({tokens}), 0),
                    COALESCE(SUM(CAST(l.total_cost_usd AS REAL)), 0),
                    COALESCE(SUM(l.cache_read_tokens), 0),
                    COALESCE(SUM(({fresh}) + l.cache_creation_tokens + l.cache_read_tokens), 0),
                    MIN(l.created_at), MAX(l.created_at)
             FROM proxy_request_logs l {join} {where_clause}
             GROUP BY 1, 2 ORDER BY 5 DESC, 1"
        );
        let mut stmt = conn.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
        let rows = stmt.query_map(params.as_slice(), |row| {
            Ok(SessionStats {
                session_id: row.get(0)?,
                app_type: row.get(1)?,
                request_count: count(row, 2)?,
                total_tokens: count(row, 3)?,
                total_cost: format!("{:.6}", row.get::<_, f64>(4)?),
                cache_read_tokens: count(row, 5)?,
                cacheable_input_tokens: count(row, 6)?,
                first_at: row.get(7)?,
                last_at: row.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 按时段、工具、模型与思考强度拆分的用量。
    ///
    /// 不限会话且按天统计时，并入每日合计（没有思考强度）。每日合计只算被范围完整覆盖的日子，与其他统计相同。
    pub fn get_usage_slices(
        &self,
        start_date: Option<i64>,
        end_date: Option<i64>,
        app_type: Option<&str>,
        session_id: Option<&str>,
        hourly: bool,
    ) -> Result<Vec<UsageSlice>, AppError> {
        let conn = self.read_conn()?;
        let filter = UsageFilter {
            app_type,
            provider_name: None,
            model: None,
            pricing: OnceCell::new(),
        };
        let mut conditions = filter.detail_where(&conn, start_date, end_date)?;
        if let Some(session) = session_id {
            conditions.push("l.session_id = ?", session.to_string());
        }
        let (where_clause, mut params) = conditions.into_where();
        let join = filter.join("l", "p");
        let app = folded_app_type_sql("l.app_type");
        let tokens = real_total_tokens_sql("l");
        let fresh = fresh_input_sql("l");
        let model = effective_model_sql("l");
        let format = if hourly { "%Y-%m-%dT%H" } else { "%Y-%m-%d" };
        let mut sql = format!(
            "SELECT strftime('{format}', l.created_at, 'unixepoch', 'localtime'), {app}, {model}, NULLIF(l.reasoning_effort, ''),
                    COUNT(*), COALESCE(SUM({tokens}), 0), COALESCE(SUM({fresh}), 0), COALESCE(SUM(l.output_tokens), 0),
                    COALESCE(SUM(l.cache_read_tokens), 0), COALESCE(SUM(l.cache_creation_tokens), 0),
                    COALESCE(SUM(CAST(l.total_cost_usd AS REAL)), 0)
             FROM proxy_request_logs l {join} {where_clause}
             GROUP BY 1, 2, 3, 4"
        );
        if session_id.is_none() && !hourly {
            let bounds = compute_rollup_date_bounds(start_date, end_date)?;
            let (rollup_where, rollup_params) = filter.rollup_where(&conn, &bounds)?.into_where();
            let rollup_join = filter.join("r", "p2");
            let app = folded_app_type_sql("r.app_type");
            let tokens = real_total_tokens_sql("r");
            let fresh = fresh_input_sql("r");
            let model = effective_model_sql("r");
            sql.push_str(&format!(
                " UNION ALL
                 SELECT r.date, {app}, {model}, NULL,
                    COALESCE(SUM(r.request_count), 0), COALESCE(SUM({tokens}), 0), COALESCE(SUM({fresh}), 0), COALESCE(SUM(r.output_tokens), 0),
                    COALESCE(SUM(r.cache_read_tokens), 0), COALESCE(SUM(r.cache_creation_tokens), 0),
                    COALESCE(SUM(CAST(r.total_cost_usd AS REAL)), 0)
                 FROM usage_daily_rollups r {rollup_join} {rollup_where}
                 GROUP BY 1, 2, 3"
            ));
            params.extend(rollup_params);
        }

        type Key = (String, String, String, Option<String>);
        let mut grouped: std::collections::BTreeMap<Key, ([u64; 6], f64)> = Default::default();
        let mut names: HashMap<String, String> = HashMap::new();
        let mut stmt = conn.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
        let rows = stmt.query_map(params.as_slice(), |row| {
            let key: Key = (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
            let mut numbers = [0u64; 6];
            for (offset, number) in numbers.iter_mut().enumerate() {
                *number = count(row, 4 + offset)?;
            }
            Ok((key, numbers, row.get::<_, f64>(10)?))
        })?;
        for row in rows {
            let ((bucket, app, raw, effort), numbers, cost) = row?;
            let (raw, effort) = split_effort(raw, effort);
            // 同一模型的不同写法归并为一个名称，与模型统计一致
            let name = match names.get(&raw) {
                Some(name) => name.clone(),
                None => {
                    let name = statistics_model_with(filter.pricing(&conn)?, &raw)?;
                    names.insert(raw, name.clone());
                    name
                }
            };
            let entry = grouped.entry((bucket, app, name, effort)).or_default();
            for (sum, number) in entry.0.iter_mut().zip(numbers) {
                *sum += number;
            }
            entry.1 += cost;
        }
        Ok(grouped
            .into_iter()
            .map(|((bucket, app_type, model, reasoning_effort), (n, cost))| UsageSlice {
                bucket,
                app_type,
                model,
                reasoning_effort,
                request_count: n[0],
                total_tokens: n[1],
                fresh_input_tokens: n[2],
                output_tokens: n[3],
                cache_read_tokens: n[4],
                cache_creation_tokens: n[5],
                total_cost: format!("{cost:.6}"),
            })
            .collect())
    }
}

impl Database {
    /// 速度、首字延迟与耗时，按合计、时段、工具、模型、思考强度与会话分组。口径与模型统计相同。
    pub fn get_usage_timing(
        &self,
        start_date: Option<i64>,
        end_date: Option<i64>,
        app_type: Option<&str>,
        session_id: Option<&str>,
        hourly: bool,
    ) -> Result<Vec<UsageTiming>, AppError> {
        let conn = self.read_conn()?;
        let filter = UsageFilter {
            app_type,
            provider_name: None,
            model: None,
            pricing: OnceCell::new(),
        };
        let mut conditions = filter.detail_where(&conn, start_date, end_date)?;
        if let Some(session) = session_id {
            conditions.push("l.session_id = ?", session.to_string());
        }
        conditions.push_condition("l.latency_ms > 0 AND l.status_code >= 200 AND l.status_code < 300");
        let (where_clause, params) = conditions.into_where();
        let join = filter.join("l", "p");
        let app = folded_app_type_sql("l.app_type");
        let model = effective_model_sql("l");
        let format = if hourly { "%Y-%m-%dT%H" } else { "%Y-%m-%d" };
        let (speed, est_speed) = (speed_eligible_sql("l"), speed_estimate_eligible_sql("l"));
        let (first, est_first) = (first_token_eligible_sql("l"), est_first_token_eligible_sql("l"));
        let sql = format!(
            "SELECT strftime('{format}', l.created_at, 'unixepoch', 'localtime'), {app}, {model},
                    NULLIF(l.reasoning_effort, ''), COALESCE(l.session_id, ''), l.output_tokens, l.latency_ms,
                    l.first_token_ms, ({speed}), ({est_speed}), ({first}), ({est_first})
             FROM proxy_request_logs l {join} {where_clause}"
        );
        let mut stmt = conn.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
        let mut rows = stmt.query(params.as_slice())?;
        let mut names: HashMap<String, String> = HashMap::new();
        let mut groups: std::collections::BTreeMap<(&'static str, Vec<String>), TimingSamples> =
            Default::default();
        while let Some(row) = rows.next()? {
            let (raw, effort) = split_effort(row.get(2)?, row.get(3)?);
            let name = match names.get(&raw) {
                Some(name) => name.clone(),
                None => {
                    let name = statistics_model_with(filter.pricing(&conn)?, &raw)?;
                    names.insert(raw, name.clone());
                    name
                }
            };
            let (bucket, app, session): (String, String, String) =
                (row.get(0)?, row.get(1)?, row.get(4)?);
            let (output, latency) = (count(row, 5)?, count(row, 6)?);
            let first_token = row.get::<_, Option<i64>>(7)?.map(|ms| ms.max(0) as u64);
            let flag = |index: usize| -> rusqlite::Result<bool> {
                Ok(row.get::<_, Option<bool>>(index)?.unwrap_or(false))
            };
            let (speed, est_speed, first, est_first) = (flag(8)?, flag(9)?, flag(10)?, flag(11)?);
            let keys = [
                ("total", vec![]),
                ("bucket", vec![bucket]),
                ("app", vec![app.clone()]),
                ("model", vec![app.clone(), name.clone()]),
                ("effort", vec![app, name, effort.unwrap_or_default()]),
                ("session", vec![session]),
            ];
            for key in keys {
                let samples = groups.entry(key).or_default();
                samples.durations.push(latency);
                if speed {
                    samples.exact_speed.0 += output;
                    samples.exact_speed.1 += latency.saturating_sub(first_token.unwrap_or(0));
                } else if est_speed {
                    samples.estimated_speed.0 += output;
                    samples.estimated_speed.1 += latency;
                }
                match first_token {
                    Some(ms) if first => samples.exact_first.push(ms),
                    Some(ms) if est_first => samples.estimated_first.push(ms),
                    _ => {}
                }
            }
        }
        let median = |values: &mut Vec<u64>| (!values.is_empty()).then(|| select_median(values));
        Ok(groups
            .into_iter()
            .map(|((level, key), mut samples)| {
                let exact = samples.exact_speed.1 > 0 || !samples.exact_first.is_empty();
                let (speed, mut first) = if exact {
                    (samples.exact_speed, samples.exact_first)
                } else {
                    (samples.estimated_speed, samples.estimated_first)
                };
                UsageTiming {
                    level,
                    key,
                    speed_output_tokens: speed.0,
                    speed_duration_ms: speed.1,
                    first_token_samples: first.len() as u64,
                    first_token_ms: median(&mut first),
                    duration_samples: samples.durations.len() as u64,
                    duration_ms: median(&mut samples.durations),
                    estimated: !exact,
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert(db: &Database, id: &str, session: &str, effort: &str, at: i64, cost: &str) -> Result<(), AppError> {
        let conn = lock_conn!(db.conn);
        conn.execute(
            "INSERT INTO proxy_request_logs (request_id, provider_id, app_type, model, request_model, input_tokens, output_tokens,
                cache_read_tokens, cache_creation_tokens, total_cost_usd, latency_ms, status_code, created_at, data_source, session_id, reasoning_effort)
             VALUES (?1, '_session', 'claude', 'claude-opus-5-6', NULL, 10, 20, 70, 0, ?2, 100, 200, ?3, 'session_log', ?4, ?5)",
            rusqlite::params![id, cost, at, session, effort],
        )?;
        Ok(())
    }

    #[test]
    fn timing_uses_totals_for_speed_and_medians_for_waiting() -> Result<(), AppError> {
        let db = Database::memory()?;
        for (id, session, effort) in [("a", "s1", "high"), ("b", "s1", "high"), ("c", "s2", "xhigh"), ("d", "s2", "xhigh")] {
            insert(&db, id, session, effort, 1_700_000_000, "1")?;
        }
        {
            let conn = lock_conn!(db.conn);
            // 输出不足 200 的不计速度；没有首字的不计首字延迟
            for (id, output, latency, first) in [("a", 1000, 10_000, Some(1000)), ("b", 500, 20_000, Some(3000)), ("c", 100, 2_000, Some(500)), ("d", 3000, 30_000, None)] {
                conn.execute(
                    "UPDATE proxy_request_logs SET output_tokens = ?2, latency_ms = ?3, first_token_ms = ?4 WHERE request_id = ?1",
                    rusqlite::params![id, output, latency, first],
                )?;
            }
        }
        let timing = db.get_usage_timing(None, None, None, None, false)?;
        let find = |level: &str, last: &str| {
            timing
                .iter()
                .find(|t| t.level == level && t.key.last().map_or("", String::as_str) == last)
                .unwrap()
        };
        let total = find("total", "");
        assert_eq!((total.speed_output_tokens, total.speed_duration_ms), (4500, 60_000));
        assert_eq!((total.first_token_ms, total.first_token_samples), (Some(1000), 3));
        assert_eq!((total.duration_ms, total.duration_samples), (Some(15_000), 4));
        assert!(total.estimated);
        assert_eq!(find("effort", "high").first_token_ms, Some(2000));
        assert_eq!(find("session", "s2").speed_output_tokens, 3000);
        assert_eq!(db.get_usage_timing(None, None, None, Some("s1"), false)?.iter().find(|t| t.level == "total").unwrap().duration_samples, 2);
        Ok(())
    }

    #[test]
    fn effort_is_taken_from_gemini_names_only() {
        let split = |model: &str, effort: Option<&str>| split_effort(model.into(), effort.map(Into::into));
        assert_eq!(split("gemini-4-neon-xhigh", None), ("gemini-4-neon".into(), Some("xhigh".into())));
        assert_eq!(split("gemini-3.8-flash", None), ("gemini-3.8-flash".into(), None));
        assert_eq!(split("o4-high", None), ("o4-high".into(), None));
        assert_eq!(split("claude-opus-5-6", Some("high")), ("claude-opus-5-6".into(), Some("high".into())));
    }

    #[test]
    fn sessions_and_slices_add_up_to_the_summary() -> Result<(), AppError> {
        let db = Database::memory()?;
        let day = Local.with_ymd_and_hms(2026, 12, 20, 9, 0, 0).unwrap().timestamp();
        insert(&db, "a", "one", "xhigh", day, "2.5")?;
        insert(&db, "b", "one", "high", day + 3600, "1")?;
        insert(&db, "c", "two", "xhigh", day + 86400, "0.5")?;
        {
            let conn = lock_conn!(db.conn);
            conn.execute(
                "INSERT INTO usage_daily_rollups (date, app_type, provider_id, model, request_count, success_count, input_tokens, output_tokens,
                    cache_read_tokens, cache_creation_tokens, total_cost_usd)
                 VALUES ('2026-10-01', 'claude', '_session', 'claude-opus-5-6', 4, 4, 1, 2, 3, 4, '8')",
                [],
            )?;
        }
        let end = day + 2 * 86400;

        let sessions = db.get_session_stats(Some(0), Some(end), None)?;
        assert_eq!(sessions.iter().map(|s| s.session_id.as_str()).collect::<Vec<_>>(), ["one", "two"]);
        assert_eq!((sessions[0].request_count, sessions[0].total_tokens, sessions[0].total_cost.as_str()), (2, 200, "3.500000"));

        let slices = db.get_usage_slices(Some(0), Some(end), None, None, false)?;
        let cost: f64 = slices.iter().map(|s| s.total_cost.parse::<f64>().unwrap()).sum();
        let summary = db.get_usage_summary(Some(0), Some(end), None, None, None)?;
        assert!((cost - summary.total_cost.parse::<f64>().unwrap()).abs() < 1e-9);
        assert_eq!(slices.iter().map(|s| s.request_count).sum::<u64>(), summary.total_requests);
        assert_eq!(slices[0].bucket, "2026-10-01");
        assert_eq!(slices[0].reasoning_effort, None);

        let one = db.get_usage_slices(Some(0), Some(end), None, Some("one"), true)?;
        assert_eq!(
            one.iter().map(|s| (s.bucket.as_str(), s.reasoning_effort.as_deref())).collect::<Vec<_>>(),
            [("2026-12-20T09", Some("xhigh")), ("2026-12-20T10", Some("high"))]
        );

        let logs = db.get_request_logs(&LogFilters { session_id: Some("two".into()), ..Default::default() }, 0, 10)?;
        assert_eq!((logs.total, logs.data.len()), (1, 1));
        Ok(())
    }
}
