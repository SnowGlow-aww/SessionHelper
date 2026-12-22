//! 移植自 cc-switch（MIT）的 src-tauri/src/database/schema.rs，只保留用量统计用到的部分。

#[cfg(test)]
use super::lock_conn;
use super::{Database, SCHEMA_VERSION};
use crate::error::{tr, AppError};
use rusqlite::Connection;

impl Database {
    /// 创建所有数据库表
    #[cfg(test)]
    pub(crate) fn create_tables(&self) -> Result<(), AppError> {
        let conn = lock_conn!(self.conn);
        Self::create_tables_on_conn(&conn)
    }

    /// 在指定连接上创建表（供迁移和测试使用）
    pub(crate) fn create_tables_on_conn(conn: &Connection) -> Result<(), AppError> {
        Self::in_savepoint(conn, "create_tables", || {
            Self::create_tables_on_conn_unbatched(conn)
        })
    }

    /// 在 SAVEPOINT 里执行一组写入：成功 RELEASE，失败 ROLLBACK TO 再 RELEASE。
    ///
    /// 自动提交模式下每条语句单独一个事务，都要建 / 删一次日志文件并落盘；建表和
    /// 二百多条内置定价逐条提交，在 Windows 上新库要多花约 6 秒（首次启动、每个用到
    /// 数据库的测试都会碰上）。合成一个事务只落一次盘。外面已有事务时 SAVEPOINT 会嵌套。
    pub(crate) fn in_savepoint<T>(
        conn: &Connection,
        name: &str,
        f: impl FnOnce() -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        conn.execute_batch(&format!("SAVEPOINT {name};"))
            .map_err(|e| {
                AppError::Database(tr!(
                    "开启 savepoint {name} 失败: {e}",
                    "Couldn’t start savepoint {name}: {e}"
                ))
            })?;
        match f() {
            Ok(value) => {
                conn.execute_batch(&format!("RELEASE {name};"))
                    .map_err(|e| {
                        AppError::Database(tr!(
                            "提交 savepoint {name} 失败: {e}",
                            "Couldn’t commit savepoint {name}: {e}"
                        ))
                    })?;
                Ok(value)
            }
            Err(err) => {
                let _ = conn.execute_batch(&format!("ROLLBACK TO {name}; RELEASE {name};"));
                Err(err)
            }
        }
    }

