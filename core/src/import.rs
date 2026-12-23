//! 从 cc-switch 的数据库导入历史用量。
//!
//! cc-switch 通常正在运行：源库只读打开、遵循 WAL，不写入也不触发 checkpoint；一个读事务内
//! 把用量相关的表复制到临时库后立即关闭。providers 表只读取 id、app_type、name 三列，settings
//! 表不读取。临时库按需升级到当前结构，再在一个事务内并入本应用的数据库。
//!
//! # 避免重复计数的规则
//!
//! 两边可能扫描过同一批日志，各自的进度又不同，而且都会把过期的明细汇总后删除，汇总里
//! 已经没有请求 ID。因此按「自然日 + 工具」分别决定（claude-desktop 归入 claude）：
//!
//! 1. 该日该工具只有明细：按请求 ID 取并集。会话日志的请求 ID 由日志内容决定，两边相同。
//!    同一请求以路由记录优先，其次取输出 token 较多（写完整）的一份，相同时取 cc-switch 的，
//!    保留它当时计算的费用。
//! 2. 任意一边已有汇总：无法逐条比对，整日只采用请求数较多的一边。相同时取 cc-switch 的，
//!    费用也相同则不必改动。
//!    两边都是同一批日志的子集，较多的一边通常包含另一边；万一不包含，宁可少计也不重复计。
//! 3. 扫描进度（session_log_sync）逐个文件取较新的一份。较新的进度之前的内容，必定已在产生
//!    它的那一边入库，并入之后就在本库里，下次扫描从那里继续，不会再读一遍。
//! 4. 去重账本（session_usage_dedup）取并集：它只用来阻止已清理的请求再次入库。
//!
//! 路由与会话日志的重复，统计查询会剔除一部分工具的（见 `effective_usage_log_filter`）；其余
//! 工具由 cc-switch 在扫描时直接跳过，本应用先前单独扫描时却会入库。并入后把 cc-switch 已经
//! 看过、又没有收录的这类行删除。
//!
//! 按这套规则，重复导入同一个库、先扫描后导入、先导入后扫描，结果都相同。

use crate::database::{lock_conn, sqlite_uri, Database, SCHEMA_VERSION};
use crate::error::{tr, AppError};
use crate::services::usage_stats::effective_usage_log_filter;
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 导入结果，只计新增或有变化的部分；重复导入时各项为 0。
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportResult {
    pub requests: u64,
    pub daily_rollups: u64,
    pub pricing: u64,
    pub synced_files: u64,
}

const LOG_COLUMNS: &str = "request_id, provider_id, app_type, model, request_model, pricing_model,
    reasoning_effort, pricing_tier, input_tokens, output_tokens, cache_read_tokens,
    cache_creation_tokens, input_token_semantics, input_cost_usd, output_cost_usd,
    cache_read_cost_usd, cache_creation_cost_usd, total_cost_usd, latency_ms, first_token_ms,
    duration_ms, status_code, error_message, session_id, provider_type, is_streaming,
    cost_multiplier, created_at, data_source";
const ROLLUP_COLUMNS: &str = "date, app_type, provider_id, model, request_model, pricing_model,
    request_count, success_count, input_tokens, output_tokens, cache_read_tokens,
    cache_creation_tokens, input_token_semantics, total_cost_usd, avg_latency_ms";
const CURSOR_COLUMNS: &str = "file_path, last_modified, last_line_offset, last_synced_at,
    last_byte_offset, last_tail_fingerprint, parser_state, reasoning_effort_synced";
const PRICING_COLUMNS: &str = "model_id, display_name, input_cost_per_million,
    output_cost_per_million, cache_read_cost_per_million, cache_creation_cost_per_million";

/// 整表复制的用量表；providers 只取三列，单独处理。
const TABLES: [&str; 5] = [
    "proxy_request_logs",
    "usage_daily_rollups",
    "model_pricing",
    "session_log_sync",
    "session_usage_dedup",
];

/// 明细行所在的自然日，与汇总时的算法一致
const DAY: &str = "date(created_at, 'unixepoch', 'localtime')";
/// 归入同一工具统计的应用
const APP: &str = "CASE WHEN app_type = 'claude-desktop' THEN 'claude' ELSE app_type END";

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// 只读连接的 URI。有 `-wal` 时 cc-switch 可能正在运行，走正常的 WAL 协议读到最新提交；没有
/// 时库文件本身就是完整的，用 immutable 打开，不会在它的目录里新建 `-wal` / `-shm`。
fn source_uri(path: &Path) -> String {
    let query = if sibling(path, "-wal").exists() {
        "mode=ro"
    } else {
        "mode=ro&immutable=1"
    };
    sqlite_uri(path, query)
}

fn has_table(conn: &Connection, schema: &str, table: &str) -> Result<bool, AppError> {
    Ok(conn.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM {schema}.sqlite_master WHERE type='table' AND name=?1)"
        ),
        [table],
        |row| row.get(0),
    )?)
}