    fn create_tables_on_conn_unbatched(conn: &Connection) -> Result<(), AppError> {
        // Providers 表：只有统计要显示的名称，不含上游保存在这里的地址与密钥
        conn.execute(
            "CREATE TABLE IF NOT EXISTS providers (
                id TEXT NOT NULL,
                app_type TEXT NOT NULL,
                name TEXT NOT NULL,
                PRIMARY KEY (id, app_type)
            )",
            [],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;

        // Proxy Request Logs 表
        // pricing_model = 写入时实际用于计价的模型名（pricing_model_source 解析结果），
        // 回填按它重算；NULL 表示 v11 之前的历史行，'' 表示未计价的错误行。
        conn.execute("CREATE TABLE IF NOT EXISTS proxy_request_logs (
            request_id TEXT PRIMARY KEY, provider_id TEXT NOT NULL, app_type TEXT NOT NULL, model TEXT NOT NULL,
            request_model TEXT,
            pricing_model TEXT,
            reasoning_effort TEXT,
            pricing_tier TEXT,
            input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
            cache_read_tokens INTEGER NOT NULL DEFAULT 0, cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
            input_token_semantics INTEGER NOT NULL DEFAULT 0,
            input_cost_usd TEXT NOT NULL DEFAULT '0', output_cost_usd TEXT NOT NULL DEFAULT '0',
            cache_read_cost_usd TEXT NOT NULL DEFAULT '0', cache_creation_cost_usd TEXT NOT NULL DEFAULT '0',
            total_cost_usd TEXT NOT NULL DEFAULT '0', latency_ms INTEGER NOT NULL, first_token_ms INTEGER,
            duration_ms INTEGER, status_code INTEGER NOT NULL, error_message TEXT, session_id TEXT,
            provider_type TEXT, is_streaming INTEGER NOT NULL DEFAULT 0,
            cost_multiplier TEXT NOT NULL DEFAULT '1.0', created_at INTEGER NOT NULL,
            data_source TEXT NOT NULL DEFAULT 'proxy'
        )", []).map_err(|e| AppError::Database(e.to_string()))?;

        conn.execute("CREATE INDEX IF NOT EXISTS idx_request_logs_provider ON proxy_request_logs(provider_id, app_type)", [])
            .map_err(|e| AppError::Database(e.to_string()))?;
        conn.execute("CREATE INDEX IF NOT EXISTS idx_request_logs_created_at ON proxy_request_logs(created_at)", [])
            .map_err(|e| AppError::Database(e.to_string()))?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_request_logs_model ON proxy_request_logs(model)",
            [],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_request_logs_session ON proxy_request_logs(session_id)",
            [],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_request_logs_status ON proxy_request_logs(status_code)",
            [],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;
        Self::create_request_logs_usage_indexes_if_supported(conn)?;

        // Model Pricing 表
        conn.execute(
            "CREATE TABLE IF NOT EXISTS model_pricing (
            model_id TEXT PRIMARY KEY, display_name TEXT NOT NULL,
            input_cost_per_million TEXT NOT NULL, output_cost_per_million TEXT NOT NULL,
            cache_read_cost_per_million TEXT NOT NULL DEFAULT '0',
            cache_creation_cost_per_million TEXT NOT NULL DEFAULT '0'
        )",
            [],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;

        // Usage Daily Rollups 表 (日聚合统计)
        // request_model 保留路由接管的「客户端别名 → 真实模型」映射维度，
        // pricing_model 保留写入时的计价基准（request 计价模式下与 model 分叉），
        // 否则明细被 prune 后接管计费不可审计；历史行迁移时填 ''（未知）。
        conn.execute(
            "CREATE TABLE IF NOT EXISTS usage_daily_rollups (
                date TEXT NOT NULL,
                app_type TEXT NOT NULL,
                provider_id TEXT NOT NULL,
                model TEXT NOT NULL,
                request_model TEXT NOT NULL DEFAULT '',
                pricing_model TEXT NOT NULL DEFAULT '',
                request_count INTEGER NOT NULL DEFAULT 0,
                success_count INTEGER NOT NULL DEFAULT 0,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                input_token_semantics INTEGER NOT NULL DEFAULT 0,
                total_cost_usd TEXT NOT NULL DEFAULT '0',
                avg_latency_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (date, app_type, provider_id, model, request_model, pricing_model)
            )",
            [],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;

        // Session Log Sync 表 (会话日志同步状态)
        //
        // last_byte_offset：Claude 路径的字节游标（seek 增量读）；NULL 表示
        // 尚无字节游标（旧行号游标或非 Claude 路径行），此时回退全量读。
        // last_tail_fingerprint：游标边界前尾部字节的指纹，用于识别文件被
        // 外部重写（同尺寸/更大的替换无法靠 size 检测）；NULL 表示无指纹
        // 可校验，按纯追加处理。
        conn.execute(
            "CREATE TABLE IF NOT EXISTS session_log_sync (
                file_path TEXT PRIMARY KEY,
                last_modified INTEGER NOT NULL,
                last_line_offset INTEGER NOT NULL DEFAULT 0,
                last_synced_at INTEGER NOT NULL,
                last_byte_offset INTEGER,
                last_tail_fingerprint INTEGER,
                parser_state TEXT,
                reasoning_effort_synced INTEGER NOT NULL DEFAULT 0
            )",
            [],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;

        // 修复跑过未发布开发版 v24 的库：parser_state 随 v24 定稿，不单独 bump 版本
        Self::add_column_if_missing(conn, "session_log_sync", "parser_state", "TEXT")?;

        // 思考强度的两列不 bump 版本：每次打开库时幂等补列，已发布的库也走这里。
        // 新增列都可空或有默认值，旧版应用打开补过列的库不受影响。
        Self::add_column_if_missing(conn, "proxy_request_logs", "reasoning_effort", "TEXT")?;
        // Codex 的 Fast / 长上下文加价标签，同样只补可空列
        Self::add_column_if_missing(conn, "proxy_request_logs", "pricing_tier", "TEXT")?;
        Self::add_column_if_missing(
            conn,
            "session_log_sync",
            "reasoning_effort_synced",
            "INTEGER NOT NULL DEFAULT 0",
        )?;

        // Session detail rows are pruned after rollup, so request IDs needed
        // for fork/rewrite deduplication live in a compact durable ledger.
        conn.execute(
            "CREATE TABLE IF NOT EXISTS session_usage_dedup (
                data_source TEXT NOT NULL,
                request_id TEXT NOT NULL,
                semantic_id TEXT NOT NULL,
                has_entry_id INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (data_source, request_id)
            )",
            [],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_session_usage_dedup_semantic
             ON session_usage_dedup(data_source, semantic_id, has_entry_id)",
            [],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(())
    }