/// 把源库的用量表复制到临时库并升级到当前结构。
fn copy_to_stage(source: &Path, stage: &Path) -> Result<(), AppError> {
    let conn = Connection::open_with_flags(
        stage,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI,
    )?;
    // 关闭连接时 SQLite 默认会尝试 checkpoint；这个设置对附加的源库同样有效。
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")?;
    conn.execute("ATTACH DATABASE ?1 AS source", [source_uri(source)])
        .map_err(|error| {
            AppError::Database(tr!(
                "无法读取 CC Switch 的数据库：{error}",
                "Couldn’t read the CC Switch database: {error}"
            ))
        })?;

    // 一个读事务内取完，明细与扫描进度才对得上
    conn.execute_batch("BEGIN")?;
    let version: i32 = conn
        .query_row("PRAGMA source.user_version", [], |row| row.get(0))
        .map_err(|error| {
            AppError::Database(tr!(
                "无法读取 CC Switch 的数据库：{error}",
                "Couldn’t read the CC Switch database: {error}"
            ))
        })?;
    if !has_table(&conn, "source", "proxy_request_logs")? {
        return Err(AppError::InvalidInput(tr!(
            "所选文件不是 CC Switch 的数据库，或其中没有用量记录。",
            "The selected file isn’t a CC Switch database, or it contains no usage records."
        )));
    }
    if version > SCHEMA_VERSION {
        return Err(AppError::InvalidInput(tr!(
            "该数据库由更新版本的 CC Switch 创建（结构版本 {version}，目前支持到 {SCHEMA_VERSION}），请更新本应用后重试。", "This database was created by a newer version of CC Switch (schema version {version}; up to {SCHEMA_VERSION} is supported). Update Sessions Helper and try again."
        )));
    }
    for table in TABLES {
        if !has_table(&conn, "source", table)? {
            continue;
        }
        let create: String = conn.query_row(
            "SELECT sql FROM source.sqlite_master WHERE type='table' AND name=?1",
            [table],
            |row| row.get(0),
        )?;
        conn.execute_batch(&create)?;
        conn.execute_batch(&format!(
            "INSERT INTO main.{table} SELECT * FROM source.{table};"
        ))?;
    }
    conn.execute_batch(
        "CREATE TABLE main.providers (
            id TEXT NOT NULL, app_type TEXT NOT NULL, name TEXT NOT NULL,
            PRIMARY KEY (id, app_type)
         );",
    )?;
    if has_table(&conn, "source", "providers")? {
        conn.execute_batch(
            "INSERT INTO main.providers (id, app_type, name)
             SELECT id, app_type, name FROM source.providers;",
        )?;
    }
    conn.execute_batch("COMMIT; DETACH DATABASE source;")?;

    // 旧版本的库先升级；步骤与 cc-switch 启动时相同
    Database::set_user_version(&conn, version)?;
    Database::create_tables_on_conn(&conn)?;
    Database::apply_schema_migrations_on_conn(&conn)?;

    let effective = effective_usage_log_filter("l");
    conn.execute_batch(&format!(
        "CREATE TABLE days AS {};
         CREATE TABLE proxied AS
            SELECT {DAY} AS day, {APP} AS app, MAX(created_at) AS seen_until
            FROM proxy_request_logs
            GROUP BY 1, 2
            HAVING MAX(COALESCE(data_source, 'proxy') = 'proxy');",
        day_totals_sql(&effective)
    ))?;
    conn.close().map_err(|(_, error)| {
        AppError::Database(tr!(
            "关闭导入用的临时库失败：{error}",
            "Couldn’t close the temporary import database: {error}"
        ))
    })
}

/// 每日每工具的请求数与费用，以及是否含有汇总。明细按汇总时的口径剔除跨来源的重复。
fn day_totals_sql(effective_filter: &str) -> String {
    format!(
        "SELECT day, app, SUM(n) AS total, SUM(cost) AS cost, MAX(rolled) AS rolled FROM (
            SELECT date AS day, {APP} AS app, request_count AS n,
                   CAST(total_cost_usd AS REAL) AS cost, 1 AS rolled
            FROM main.usage_daily_rollups
            UNION ALL
            SELECT {DAY}, {APP}, 1, CAST(total_cost_usd AS REAL), 0
            FROM main.proxy_request_logs l WHERE {effective_filter}
         ) GROUP BY day, app"
    )
}

fn merge(tx: &Transaction<'_>, keep_pricing: &[String]) -> Result<ImportResult, AppError> {
    let effective = effective_usage_log_filter("l");
    // 规则 2：已有汇总的日子整日取一边。take_source 为 1 时用 cc-switch 的，为 0 时用本库的。
    tx.execute_batch(&format!(
        "CREATE TEMP TABLE own_days AS {};
         CREATE TEMP TABLE whole_days (day, app, take_source, PRIMARY KEY (day, app));
         INSERT INTO whole_days
            SELECT s.day, s.app, o.day IS NULL OR s.total > o.total
                OR (s.total = o.total AND ABS(s.cost - o.cost) > 0.000001 * MAX(1, s.cost))
            FROM stage.days s LEFT JOIN own_days o ON o.day = s.day AND o.app = s.app
            WHERE s.rolled OR COALESCE(o.rolled, 0);",
        day_totals_sql(&effective)
    ))?;

    let count = |sql: &str| -> Result<u64, AppError> {
        Ok(tx.query_row(sql, [], |row| row.get::<_, i64>(0))? as u64)
    };
    let wanted_logs = format!(
        "FROM stage.proxy_request_logs s
         WHERE ({DAY}, {APP}) NOT IN (SELECT day, app FROM whole_days WHERE NOT take_source)"
    );
    let wanted_rollups = format!(
        "FROM stage.usage_daily_rollups
         WHERE (date, {APP}) IN (SELECT day, app FROM whole_days WHERE take_source)"
    );
    let mut result = ImportResult {
        requests: count(&format!(
            "SELECT COUNT(*) {wanted_logs}
               AND NOT EXISTS (SELECT 1 FROM main.proxy_request_logs o
                               WHERE o.request_id = s.request_id)"
        ))?,
        daily_rollups: count(&format!(
            "SELECT COUNT(*) FROM (SELECT {ROLLUP_COLUMNS} {wanted_rollups}
                EXCEPT SELECT {ROLLUP_COLUMNS} FROM main.usage_daily_rollups)"
        ))?,
        ..Default::default()
    };

    tx.execute_batch(&format!(
        "DELETE FROM main.usage_daily_rollups
         WHERE (date, {APP}) IN (SELECT day, app FROM whole_days WHERE take_source);
         INSERT INTO main.usage_daily_rollups ({ROLLUP_COLUMNS})
         SELECT {ROLLUP_COLUMNS} {wanted_rollups};

         DELETE FROM main.proxy_request_logs
         WHERE ({DAY}, {APP}) IN (SELECT day, app FROM whole_days WHERE take_source);
         -- 规则 1：本库的一份更完整或两份相同时保留，否则用 cc-switch 的替换
         INSERT OR REPLACE INTO main.proxy_request_logs ({LOG_COLUMNS})
         SELECT {LOG_COLUMNS} {wanted_logs}
           AND NOT EXISTS (
                SELECT 1 FROM main.proxy_request_logs o
                WHERE o.request_id = s.request_id
                  AND CASE WHEN o.data_source = s.data_source
                        THEN o.output_tokens > s.output_tokens
                            OR (o.output_tokens = s.output_tokens
                                AND o.total_cost_usd = s.total_cost_usd)
                        ELSE o.data_source = 'proxy' END);
         -- 查询时不去重的工具：cc-switch 已扫描到该时刻、却没有收录的会话行，是它判定的重复
         DELETE FROM main.proxy_request_logs
         WHERE data_source NOT IN
                ('proxy', 'session_log', 'codex_session', 'gemini_session', 'opencode_session')
           AND NOT EXISTS (SELECT 1 FROM stage.proxy_request_logs s
                           WHERE s.request_id = main.proxy_request_logs.request_id)
           AND created_at <= (SELECT seen_until FROM stage.proxied
                              WHERE day = {DAY} AND app = {APP});

         INSERT OR IGNORE INTO main.session_usage_dedup
            (data_source, request_id, semantic_id, has_entry_id)
         SELECT data_source, request_id, semantic_id, has_entry_id FROM stage.session_usage_dedup;

         INSERT INTO main.providers (id, app_type, name)
         SELECT id, app_type, name FROM stage.providers WHERE true
         ON CONFLICT (id, app_type) DO UPDATE SET name = excluded.name;"
    ))?;

    // 规则 3
    let newer = |new: &str, old: &str| {
        format!(
            "({new}.last_modified, COALESCE({new}.last_byte_offset, -1), {new}.last_line_offset)
             > ({old}.last_modified, COALESCE({old}.last_byte_offset, -1), {old}.last_line_offset)"
        )
    };
    let assignments = |columns: &str, key: &str| {
        columns
            .split(',')
            .map(str::trim)
            .filter(|column| *column != key)
            .map(|column| format!("{column} = excluded.{column}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    result.synced_files = tx.execute(
        &format!(
            "INSERT INTO main.session_log_sync ({CURSOR_COLUMNS})
             SELECT {CURSOR_COLUMNS} FROM stage.session_log_sync WHERE true
             ON CONFLICT (file_path) DO UPDATE SET {} WHERE {}",
            assignments(CURSOR_COLUMNS, "file_path"),
            newer("excluded", "session_log_sync")
        ),
        [],
    )? as u64;

    // 用户在本应用里改过或删除过的价格不覆盖
    tx.execute_batch("CREATE TEMP TABLE kept_pricing (model_id TEXT PRIMARY KEY);")?;
    for model_id in keep_pricing {
        tx.execute("INSERT OR IGNORE INTO kept_pricing VALUES (?1)", [model_id])?;
    }
    result.pricing = tx.execute(
        &format!(
            "INSERT INTO main.model_pricing ({PRICING_COLUMNS})
             SELECT {PRICING_COLUMNS} FROM stage.model_pricing
             WHERE model_id NOT IN (SELECT model_id FROM kept_pricing)
             ON CONFLICT (model_id) DO UPDATE SET {}
             WHERE (input_cost_per_million, output_cost_per_million, cache_read_cost_per_million,
                    cache_creation_cost_per_million)
                <> (excluded.input_cost_per_million, excluded.output_cost_per_million,
                    excluded.cache_read_cost_per_million, excluded.cache_creation_cost_per_million)",
            assignments(PRICING_COLUMNS, "model_id")
        ),
        [],
    )? as u64;
    tx.execute_batch("DROP TABLE own_days; DROP TABLE whole_days; DROP TABLE kept_pricing;")?;
    Ok(result)
}

/// 导入 `source`（cc-switch.db）。调用方须持有 `session_sync_lock`，期间不能有扫描。
pub(crate) fn import_cc_switch(
    db: &Database,
    own_path: &Path,
    source: &Path,
) -> Result<ImportResult, AppError> {
    let source = source
        .canonicalize()
        .map_err(|error| AppError::io(source, error))?;
    if own_path.canonicalize().is_ok_and(|own| own == source) {
        return Err(AppError::InvalidInput(tr!(
            "所选文件是本应用自己的数据库，无需导入。",
            "The selected file is this app’s own database, so there’s nothing to import."
        )));
    }

    let folder = tempfile::Builder::new()
        .prefix(".import-")
        .tempdir_in(crate::config::get_app_config_dir())
        .map_err(|error| AppError::io(crate::config::get_app_config_dir(), error))?;
    let stage = folder.path().join("stage.db");
    copy_to_stage(&source, &stage)?;

    // cc-switch 的自定义价格除了价格表，还记在同目录的 model-pricing.json
    let keep_pricing = crate::services::model_pricing::overridden_model_ids()?;
    crate::database::refresh_time_zone();
    let result = {
        let mut conn = lock_conn!(db.conn);
        conn.execute(
            "ATTACH DATABASE ?1 AS stage",
            [stage.to_string_lossy().as_ref()],
        )?;
        let merged = (|| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let result = merge(&tx, &keep_pricing)?;
            tx.commit()?;
            Ok::<_, AppError>(result)
        })();
        conn.execute_batch("DETACH DATABASE stage")?;
        merged?
    };

    crate::services::model_pricing::merge_pricing_file(
        &source.with_file_name("model-pricing.json"),
    );
    // 源库的内置价格可能较旧：补上缺少的模型、修正已知过时的价格，再应用用户自己的修改
    db.ensure_model_pricing_seeded()?;
    crate::services::model_pricing::sync_local_model_pricing(db)?;
    if result.pricing > 0 {
        if let Err(error) = db.backfill_missing_usage_costs() {
            log::warn!("导入价格后回填历史用量成本失败: {error}");
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestHome;
    use serial_test::serial;

    /// 一个 cc-switch 数据库，外加本应用的数据库
    struct Fixture {
        _home: TestHome,
        own_path: PathBuf,
        source: PathBuf,
        db: Database,
        /// 保持打开，模拟正在运行的 cc-switch：新写入停留在 WAL 里
        upstream: Connection,
    }

    impl Fixture {
        fn new() -> Self {
            let home = TestHome::new();
            // 本应用的数据目录与 cc-switch 的不同
            let own_path = home.path().join(".cc-switch/usage.db");
            let folder = home.path().join("upstream");
            std::fs::create_dir(&folder).unwrap();
            let source = folder.join("cc-switch.db");
            let upstream = Connection::open(&source).unwrap();
            upstream
                .query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
                .unwrap();
            upstream
                .execute_batch(
                    "CREATE TABLE providers (
                        id TEXT NOT NULL, app_type TEXT NOT NULL, name TEXT NOT NULL,
                        settings_config TEXT NOT NULL, PRIMARY KEY (id, app_type));
                     INSERT INTO providers VALUES ('p1', 'claude', 'Packy', 'secret');",
                )
                .unwrap();
            Database::create_tables_on_conn(&upstream).unwrap();
            Database::set_user_version(&upstream, SCHEMA_VERSION).unwrap();
            let db = Database::open(&own_path).unwrap();
            Self {
                _home: home,
                own_path,
                source,
                db,
                upstream,
            }
        }

        fn import(&self) -> ImportResult {
            import_cc_switch(&self.db, &self.own_path, &self.source).unwrap()
        }

        fn own(&self, work: impl FnOnce(&Connection)) {
            work(&self.db.conn.lock().unwrap());
        }

        /// 统计页看到的请求数
        fn total(&self) -> u64 {
            self.db
                .get_usage_summary(None, None, None, None, None)
                .unwrap()
                .total_requests
        }
    }

    /// 从今天正午往前数，避开日界
    fn noon(days_ago: i64) -> i64 {
        use chrono::{Local, TimeZone};
        let today = Local::now().date_naive().and_hms_opt(12, 0, 0).unwrap();
        Local
            .from_local_datetime(&(today - chrono::Duration::days(days_ago)))
            .unwrap()
            .timestamp()
    }

    fn log(conn: &Connection, id: &str, app: &str, source: &str, output: i64, at: i64) {
        conn.execute(
            "INSERT INTO proxy_request_logs (
                request_id, provider_id, app_type, model, input_tokens, output_tokens,
                total_cost_usd, latency_ms, status_code, created_at, data_source
             ) VALUES (?1, '_session', ?2, 'm', 10, ?4, '1', 0, 200, ?5, ?3)",
            rusqlite::params![id, app, source, output, at],
        )
        .unwrap();
    }

    /// 费用与 `log` 一致，每次请求 1 美元
    fn rollup(conn: &Connection, app: &str, requests: i64, at: i64) {
        conn.execute(
            "INSERT INTO usage_daily_rollups
                (date, app_type, provider_id, model, request_count, total_cost_usd)
             VALUES (date(?3, 'unixepoch', 'localtime'), ?1, '_session', 'm', ?2, ?2)",
            rusqlite::params![app, requests, at],
        )
        .unwrap();
    }

    fn cursor(conn: &Connection, file: &str, modified: i64, offset: i64) {
        conn.execute(
            "INSERT INTO session_log_sync (file_path, last_modified, last_synced_at, last_byte_offset)
             VALUES (?1, ?2, 0, ?3)",
            rusqlite::params![file, modified, offset],
        )
        .unwrap();
    }

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[test]
    #[serial]
    fn copies_everything_once_and_leaves_the_running_source_untouched() {
        let f = Fixture::new();
        log(
            &f.upstream,
            "session:a",
            "claude",
            "session_log",
            5,
            noon(1),
        );
        log(
            &f.upstream,
            "session:b",
            "claude",
            "session_log",
            5,
            noon(2),
        );
        rollup(&f.upstream, "claude", 7, noon(60));
        cursor(&f.upstream, "a.jsonl", 10, 100);
        f.upstream
            .execute_batch(
                "INSERT INTO session_usage_dedup VALUES ('agy_session', 'agy:s:1', 'agy:s:1', 1);
                 INSERT INTO model_pricing VALUES ('my-model', 'Mine', '1', '2', '0', '0');",
            )
            .unwrap();
        let wal = sibling(&f.source, "-wal");
        let before = (
            std::fs::read(&f.source).unwrap(),
            std::fs::read(&wal).unwrap(),
        );

        let first = f.import();
        assert_eq!((first.requests, first.daily_rollups), (2, 1));
        assert_eq!((first.pricing, first.synced_files), (1, 1));
        assert_eq!(f.total(), 9);
        // 再导入一次：没有新内容，也没有重复计数
        assert_eq!(f.import(), ImportResult::default());
        assert_eq!(f.total(), 9);

        // 源库与 WAL 原样，没有触发 checkpoint
        assert!(!before.1.is_empty());
        assert!(std::fs::read(&f.source).unwrap() == before.0);
        assert!(std::fs::read(&wal).unwrap() == before.1);
        f.own(|conn| {
            assert_eq!(count(conn, "SELECT COUNT(*) FROM session_usage_dedup"), 1);
            let columns: Vec<String> = conn
                .prepare("SELECT name FROM pragma_table_info('providers')")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(columns, ["id", "app_type", "name"]);
        });
        // 临时库已删除
        let left: Vec<_> = std::fs::read_dir(f.own_path.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".import-"))
            .collect();
        assert!(left.is_empty());
    }

    #[test]
    #[serial]
    fn a_closed_source_is_read_without_creating_files_beside_it() {
        let f = Fixture::new();
        log(
            &f.upstream,
            "session:a",
            "claude",
            "session_log",
            5,
            noon(1),
        );
        let Fixture {
            _home,
            own_path,
            source,
            db,
            upstream,
        } = f;
        upstream.close().unwrap();
        assert!(!sibling(&source, "-wal").exists());
        let result = import_cc_switch(&db, &own_path, &source).unwrap();
        assert_eq!(result.requests, 1);
        for suffix in ["-wal", "-shm", "-journal"] {
            assert!(!sibling(&source, suffix).exists(), "{suffix}");
        }
    }

    /// 本应用先扫描过同一批日志：按请求 ID 取并集，两边各自多出来的都保留。
    #[test]
    #[serial]
    fn details_scanned_by_both_are_merged_by_request_id() {
        let f = Fixture::new();
        for id in ["session:a", "session:b", "session:only-upstream"] {
            log(&f.upstream, id, "claude", "session_log", 5, noon(1));
        }
        f.own(|conn| {
            for id in ["session:a", "session:b", "session:only-own"] {
                log(conn, id, "claude", "session_log", 5, noon(1));
            }
            // 本库扫描得晚，拿到的是写完整的回复
            conn.execute_batch(
                "UPDATE proxy_request_logs SET output_tokens = 90 WHERE request_id = 'session:a'",
            )
            .unwrap();
        });
        // 另一条正相反，cc-switch 的更完整
        f.upstream
            .execute_batch(
                "UPDATE proxy_request_logs SET output_tokens = 80 WHERE request_id = 'session:b'",
            )
            .unwrap();
        assert_eq!(f.import().requests, 1);
        assert_eq!(f.total(), 4);
        f.own(|conn| {
            let outputs = "SELECT SUM(output_tokens) FROM proxy_request_logs
                 WHERE request_id IN ('session:a', 'session:b')";
            assert_eq!(count(conn, outputs), 170);
        });
        assert_eq!(f.import(), ImportResult::default());
    }

    /// 汇总里没有请求 ID，整日只取请求数较多的一边。
    #[test]
    #[serial]
    fn rolled_up_days_come_from_one_side_only() {
        let f = Fixture::new();
        // 40 天前：cc-switch 已汇总，本库还是明细，内容相同
        rollup(&f.upstream, "claude", 3, noon(40));
        // 41 天前：本库更全
        rollup(&f.upstream, "claude", 1, noon(41));
        // 42 天前：cc-switch 更全
        rollup(&f.upstream, "claude", 9, noon(42));
        // 43 天前：另一个工具，互不影响
        rollup(&f.upstream, "codex", 4, noon(43));
        f.own(|conn| {
            for i in 0..3 {
                log(
                    conn,
                    &format!("session:40-{i}"),
                    "claude",
                    "session_log",
                    5,
                    noon(40),
                );
            }
            rollup(conn, "claude", 2, noon(41));
            rollup(conn, "claude", 5, noon(42));
            rollup(conn, "claude", 6, noon(43));
        });
        let expected = 3 + 2 + 9 + 4 + 6;
        f.import();
        assert_eq!(f.total(), expected);
        // 维护把剩余的旧明细汇总后再导入，仍不重复
        f.db.maintain(30).unwrap();
        assert_eq!(f.import(), ImportResult::default());
        assert_eq!(f.total(), expected);
    }

    /// 本应用把导入的明细汇总之后，cc-switch 的库里可能还是明细（它停用了一段时间）。
    #[test]
    #[serial]
    fn a_stale_source_does_not_return_rows_already_rolled_up() {
        let f = Fixture::new();
        for i in 0..4 {
            log(
                &f.upstream,
                &format!("session:{i}"),
                "claude",
                "session_log",
                5,
                noon(35),
            );
        }
        f.import();
        assert_eq!(f.db.maintain(30).unwrap(), 4);
        // 之后本应用独自扫描到的
        f.own(|conn| rollup(conn, "claude", 2, noon(33)));
        f.import();
        f.db.maintain(30).unwrap();
        assert_eq!(f.total(), 6);
    }

    /// 本应用只保留很短的明细：再次导入时内容相同，既不重复计数，也不把明细搬回来。
    #[test]
    #[serial]
    fn a_shorter_retention_keeps_its_rollups() {
        let f = Fixture::new();
        for i in 0..4 {
            log(
                &f.upstream,
                &format!("session:{i}"),
                "claude",
                "session_log",
                5,
                noon(5),
            );
        }
        f.import();
        assert_eq!(f.db.maintain(2).unwrap(), 4);
        assert_eq!(f.import(), ImportResult::default());
        assert_eq!(f.total(), 4);
        f.own(|conn| assert_eq!(count(conn, "SELECT COUNT(*) FROM proxy_request_logs"), 0));
    }

    /// 请求数相同而费用不同：沿用 cc-switch 当时计算的费用。
    #[test]
    #[serial]
    fn equal_days_take_the_original_cost() {
        let f = Fixture::new();
        rollup(&f.upstream, "claude", 3, noon(40));
        f.own(|conn| {
            rollup(conn, "claude", 3, noon(40));
            conn.execute("UPDATE usage_daily_rollups SET total_cost_usd = '0'", [])
                .unwrap();
        });
        assert_eq!(f.import().daily_rollups, 1);
        let summary =
            f.db.get_usage_summary(None, None, None, None, None)
                .unwrap();
        assert_eq!(
            (summary.total_requests, summary.total_cost.as_str()),
            (3, "3.000000")
        );
    }

    /// 桌面版经路由的请求在两边记在不同的应用名下，仍算同一个工具。
    #[test]
    #[serial]
    fn desktop_requests_count_as_claude_when_choosing_a_side() {
        let f = Fixture::new();
        rollup(&f.upstream, "claude-desktop", 5, noon(40));
        f.own(|conn| rollup(conn, "claude", 5, noon(40)));
        f.import();
        assert_eq!(f.total(), 5);
    }

    #[test]
    #[serial]
    fn the_more_advanced_cursor_wins() {
        let f = Fixture::new();
        cursor(&f.upstream, "ahead.jsonl", 20, 200);
        cursor(&f.upstream, "behind.jsonl", 10, 100);
        cursor(&f.upstream, "same.jsonl", 10, 100);
        cursor(&f.upstream, "new.jsonl", 10, 100);
        f.own(|conn| {
            cursor(conn, "ahead.jsonl", 10, 100);
            cursor(conn, "behind.jsonl", 20, 200);
            cursor(conn, "same.jsonl", 10, 100);
        });
        assert_eq!(f.import().synced_files, 2);
        f.own(|conn| {
            let offset = |file: &str| {
                count(
                    conn,
                    &format!(
                        "SELECT last_byte_offset FROM session_log_sync WHERE file_path = '{file}'"
                    ),
                )
            };
            assert_eq!(offset("ahead.jsonl"), 200);
            assert_eq!(offset("behind.jsonl"), 200);
            assert_eq!(offset("new.jsonl"), 100);
        });
    }

    /// 经路由的请求：查询时会去重的工具保留会话行，其余工具删掉 cc-switch 跳过的那些。
    #[test]
    #[serial]
    fn session_rows_skipped_by_the_source_are_removed() {
        let f = Fixture::new();
        log(&f.upstream, "uuid-1", "grokbuild", "proxy", 5, noon(1));
        log(&f.upstream, "uuid-2", "claude", "proxy", 5, noon(1));
        f.own(|conn| {
            log(conn, "grok:1", "grokbuild", "grok_session", 5, noon(1) - 5);
            // cc-switch 还没有扫描到的时刻
            log(
                conn,
                "grok:2",
                "grokbuild",
                "grok_session",
                5,
                noon(1) + 600,
            );
            log(conn, "session:1", "claude", "session_log", 5, noon(1) - 5);
        });
        f.import();
        // grok 一条路由、一条新会话；claude 的两行在查询时算作一次
        assert_eq!(f.total(), 3);
        assert_eq!(f.import(), ImportResult::default());
        assert_eq!(f.total(), 3);
    }

    #[test]
    #[serial]
    fn own_price_changes_survive_the_import() {
        let f = Fixture::new();
        f.upstream
            .execute_batch(
                "INSERT INTO model_pricing VALUES
                    ('mine', 'Upstream', '1', '1', '0', '0'),
                    ('other', 'Other', '3', '3', '0', '0');",
            )
            .unwrap();
        std::fs::write(
            f.source.with_file_name("model-pricing.json"),
            r#"{"version":1,"modelsDevSync":{"source":"modelinfo.dev","autoSyncEnabled":false},
                "models":[{"modelId":"other","displayName":"Other","inputCostPerMillion":"4",
                    "outputCostPerMillion":"4","cacheReadCostPerMillion":"0",
                    "cacheCreationCostPerMillion":"0"}],
                "deletedModelIds":["claude-opus-5"]}"#,
        )
        .unwrap();
        crate::services::model_pricing::update_model_pricing(
            &f.db,
            crate::services::model_pricing::ModelPricingInfo {
                model_id: "mine".into(),
                display_name: "Mine".into(),
                input_cost_per_million: "9".into(),
                output_cost_per_million: "9".into(),
                cache_read_cost_per_million: "0".into(),
                cache_creation_cost_per_million: "0".into(),
            },
        )
        .unwrap();
        f.import();
        f.own(|conn| {
            let price = |model: &str| -> Option<String> {
                use rusqlite::OptionalExtension;
                conn.query_row(
                    "SELECT input_cost_per_million FROM model_pricing WHERE model_id = ?1",
                    [model],
                    |row| row.get(0),
                )
                .optional()
                .unwrap()
            };
            assert_eq!(price("mine").as_deref(), Some("9"));
            assert_eq!(price("other").as_deref(), Some("4"));
            assert_eq!(price("claude-opus-5"), None);
        });
        let state = crate::services::model_pricing::get_models_dev_sync_state(&f.db).unwrap();
        assert!(!state.config.auto_sync_enabled);
    }

    /// 旧版本的库：汇总表没有 request_model 等列，也没有扫描进度的字节偏移。
    #[test]
    #[serial]
    fn an_old_schema_is_upgraded_in_the_staging_copy() {
        let f = Fixture::new();
        let old = f.source.with_file_name("old.db");
        let conn = Connection::open(&old).unwrap();
        conn.execute_batch(
            "CREATE TABLE proxy_request_logs (
                request_id TEXT PRIMARY KEY, provider_id TEXT NOT NULL, app_type TEXT NOT NULL,
                model TEXT NOT NULL, request_model TEXT,
                input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
                cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                input_cost_usd TEXT NOT NULL DEFAULT '0', output_cost_usd TEXT NOT NULL DEFAULT '0',
                cache_read_cost_usd TEXT NOT NULL DEFAULT '0',
                cache_creation_cost_usd TEXT NOT NULL DEFAULT '0',
                total_cost_usd TEXT NOT NULL DEFAULT '0', latency_ms INTEGER NOT NULL,
                first_token_ms INTEGER, duration_ms INTEGER, status_code INTEGER NOT NULL,
                error_message TEXT, session_id TEXT, provider_type TEXT,
                is_streaming INTEGER NOT NULL DEFAULT 0,
                cost_multiplier TEXT NOT NULL DEFAULT '1.0', created_at INTEGER NOT NULL,
                data_source TEXT NOT NULL DEFAULT 'proxy');
             CREATE TABLE usage_daily_rollups (
                date TEXT NOT NULL, app_type TEXT NOT NULL, provider_id TEXT NOT NULL,
                model TEXT NOT NULL, request_count INTEGER NOT NULL DEFAULT 0,
                success_count INTEGER NOT NULL DEFAULT 0, input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                total_cost_usd TEXT NOT NULL DEFAULT '0', avg_latency_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (date, app_type, provider_id, model));
             CREATE TABLE session_log_sync (
                file_path TEXT PRIMARY KEY, last_modified INTEGER NOT NULL,
                last_line_offset INTEGER NOT NULL DEFAULT 0, last_synced_at INTEGER NOT NULL);
             INSERT INTO session_log_sync VALUES ('a.jsonl', 5, 3, 1);
             PRAGMA user_version = 10;",
        )
        .unwrap();
        log(&conn, "session:a", "claude", "session_log", 5, noon(1));
        rollup(&conn, "claude", 7, noon(60));
        drop(conn);
        let result = import_cc_switch(&f.db, &f.own_path, &old).unwrap();
        assert_eq!((result.requests, result.daily_rollups), (1, 1));
        assert_eq!(result.synced_files, 1);
        assert_eq!(f.total(), 8);
    }

    #[test]
    #[serial]
    fn unsuitable_files_are_refused_and_change_nothing() {
        let f = Fixture::new();
        log(
            &f.upstream,
            "session:a",
            "claude",
            "session_log",
            5,
            noon(1),
        );
        Database::set_user_version(&f.upstream, SCHEMA_VERSION + 1).unwrap();
        let import = |path: &Path| import_cc_switch(&f.db, &f.own_path, path);
        assert!(import(&f.source).unwrap_err().to_string().contains("更新"));
        assert!(import(&f.own_path)
            .unwrap_err()
            .to_string()
            .contains("自己"));
        assert!(import(&f.source.with_file_name("missing.db")).is_err());
        let text = f.source.with_file_name("notes.txt");
        std::fs::write(&text, "not a database").unwrap();
        assert!(import(&text).is_err());
        let other = f.source.with_file_name("other.db");
        Connection::open(&other)
            .unwrap()
            .execute_batch("CREATE TABLE t (a)")
            .unwrap();
        assert!(import(&other)
            .unwrap_err()
            .to_string()
            .contains("CC Switch"));
        assert_eq!(f.total(), 0);
        // 失败之后写连接仍可用
        Database::set_user_version(&f.upstream, SCHEMA_VERSION).unwrap();
        assert_eq!(f.import().requests, 1);
    }

    /// 导入之后扫描：从 cc-switch 的进度继续，已导入的部分不再读取。
    #[test]
    #[serial]
    fn a_later_scan_continues_from_the_imported_cursor() {
        let f = Fixture::new();
        // 逐段拼接，与扫描得出的路径写法一致；Windows 上斜杠的方向须相同
        let project = f._home.path().join(".claude").join("projects").join("p");
        std::fs::create_dir_all(&project).unwrap();
        let file = project.join("s.jsonl");
        let line = |id: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"id":"{id}","model":"claude-opus-4-6","usage":{{"input_tokens":3,"output_tokens":9}},"stop_reason":"end_turn"}},"timestamp":"2026-04-05T12:00:00Z","sessionId":"s"}}
"#
            )
        };
        std::fs::write(&file, line("old")).unwrap();
        let size = std::fs::metadata(&file).unwrap().len() as i64;
        // cc-switch 已读到这里，并把明细汇总删除，只剩进度能说明它已经计过
        cursor(&f.upstream, &file.to_string_lossy(), 1, size);
        rollup(&f.upstream, "claude", 1, 1_775_390_400);
        f.import();
        std::fs::write(&file, line("old") + &line("new")).unwrap();
        let _guard = crate::services::session_usage::session_sync_lock();
        let result = crate::services::session_usage::sync_all_unlocked(&f.db);
        assert_eq!(result.imported, 1);
        assert_eq!(f.total(), 2);
    }
}