    /// 在指定连接上应用 Schema 迁移。
    ///
    /// 版本号与 cc-switch 相同，只保留改动用量表的步骤（其余版本直接跳过）：既升级本应用
    /// 自己的数据库，也用来升级从旧版 cc-switch 导入的那几张表。
    pub(crate) fn apply_schema_migrations_on_conn(conn: &Connection) -> Result<(), AppError> {
        let version = Self::get_user_version(conn)?;
        if version > SCHEMA_VERSION {
            return Err(AppError::Database(tr!(
                "数据库版本过新（{version}），当前应用仅支持 {SCHEMA_VERSION}，请升级应用后再尝试。", "The database is from a newer version ({version}); this app supports up to {SCHEMA_VERSION}. Update the app and try again."
            )));
        }
        Self::in_savepoint(conn, "schema_migration", || {
            for step in version..SCHEMA_VERSION {
                match step {
                    4 => Self::migrate_v4_to_v5(conn)?,
                    5 => Self::migrate_v5_to_v6(conn)?,
                    7 => Self::migrate_v7_to_v8(conn)?,
                    8 => Self::migrate_v8_to_v9(conn)?,
                    10 => Self::migrate_v10_to_v11(conn)?,
                    12 => Self::migrate_v12_to_v13(conn)?,
                    15 => Self::migrate_v15_to_v16(conn)?,
                    16 => Self::migrate_v16_to_v17(conn)?,
                    17 => Self::migrate_v17_to_v18(conn)?,
                    23 => Self::migrate_v23_to_v24(conn)?,
                    _ => {}
                }
            }
            Self::set_user_version(conn, SCHEMA_VERSION)
        })
    }

    /// v4 -> v5 迁移：新增请求模型字段
    fn migrate_v4_to_v5(conn: &Connection) -> Result<(), AppError> {
        if Self::table_exists(conn, "proxy_request_logs")? {
            Self::add_column_if_missing(conn, "proxy_request_logs", "request_model", "TEXT")?;
        }

        log::info!("v4 -> v5 迁移完成：已添加请求模型字段");
        Ok(())
    }

    /// v5 -> v6 迁移：添加使用量日聚合表
    fn migrate_v5_to_v6(conn: &Connection) -> Result<(), AppError> {
        // 添加使用量日聚合表
        conn.execute(
            "CREATE TABLE IF NOT EXISTS usage_daily_rollups (
                date TEXT NOT NULL,
                app_type TEXT NOT NULL,
                provider_id TEXT NOT NULL,
                model TEXT NOT NULL,
                request_count INTEGER NOT NULL DEFAULT 0,
                success_count INTEGER NOT NULL DEFAULT 0,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                total_cost_usd TEXT NOT NULL DEFAULT '0',
                avg_latency_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (date, app_type, provider_id, model)
            )",
            [],
        )
        .map_err(|e| {
            AppError::Database(tr!(
                "创建 usage_daily_rollups 表失败: {e}",
                "Couldn’t create table usage_daily_rollups: {e}"
            ))
        })?;
        Ok(())
    }

    /// v7 -> v8: 会话日志使用追踪（无代理模式统计支持）
    fn migrate_v7_to_v8(conn: &Connection) -> Result<(), AppError> {
        // 1. 为 proxy_request_logs 添加 data_source 列，区分数据来源
        if Self::table_exists(conn, "proxy_request_logs")? {
            Self::add_column_if_missing(
                conn,
                "proxy_request_logs",
                "data_source",
                "TEXT NOT NULL DEFAULT 'proxy'",
            )?;
            Self::create_request_logs_usage_indexes_if_supported(conn)?;
        }

        // 2. 创建会话日志同步状态表
        conn.execute(
            "CREATE TABLE IF NOT EXISTS session_log_sync (
                file_path TEXT PRIMARY KEY,
                last_modified INTEGER NOT NULL,
                last_line_offset INTEGER NOT NULL DEFAULT 0,
                last_synced_at INTEGER NOT NULL
            )",
            [],
        )
        .map_err(|e| {
            AppError::Database(tr!(
                "创建 session_log_sync 表失败: {e}",
                "Couldn’t create table session_log_sync: {e}"
            ))
        })?;

        // 3. 修正国产模型定价：之前误将 CNY 值存为 USD 字段，统一转换为 USD
        if Self::table_exists(conn, "model_pricing")? {
            let pricing_fixes: &[(&str, &str, &str, &str, &str)] = &[
                ("deepseek-v3.2", "0.28", "0.42", "0.028", "0"),
                ("deepseek-v3.1", "0.55", "1.67", "0.055", "0"),
                ("deepseek-v3", "0.28", "1.11", "0.028", "0"),
                ("doubao-seed-code", "0.17", "1.11", "0.02", "0"),
                ("kimi-k2-thinking", "0.55", "2.20", "0.10", "0"),
                ("kimi-k2-0905", "0.55", "2.20", "0.10", "0"),
                ("kimi-k2-turbo", "1.11", "8.06", "0.14", "0"),
                ("minimax-m2.1", "0.27", "0.95", "0.03", "0"),
                ("minimax-m2.1-lightning", "0.27", "2.33", "0.03", "0"),
                ("minimax-m2", "0.27", "0.95", "0.03", "0"),
                ("glm-4.7", "0.39", "1.75", "0.04", "0"),
                ("glm-4.6", "0.28", "1.11", "0.03", "0"),
                ("mimo-v2-flash", "0.09", "0.29", "0.009", "0"),
            ];
            for (model_id, input, output, cache_read, cache_creation) in pricing_fixes {
                conn.execute(
                    "UPDATE model_pricing SET
                        input_cost_per_million = ?2,
                        output_cost_per_million = ?3,
                        cache_read_cost_per_million = ?4,
                        cache_creation_cost_per_million = ?5
                     WHERE model_id = ?1",
                    rusqlite::params![model_id, input, output, cache_read, cache_creation],
                )
                .map_err(|e| {
                    AppError::Database(tr!(
                        "更新模型 {model_id} 定价失败: {e}",
                        "Couldn’t update the price for {model_id}: {e}"
                    ))
                })?;
            }
        }

        log::info!("v7 -> v8 迁移完成：data_source 列、session_log_sync 表、修正 13 个模型定价");
        Ok(())
    }

    /// v8 → v9: 全面补充模型定价（清空 + 重新 seed）
    fn migrate_v8_to_v9(conn: &Connection) -> Result<(), AppError> {
        conn.execute(
            "CREATE TABLE IF NOT EXISTS model_pricing (
                model_id TEXT PRIMARY KEY, display_name TEXT NOT NULL,
                input_cost_per_million TEXT NOT NULL, output_cost_per_million TEXT NOT NULL,
                cache_read_cost_per_million TEXT NOT NULL DEFAULT '0',
                cache_creation_cost_per_million TEXT NOT NULL DEFAULT '0'
            )",
            [],
        )
        .map_err(|e| {
            AppError::Database(tr!(
                "创建 model_pricing 表失败: {e}",
                "Couldn’t create table model_pricing: {e}"
            ))
        })?;
        conn.execute("DELETE FROM model_pricing", []).map_err(|e| {
            AppError::Database(tr!(
                "清空模型定价失败: {e}",
                "Couldn’t clear model prices: {e}"
            ))
        })?;
        Self::seed_model_pricing(conn)?;
        log::info!("v8 -> v9 迁移完成：已刷新全部模型定价数据");
        Ok(())
    }

    /// v10 -> v11：usage_daily_rollups 增加 request_model 维度（进入主键），
    /// proxy_request_logs 增加 pricing_model 列（写入时的计价基准，回填依据）。
    ///
    /// 路由接管下 model（真实上游模型）≠ request_model（客户端别名），
    /// 旧 rollup 只按 model 聚合，明细 prune 后映射关系永久丢失、计费不可审计。
    /// SQLite 改主键必须重建表；历史行的 request_model 已不可知，填 ''。
    fn migrate_v10_to_v11(conn: &Connection) -> Result<(), AppError> {
        // proxy_request_logs.pricing_model：NULL = v11 前的历史行（回填走
        // model → 占位符回退 request_model 的旧逻辑），'' = 未计价的错误行
        if Self::table_exists(conn, "proxy_request_logs")? {
            Self::add_column_if_missing(conn, "proxy_request_logs", "pricing_model", "TEXT")?;
        }

        if !Self::table_exists(conn, "usage_daily_rollups")? {
            log::info!("v10 -> v11：usage_daily_rollups 不存在，跳过重建");
            return Ok(());
        }

        conn.execute_batch(
            "ALTER TABLE usage_daily_rollups RENAME TO usage_daily_rollups_v10;
             CREATE TABLE usage_daily_rollups (
                 date TEXT NOT NULL,
                 app_type TEXT NOT NULL,
                 provider_id TEXT NOT NULL,
                 model TEXT NOT NULL,
                 request_model TEXT NOT NULL DEFAULT '',
                 pricing_model TEXT NOT NULL DEFAULT '',
                 request_count INTEGER NOT NULL DEFAULT 0,
                 success_count INTEGER NOT NULL DEFAULT 0,
                 input_tokens INTEGER NOT NULL DEFAULT 0,
                 output_tokens INTEGER NOT NULL DEFAULT 0,
                 cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                 cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                 total_cost_usd TEXT NOT NULL DEFAULT '0',
                 avg_latency_ms INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (date, app_type, provider_id, model, request_model, pricing_model)
             );
             INSERT INTO usage_daily_rollups
                 (date, app_type, provider_id, model, request_model, pricing_model,
                  request_count, success_count, input_tokens, output_tokens,
                  cache_read_tokens, cache_creation_tokens, total_cost_usd, avg_latency_ms)
             SELECT date, app_type, provider_id, model, '', '',
                  request_count, success_count, input_tokens, output_tokens,
                  cache_read_tokens, cache_creation_tokens, total_cost_usd, avg_latency_ms
             FROM usage_daily_rollups_v10;
             DROP TABLE usage_daily_rollups_v10;",
        )
        .map_err(|e| {
            AppError::Database(tr!(
                "v10 -> v11 重建 usage_daily_rollups 失败: {e}",
                "v10 -> v11: couldn’t rebuild usage_daily_rollups: {e}"
            ))
        })?;

        log::info!(
            "v10 -> v11 迁移完成：usage_daily_rollups 已保留 request_model/pricing_model 维度"
        );
        Ok(())
    }

    /// v12 -> v13：记录 input_tokens 是否包含缓存写入。
    ///
    /// 默认 0 表示旧版/未知语义；旧 Codex 行只包含 cache read，不包含
    /// cache creation。新代理行会显式写入 1(total-inclusive) 或 2(fresh)。
    fn migrate_v12_to_v13(conn: &Connection) -> Result<(), AppError> {
        if Self::table_exists(conn, "proxy_request_logs")? {
            Self::add_column_if_missing(
                conn,
                "proxy_request_logs",
                "input_token_semantics",
                "INTEGER NOT NULL DEFAULT 0",
            )?;
        }
        if Self::table_exists(conn, "usage_daily_rollups")? {
            Self::add_column_if_missing(
                conn,
                "usage_daily_rollups",
                "input_token_semantics",
                "INTEGER NOT NULL DEFAULT 0",
            )?;
        }
        Ok(())
    }

    /// v15 -> v16: remove Codex session rows and cursors so startup sync can
    /// rebuild them with fork-history alignment. Must stay connection-level:
    /// schema migration already owns the Database connection mutex.
    fn migrate_v15_to_v16(conn: &Connection) -> Result<(), AppError> {
        let codex_dir = crate::codex_config::get_codex_config_dir();
        crate::services::session_usage_codex::reset_codex_usage_on_conn(conn, &codex_dir)
    }

    /// v16 -> v17: preserve session request identities after detail rollup.
    fn migrate_v16_to_v17(conn: &Connection) -> Result<(), AppError> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS session_usage_dedup (
                data_source TEXT NOT NULL,
                request_id TEXT NOT NULL,
                semantic_id TEXT NOT NULL,
                has_entry_id INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (data_source, request_id)
             );
             CREATE INDEX IF NOT EXISTS idx_session_usage_dedup_semantic
             ON session_usage_dedup(data_source, semantic_id, has_entry_id);",
        )
        .map_err(|error| {
            AppError::Database(tr!(
                "创建会话用量去重账本失败: {error}",
                "Couldn’t create the session usage deduplication ledger: {error}"
            ))
        })
    }

    /// v17 -> v18: Claude 会话日志的字节游标列与尾部指纹列。
    ///
    /// 独立成版而非搭 v17 车：v17 已在开发库上执行过（迁移不会重跑，
    /// `CREATE TABLE IF NOT EXISTS` 也不补列），追加进 v17 会让这些库
    /// 永远缺列。存量行保持 NULL，首轮扫描按旧行号游标转换为字节位置
    /// 后继续增量；之后写入字节偏移走 seek 增量，并记录游标边界前的
    /// 尾部指纹用于识别外部重写（截断由 size 检测，同尺寸/更大的替换
    /// 只有指纹能发现）。
    fn migrate_v17_to_v18(conn: &Connection) -> Result<(), AppError> {
        // 缺表的库（异常/测试夹具）跳过：create_tables 会以含列的新 DDL 建表。
        if Self::table_exists(conn, "session_log_sync")? {
            Self::add_column_if_missing(conn, "session_log_sync", "last_byte_offset", "INTEGER")?;
            Self::add_column_if_missing(
                conn,
                "session_log_sync",
                "last_tail_fingerprint",
                "INTEGER",
            )?;
        }
        Ok(())
    }

    /// v23 -> v24：DSH 用量导入游标处未完成请求的解析上下文
    fn migrate_v23_to_v24(conn: &Connection) -> Result<(), AppError> {
        if Self::table_exists(conn, "session_log_sync")? {
            Self::add_column_if_missing(conn, "session_log_sync", "parser_state", "TEXT")?;
        }
        Ok(())
    }

    pub(crate) fn get_user_version(conn: &Connection) -> Result<i32, AppError> {
        conn.query_row("PRAGMA user_version;", [], |row| row.get(0))
            .map_err(|e| {
                AppError::Database(tr!(
                    "读取 user_version 失败: {e}",
                    "Couldn’t read user_version: {e}"
                ))
            })
    }

    pub(crate) fn set_user_version(conn: &Connection, version: i32) -> Result<(), AppError> {
        if version < 0 {
            return Err(AppError::Database(tr!(
                "user_version 不能为负数",
                "user_version can’t be negative"
            )));
        }
        let sql = format!("PRAGMA user_version = {version};");
        conn.execute(&sql, []).map_err(|e| {
            AppError::Database(tr!(
                "写入 user_version 失败: {e}",
                "Couldn’t write user_version: {e}"
            ))
        })?;
        Ok(())
    }

    fn create_request_logs_usage_indexes_if_supported(conn: &Connection) -> Result<(), AppError> {
        if !Self::table_exists(conn, "proxy_request_logs")? {
            return Ok(());
        }

        let has_app_type = Self::has_column(conn, "proxy_request_logs", "app_type")?;
        let has_created_at = Self::has_column(conn, "proxy_request_logs", "created_at")?;
        if has_app_type && has_created_at {
            conn.execute(
                "CREATE INDEX IF NOT EXISTS idx_request_logs_app_created_at
                 ON proxy_request_logs(app_type, created_at DESC)",
                [],
            )
            .map_err(|e| {
                AppError::Database(tr!(
                    "创建使用量应用时间索引失败: {e}",
                    "Couldn’t create the usage app and time index: {e}"
                ))
            })?;
        }

        let required_columns = [
            "app_type",
            "data_source",
            "input_tokens",
            "output_tokens",
            "cache_read_tokens",
            "created_at",
            "cache_creation_tokens",
        ];
        for column in required_columns {
            if !Self::has_column(conn, "proxy_request_logs", column)? {
                return Ok(());
            }
        }

        conn.execute("DROP INDEX IF EXISTS idx_request_logs_dedup_lookup", [])
            .map_err(|e| {
                AppError::Database(tr!(
                    "删除旧使用量去重索引失败: {e}",
                    "Couldn’t delete the old usage deduplication index: {e}"
                ))
            })?;

        // 查询层为了兼容历史 NULL data_source 行，会使用
        // COALESCE(data_source, 'proxy')。普通 data_source 索引无法匹配该表达式，
        // 会让跨源去重子查询退化成大量扫描；表达式索引让 SQLite 能按同一表达式查找。
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_request_logs_dedup_lookup_expr
             ON proxy_request_logs(app_type, COALESCE(data_source, 'proxy'), input_tokens,
                                   output_tokens, cache_read_tokens, created_at,
                                   cache_creation_tokens)",
            [],
        )
        .map_err(|e| {
            AppError::Database(tr!(
                "创建使用量去重表达式索引失败: {e}",
                "Couldn’t create the usage deduplication index: {e}"
            ))
        })?;
        Ok(())
    }

    fn validate_identifier(s: &str, kind: &str) -> Result<(), AppError> {
        if s.is_empty() {
            return Err(AppError::Database(tr!(
                "{kind} 不能为空",
                "The {kind} can’t be empty"
            )));
        }
        if !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(AppError::Database(tr!(
                "非法{kind}: {s}，仅允许字母、数字和下划线",
                "Invalid {kind}: {s}. Only letters, digits, and underscores are allowed"
            )));
        }
        Ok(())
    }

    pub(crate) fn table_exists(conn: &Connection, table: &str) -> Result<bool, AppError> {
        Self::validate_identifier(table, &tr!("表名", "table name"))?;

        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table'")
            .map_err(|e| {
                AppError::Database(tr!("读取表名失败: {e}", "Couldn’t read table names: {e}"))
            })?;
        let mut rows = stmt.query([]).map_err(|e| {
            AppError::Database(tr!("查询表名失败: {e}", "Couldn’t query table names: {e}"))
        })?;
        while let Some(row) = rows.next().map_err(|e| AppError::Database(e.to_string()))? {
            let name: String = row.get(0).map_err(|e| {
                AppError::Database(tr!("解析表名失败: {e}", "Couldn’t parse a table name: {e}"))
            })?;
            if name.eq_ignore_ascii_case(table) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn has_column(
        conn: &Connection,
        table: &str,
        column: &str,
    ) -> Result<bool, AppError> {
        Self::validate_identifier(table, &tr!("表名", "table name"))?;
        Self::validate_identifier(column, &tr!("列名", "column name"))?;

        let sql = format!("PRAGMA table_info(\"{table}\");");
        let mut stmt = conn.prepare(&sql).map_err(|e| {
            AppError::Database(tr!(
                "读取表结构失败: {e}",
                "Couldn’t read the table structure: {e}"
            ))
        })?;
        let mut rows = stmt.query([]).map_err(|e| {
            AppError::Database(tr!(
                "查询表结构失败: {e}",
                "Couldn’t query the table structure: {e}"
            ))
        })?;
        while let Some(row) = rows.next().map_err(|e| AppError::Database(e.to_string()))? {
            let name: String = row.get(1).map_err(|e| {
                AppError::Database(tr!("读取列名失败: {e}", "Couldn’t read a column name: {e}"))
            })?;
            if name.eq_ignore_ascii_case(column) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn add_column_if_missing(
        conn: &Connection,
        table: &str,
        column: &str,
        definition: &str,
    ) -> Result<bool, AppError> {
        Self::validate_identifier(table, &tr!("表名", "table name"))?;
        Self::validate_identifier(column, &tr!("列名", "column name"))?;

        if !Self::table_exists(conn, table)? {
            return Err(AppError::Database(tr!(
                "表 {table} 不存在，无法添加列 {column}",
                "Table {table} doesn’t exist, so column {column} can’t be added"
            )));
        }
        if Self::has_column(conn, table, column)? {
            return Ok(false);
        }

        let sql = format!("ALTER TABLE \"{table}\" ADD COLUMN \"{column}\" {definition};");
        conn.execute(&sql, []).map_err(|e| {
            AppError::Database(tr!(
                "为表 {table} 添加列 {column} 失败: {e}",
                "Couldn’t add column {column} to table {table}: {e}"
            ))
        })?;
        log::info!("已为表 {table} 添加缺失列 {column}");
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_v23_to_v24_preserves_existing_session_cursors() -> Result<(), AppError> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE session_log_sync (
                file_path TEXT PRIMARY KEY, last_modified INTEGER NOT NULL,
                last_line_offset INTEGER NOT NULL DEFAULT 0, last_synced_at INTEGER NOT NULL,
                last_byte_offset INTEGER, last_tail_fingerprint INTEGER
             );
             INSERT INTO session_log_sync VALUES ('dsh:test', 11, 123, 12, 123, NULL);",
        )?;
        Database::set_user_version(&conn, 23)?;
        Database::apply_schema_migrations_on_conn(&conn)?;
        Database::apply_schema_migrations_on_conn(&conn)?;
        assert_eq!(Database::get_user_version(&conn)?, SCHEMA_VERSION);
        let row: (i64, i64, Option<String>) = conn.query_row(
            "SELECT last_modified, last_byte_offset, parser_state FROM session_log_sync",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        assert_eq!(row, (11, 123, None));
        Ok(())
    }

    #[test]
    fn create_tables_patches_parser_state_into_unreleased_v24_dev_databases() -> Result<(), AppError>
    {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE session_log_sync (
                file_path TEXT PRIMARY KEY, last_modified INTEGER NOT NULL,
                last_line_offset INTEGER NOT NULL DEFAULT 0, last_synced_at INTEGER NOT NULL,
                last_byte_offset INTEGER, last_tail_fingerprint INTEGER
             );",
        )?;
        Database::set_user_version(&conn, 24)?;
        Database::create_tables_on_conn(&conn)?;
        Database::apply_schema_migrations_on_conn(&conn)?;
        assert!(Database::has_column(
            &conn,
            "session_log_sync",
            "parser_state"
        )?);
        Ok(())
    }

    #[test]
    fn migrate_v12_to_v13_adds_input_token_semantics_columns() -> Result<(), AppError> {
        let conn = Connection::open_in_memory()?;
        conn.execute(
            "CREATE TABLE proxy_request_logs (request_id TEXT PRIMARY KEY)",
            [],
        )?;
        conn.execute(
            "CREATE TABLE usage_daily_rollups (date TEXT PRIMARY KEY)",
            [],
        )?;
        Database::set_user_version(&conn, 12)?;

        Database::apply_schema_migrations_on_conn(&conn)?;

        assert_eq!(Database::get_user_version(&conn)?, SCHEMA_VERSION);
        assert!(Database::has_column(
            &conn,
            "proxy_request_logs",
            "input_token_semantics"
        )?);
        assert!(Database::has_column(
            &conn,
            "usage_daily_rollups",
            "input_token_semantics"
        )?);
        let log_default: i64 = conn.query_row(
            "SELECT dflt_value = '0' FROM pragma_table_info('proxy_request_logs')
             WHERE name = 'input_token_semantics'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(log_default, 1);

        Ok(())
    }

    #[test]
    fn create_tables_adds_reasoning_columns_to_released_databases() -> Result<(), AppError> {
        let conn = Connection::open_in_memory()?;
        Database::create_tables_on_conn(&conn)?;
        conn.execute_batch(
            "ALTER TABLE proxy_request_logs DROP COLUMN reasoning_effort;
             ALTER TABLE session_log_sync DROP COLUMN reasoning_effort_synced;
             INSERT INTO proxy_request_logs (
                request_id, provider_id, app_type, model, input_tokens, total_cost_usd,
                latency_ms, status_code, created_at
             ) VALUES ('existing', 'p', 'codex', 'gpt-5', 123, '0.25', 1, 200, 1);
             INSERT INTO session_log_sync (
                file_path, last_modified, last_line_offset, last_synced_at, last_byte_offset,
                last_tail_fingerprint, parser_state
             ) VALUES ('session.jsonl', 123, 7, 456, 789, 42, '[]');",
        )?;
        Database::set_user_version(&conn, crate::database::SCHEMA_VERSION)?;

        for _ in 0..2 {
            Database::create_tables_on_conn(&conn)?;
            Database::apply_schema_migrations_on_conn(&conn)?;
        }

        assert_eq!(
            Database::get_user_version(&conn)?,
            crate::database::SCHEMA_VERSION
        );
        let usage: (String, i64, String, Option<String>) = conn.query_row(
            "SELECT model, input_tokens, total_cost_usd, reasoning_effort
             FROM proxy_request_logs WHERE request_id = 'existing'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        assert_eq!(usage, ("gpt-5".to_string(), 123, "0.25".to_string(), None));
        let cursor: (i64, i64, i64, i64, i64, Option<String>, bool) = conn.query_row(
            "SELECT last_modified, last_line_offset, last_synced_at, last_byte_offset,
                    last_tail_fingerprint, parser_state, reasoning_effort_synced
             FROM session_log_sync WHERE file_path = 'session.jsonl'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )?;
        assert_eq!(
            cursor,
            (123, 7, 456, 789, 42, Some("[]".to_string()), false)
        );
        Ok(())
    }

    #[test]
    fn migrate_v15_to_v16_resets_only_codex_session_usage() -> Result<(), AppError> {
        let conn = Connection::open_in_memory()?;
        Database::create_tables_on_conn(&conn)?;
        conn.execute_batch(
            "INSERT INTO proxy_request_logs (
                request_id, provider_id, app_type, model, input_tokens,
                output_tokens, cache_read_tokens, latency_ms, status_code,
                created_at, data_source
             ) VALUES
                ('codex-row', '_codex_session', 'codex', 'gpt', 1, 1, 0, 0, 200, 1, 'codex_session'),
                ('gemini-row', '_gemini_session', 'gemini', 'gemini', 1, 1, 0, 0, 200, 1, 'gemini_session');
             INSERT INTO usage_daily_rollups (date, app_type, provider_id, model)
             VALUES
                ('2026-07-10', 'codex', '_codex_session', 'gpt'),
                ('2026-07-10', 'gemini', '_gemini_session', 'gemini');
             INSERT INTO session_log_sync
                (file_path, last_modified, last_line_offset, last_synced_at)
             VALUES
                ('/old/sessions/rollout-old-00000000-0000-4000-8000-000000000001.jsonl', 1, 1, 1),
                ('/gemini/tmp/session-123.json', 1, 1, 1);",
        )?;
        Database::set_user_version(&conn, 15)?;

        Database::apply_schema_migrations_on_conn(&conn)?;

        assert_eq!(Database::get_user_version(&conn)?, SCHEMA_VERSION);
        assert!(Database::table_exists(&conn, "session_usage_dedup")?);
        let counts: (i64, i64, i64, i64) = conn.query_row(
            "SELECT
                (SELECT COUNT(*) FROM proxy_request_logs WHERE data_source = 'codex_session'),
                (SELECT COUNT(*) FROM proxy_request_logs WHERE data_source = 'gemini_session'),
                (SELECT COUNT(*) FROM usage_daily_rollups WHERE provider_id = '_codex_session'),
                (SELECT COUNT(*) FROM session_log_sync)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        assert_eq!(counts, (0, 1, 0, 1));
        Ok(())
    }

    #[test]
    fn migrate_v16_to_v17_creates_session_usage_dedup_ledger() -> Result<(), AppError> {
        let conn = Connection::open_in_memory()?;
        Database::set_user_version(&conn, 16)?;

        Database::apply_schema_migrations_on_conn(&conn)?;

        assert_eq!(Database::get_user_version(&conn)?, SCHEMA_VERSION);
        assert!(Database::table_exists(&conn, "session_usage_dedup")?);
        conn.execute(
            "INSERT INTO session_usage_dedup
             (data_source, request_id, semantic_id, has_entry_id)
             VALUES ('pi_session', 'request', 'semantic', 1)",
            [],
        )?;
        Ok(())
    }

    #[test]
    fn migrate_v17_to_v18_adds_byte_cursor_to_existing_sync_table() -> Result<(), AppError> {
        // 真实升级路径：v17 库带旧 DDL 的 session_log_sync（无字节游标列，
        // 字节游标曾短暂搭 v17 车、已执行过 v17 的开发库正是这个形状）
        // 与存量游标行，迁移后列补上、存量行保持 NULL（首轮按行号转换）
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE session_log_sync (
                file_path TEXT PRIMARY KEY,
                last_modified INTEGER NOT NULL,
                last_line_offset INTEGER NOT NULL DEFAULT 0,
                last_synced_at INTEGER NOT NULL
             );
             INSERT INTO session_log_sync VALUES ('/tmp/a.jsonl', 5, 3, 1);",
        )?;
        Database::set_user_version(&conn, 17)?;

        Database::apply_schema_migrations_on_conn(&conn)?;

        assert!(Database::has_column(
            &conn,
            "session_log_sync",
            "last_byte_offset"
        )?);
        assert!(Database::has_column(
            &conn,
            "session_log_sync",
            "last_tail_fingerprint"
        )?);
        let (byte_offset, fingerprint): (Option<i64>, Option<i64>) = conn.query_row(
            "SELECT last_byte_offset, last_tail_fingerprint
             FROM session_log_sync WHERE file_path = '/tmp/a.jsonl'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(byte_offset, None, "存量行的字节游标必须为 NULL");
        assert_eq!(fingerprint, None, "存量行的尾部指纹必须为 NULL");
        Ok(())
    }
}
