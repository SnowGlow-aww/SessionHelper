//! 移植自 cc-switch（MIT）的 src-tauri/src/database/tests.rs，只保留用量统计用到的部分。

use super::*;
use rusqlite::Connection;
use tempfile::NamedTempFile;

#[derive(Debug)]
struct ColumnInfo {
    r#type: String,
    notnull: i64,
}

fn get_column_info(conn: &Connection, table: &str, column: &str) -> ColumnInfo {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info(\"{table}\");"))
        .expect("prepare pragma");
    let mut rows = stmt.query([]).expect("query pragma");
    while let Some(row) = rows.next().expect("read row") {
        let column_name: String = row.get(1).expect("name");
        if column_name.eq_ignore_ascii_case(column) {
            return ColumnInfo {
                r#type: row.get::<_, String>(2).expect("type"),
                notnull: row.get::<_, i64>(3).expect("notnull"),
            };
        }
    }
    panic!("column {table}.{column} not found");
}

#[test]
fn migration_v10_to_v11_rebuilds_rollups_with_request_model_dimension() {
    let conn = Connection::open_in_memory().expect("open memory db");

    // 模拟 v10 形状的 rollup 表（主键不含 request_model）+ 一行历史聚合数据，
    // 以及 v10 形状的明细表（无 pricing_model 列）
    conn.execute_batch(
        r#"
        CREATE TABLE proxy_request_logs (
            request_id TEXT PRIMARY KEY,
            model TEXT NOT NULL,
            request_model TEXT
        );
        CREATE TABLE usage_daily_rollups (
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
        );
        INSERT INTO usage_daily_rollups
            (date, app_type, provider_id, model, request_count, success_count,
             input_tokens, output_tokens, total_cost_usd, avg_latency_ms)
        VALUES ('2026-05-01', 'claude', 'p1', 'kimi-k2', 7, 7, 1000, 500, '0.07', 120);
        "#,
    )
    .expect("seed v10 rollup table");

    Database::set_user_version(&conn, 10).expect("set user_version=10");
    Database::apply_schema_migrations_on_conn(&conn).expect("apply migrations");

    // 新列存在且 NOT NULL DEFAULT ''
    let request_model = get_column_info(&conn, "usage_daily_rollups", "request_model");
    assert_eq!(request_model.r#type, "TEXT");
    assert_eq!(request_model.notnull, 1);
    let rollup_pricing_model = get_column_info(&conn, "usage_daily_rollups", "pricing_model");
    assert_eq!(rollup_pricing_model.r#type, "TEXT");
    assert_eq!(rollup_pricing_model.notnull, 1);

    // 明细表补上 pricing_model 列（可空，历史行 NULL）
    let pricing_model = get_column_info(&conn, "proxy_request_logs", "pricing_model");
    assert_eq!(pricing_model.r#type, "TEXT");
    assert_eq!(pricing_model.notnull, 0);

    // 历史行保留，request_model 填 ''（未知）
    let (rm, count, input, cost): (String, i64, i64, String) = conn
        .query_row(
            "SELECT request_model, request_count, input_tokens, total_cost_usd
             FROM usage_daily_rollups WHERE model = 'kimi-k2'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("migrated row");
    assert_eq!(rm, "");
    assert_eq!(count, 7);
    assert_eq!(input, 1000);
    assert_eq!(cost, "0.07");

    // 主键包含 request_model：同 model 不同别名可共存
    conn.execute(
        "INSERT INTO usage_daily_rollups
            (date, app_type, provider_id, model, request_model, request_count)
         VALUES ('2026-05-01', 'claude', 'p1', 'kimi-k2', 'claude-sonnet-4-6', 1)",
        [],
    )
    .expect("insert row with same model but different request_model");

    assert_eq!(
        Database::get_user_version(&conn).expect("version after migration"),
        SCHEMA_VERSION
    );
}

#[test]
fn schema_model_pricing_seeds_gpt_63_astra() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");
    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'gpt-6.3-astra'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query GPT-6.3 Astra price");
    assert_eq!(
        price,
        (
            "8".to_string(),
            "40".to_string(),
            "0.40".to_string(),
            "10".to_string()
        )
    );
}

#[test]
fn schema_model_pricing_is_seeded_on_init() {
    let db = Database::memory().expect("create memory db");

    let conn = db.conn.lock().expect("lock conn");

    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM model_pricing", [], |row| row.get(0))
        .expect("count pricing");

    assert!(
        count > 0,
        "模型定价数据应该在初始化时自动填充，实际数量: {}",
        count
    );

    // 验证包含 Claude 模型
    let claude_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM model_pricing WHERE model_id LIKE 'claude-%'",
            [],
            |row| row.get(0),
        )
        .expect("check claude");
    assert!(
        claude_count > 0,
        "应该包含 Claude 模型定价，实际数量: {}",
        claude_count
    );

    // 验证包含 GPT 模型
    let gpt_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM model_pricing WHERE model_id LIKE 'gpt-%'",
            [],
            |row| row.get(0),
        )
        .expect("check gpt");
    assert!(
        gpt_count > 0,
        "应该包含 GPT 模型定价，实际数量: {}",
        gpt_count
    );

    // 验证包含 Gemini 模型
    let gemini_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM model_pricing WHERE model_id LIKE 'gemini-%'",
            [],
            |row| row.get(0),
        )
        .expect("check gemini");
    assert!(
        gemini_count > 0,
        "应该包含 Gemini 模型定价，实际数量: {}",
        gemini_count
    );
}

#[test]
fn model_pricing_repair_restores_deepseek_v4_pro_after_retracted_cutover() {
    let db = Database::memory().expect("create memory db");

    {
        let conn = db.conn.lock().expect("lock conn");
        // v3.20.3 已发货形态：09-11 条目提前把 V4 Pro 推到了 V4.1 Flash 高峰档
        conn.execute(
            "UPDATE model_pricing
             SET input_cost_per_million = '0.3',
                 output_cost_per_million = '1.2',
                 cache_read_cost_per_million = '0.006',
                 cache_creation_cost_per_million = '0'
             WHERE model_id = 'deepseek-v4-pro'",
            [],
        )
        .expect("restore v3.20.3 DeepSeek V4 Pro price");
    }

    // 连跑两次：锁住修回后价格稳定，不会在两档之间来回改写
    for _ in 0..2 {
        db.ensure_model_pricing_seeded()
            .expect("ensure pricing seeded");
    }

    let conn = db.conn.lock().expect("lock conn");
    let price: (String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million, cache_read_cost_per_million
             FROM model_pricing WHERE model_id = 'deepseek-v4-pro'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("query DeepSeek V4 Pro price");
    assert_eq!(
        price,
        ("1.32".to_string(), "3.96".to_string(), "0.044".to_string())
    );
}

#[test]
fn model_pricing_seed_repairs_known_outdated_builtin_prices() {
    let db = Database::memory().expect("create memory db");

    {
        let conn = db.conn.lock().expect("lock conn");
        conn.execute(
            "UPDATE model_pricing
             SET input_cost_per_million = '1.68',
                 output_cost_per_million = '3.36',
                 cache_read_cost_per_million = '0.14',
                 cache_creation_cost_per_million = '0'
             WHERE model_id = 'deepseek-v4-pro'",
            [],
        )
        .expect("restore old DeepSeek price");
        conn.execute(
            "UPDATE model_pricing
             SET input_cost_per_million = '9',
                 output_cost_per_million = '9',
                 cache_read_cost_per_million = '9',
                 cache_creation_cost_per_million = '0'
             WHERE model_id = 'glm-5.1'",
            [],
        )
        .expect("set custom GLM price");
        // <v3.19 老库形态：cache_write 仍是最初 seed 的 0（07-12 条目才补成 6.25）
        conn.execute(
            "UPDATE model_pricing
             SET input_cost_per_million = '5',
                 output_cost_per_million = '30',
                 cache_read_cost_per_million = '0.50',
                 cache_creation_cost_per_million = '0'
             WHERE model_id = 'gpt-5.6-sol'",
            [],
        )
        .expect("restore pre-v3.19 GPT-5.6 Sol price");
        // 最早 seed 的 M2.5 价（bb7c83c2 时代）
        conn.execute(
            "UPDATE model_pricing
             SET input_cost_per_million = '0.12',
                 output_cost_per_million = '0.95',
                 cache_read_cost_per_million = '0.03',
                 cache_creation_cost_per_million = '0'
             WHERE model_id = 'minimax-m2.5'",
            [],
        )
        .expect("restore oldest MiniMax M2.5 price");
        // 2026-07-31 之前的 V4 Flash 形态（cache_read 尚未修正为 0.0028）
        conn.execute(
            "UPDATE model_pricing
             SET input_cost_per_million = '0.14',
                 output_cost_per_million = '0.28',
                 cache_read_cost_per_million = '0.028',
                 cache_creation_cost_per_million = '0'
             WHERE model_id = 'deepseek-v4-flash'",
            [],
        )
        .expect("restore oldest DeepSeek V4 Flash price");
    }

    db.ensure_model_pricing_seeded()
        .expect("ensure pricing seeded");

    let conn = db.conn.lock().expect("lock conn");
    let deepseek: (String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million, cache_read_cost_per_million
             FROM model_pricing WHERE model_id = 'deepseek-v4-pro'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("query DeepSeek price");
    // 从远古价 1.68/3.36/0.14 出发要连跳两级才能到位：
    //   1.68/3.36/0.14 →(2026-07 条目)→ 0.435/0.87/0.003625
    //                  →(2026-08-16 峰谷调价条目)→ 1.32/3.96/0.044
    // 这同时锁住了 repair 条目的顺序：新条目必须排在旧条目之后，
    // 否则老库会停在中间价位，本断言即会失败。v3.20.3 错价的修回另见
    // model_pricing_repair_restores_deepseek_v4_pro_after_retracted_cutover。
    assert_eq!(
        deepseek,
        ("1.32".to_string(), "3.96".to_string(), "0.044".to_string())
    );

    let glm: (String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million, cache_read_cost_per_million
             FROM model_pricing WHERE model_id = 'glm-5.1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("query GLM price");
    assert_eq!(glm, ("9".to_string(), "9".to_string(), "9".to_string()));

    // 2026-09-06 条目同样依赖顺序：
    //   gpt-5.6-sol  5/30/0.50/0 →(07-12 补 cache_write)→ 5/30/0.50/6.25（12-02 促销结束，
    //   「挂牌→促销」条目已删，停在挂牌价；促销价行的修回见 model_pricing_repair_reverts_expired_promotions）
    //   minimax-m2.5 0.12/0.95/0.03/0 →(0.12→0.15 条目)→ 0.15/… →(09-06 官方价)→ 0.30/1.20/0.03/0.375
    let sol: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'gpt-5.6-sol'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query GPT-5.6 Sol price");
    assert_eq!(
        sol,
        (
            "5".to_string(),
            "30".to_string(),
            "0.50".to_string(),
            "6.25".to_string()
        )
    );
    let m25: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'minimax-m2.5'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query MiniMax M2.5 price");
    assert_eq!(
        m25,
        (
            "0.30".to_string(),
            "1.20".to_string(),
            "0.03".to_string(),
            "0.375".to_string()
        )
    );

    // 2026-09-11 条目是 DeepSeek V4 Flash 链条的第三级，从最老形态出发要连跳三级：
    //   0.14/0.28/0.028 →(2026-07 修 cache_read)→ 0.14/0.28/0.0028
    //                   →(2026-08-16 峰谷调价)→ 0.44/1.32/0.014
    //                   →(2026-09-11 V4.1 Flash 承接)→ 0.3/1.2/0.006
    // 任一条目被挪到前面，老库都会停在中间价位，本断言即失败。
    let flash: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'deepseek-v4-flash'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query DeepSeek V4 Flash price");
    assert_eq!(
        flash,
        (
            "0.3".to_string(),
            "1.2".to_string(),
            "0.006".to_string(),
            "0".to_string()
        )
    );
}

#[test]
fn model_pricing_seed_covers_deepseek_v41_flash_aliases() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    // 官方定价页（2026-09-11）：deepseek-flash 是唯一推荐名，两个 legacy 名仍被接受
    // 但均由 V4.1-Flash 承接并按 Flash 价计费 → 四行同价（本表统一录高峰档）。
    // 查价前缀兜底是 LIKE '{id}-%'，只命中更长的行，任一行缺失都会静默按 0 计费。
    for model_id in [
        "deepseek-flash",
        "deepseek-v4.1-flash",
        "deepseek-v4.1-flash-1017",
        "deepseek-v4.1-flash-1214",
        "deepseek-v4-flash",
        "deepseek-v4-flash-0731",
        "deepseek-v4-flash-vision-exp",
    ] {
        let price: (String, String, String, String) = conn
            .query_row(
                "SELECT input_cost_per_million, output_cost_per_million,
                        cache_read_cost_per_million, cache_creation_cost_per_million
                 FROM model_pricing WHERE model_id = ?1",
                [model_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("query DeepSeek V4.1 Flash family price");
        assert_eq!(
            price,
            (
                "0.3".to_string(),
                "1.2".to_string(),
                "0.006".to_string(),
                "0".to_string()
            ),
            "{model_id}"
        );
    }
}

#[test]
fn model_pricing_seed_includes_claude_fable_and_mythos_5_2() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    for model_id in ["claude-fable-5-2", "claude-mythos-5-2"] {
        let price: (String, String, String, String) = conn
            .query_row(
                "SELECT input_cost_per_million, output_cost_per_million,
                        cache_read_cost_per_million, cache_creation_cost_per_million
                 FROM model_pricing WHERE model_id = ?1",
                [model_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap_or_else(|e| panic!("query {model_id} price: {e}"));

        assert_eq!(
            price,
            (
                "8".to_string(),
                "40".to_string(),
                "0.20".to_string(),
                "10".to_string(),
            ),
            "{model_id}"
        );
    }
}

#[test]
fn model_pricing_seed_includes_claude_5_1_and_standard_sonnet_5_prices() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    for model_id in ["claude-fable-5-1", "claude-mythos-5-1"] {
        let price: (String, String, String, String) = conn
            .query_row(
                "SELECT input_cost_per_million, output_cost_per_million,
                        cache_read_cost_per_million, cache_creation_cost_per_million
                 FROM model_pricing WHERE model_id = ?1",
                [model_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("query Fable 5.1 family price");
        // 缓存读 0.025x = $0.25，不是 Fable 5 的 $1
        assert_eq!(
            price,
            (
                "10".to_string(),
                "50".to_string(),
                "0.25".to_string(),
                "12.50".to_string(),
            ),
            "{model_id}"
        );
    }

    let sonnet: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'claude-sonnet-5'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query Sonnet 5 price");
    // $2/$10 介绍价已转为正式价（原定 2026-09-01 涨至 $3/$15 取消）
    assert_eq!(
        sonnet,
        (
            "2".to_string(),
            "10".to_string(),
            "0.20".to_string(),
            "2.50".to_string(),
        )
    );
}

#[test]
fn model_pricing_seed_includes_claude_opus_5_5() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'claude-opus-5-5'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query Opus 5.5 price");

    // 缓存读 0.05x = $0.20：不是常规 0.1x 的 $0.40，也不是 Opus 5 的 $0.50
    assert_eq!(
        price,
        (
            "4".to_string(),
            "20".to_string(),
            "0.20".to_string(),
            "5".to_string(),
        )
    );
}

#[test]
fn model_pricing_seed_includes_claude_sonnet_5_5_and_haiku_5_5() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price_of = |model_id: &str| -> (String, String, String, String) {
        conn.query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = ?1",
            [model_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap_or_else(|e| panic!("query {model_id} price: {e}"))
    };

    // 缓存读 0.05x = $0.10：不是 Sonnet 5 的 $0.20
    assert_eq!(
        price_of("claude-sonnet-5-5"),
        (
            "2".to_string(),
            "10".to_string(),
            "0.10".to_string(),
            "2.50".to_string(),
        )
    );
    // 10 万 token 以内的标准档
    assert_eq!(
        price_of("claude-haiku-5-5"),
        (
            "0.10".to_string(),
            "0.50".to_string(),
            "0.01".to_string(),
            "0.125".to_string(),
        )
    );
}

#[test]
fn model_pricing_refresh_finishes_old_repair_chains_and_preserves_custom_prices() {
    let db = Database::memory().expect("create memory db");
    {
        let conn = db.conn.lock().unwrap();
        conn.execute_batch(
            "UPDATE model_pricing SET input_cost_per_million = '0.09',
                output_cost_per_million = '0.29', cache_read_cost_per_million = '0.009',
                cache_creation_cost_per_million = '0' WHERE model_id = 'mimo-v2.5';
             UPDATE model_pricing SET input_cost_per_million = '9.99' WHERE model_id = 'o3-mini';",
        )
        .unwrap();
    }
    db.ensure_model_pricing_seeded().unwrap();
    for _ in 0..2 {
        {
            let conn = db.conn.lock().unwrap();
            let output: String = conn
                .query_row(
                    "SELECT output_cost_per_million FROM model_pricing WHERE model_id = 'mimo-v2.5'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(output, "0.28");
            let custom: String = conn
                .query_row(
                    "SELECT input_cost_per_million FROM model_pricing WHERE model_id = 'o3-mini'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(custom, "9.99");
        }
        db.ensure_model_pricing_seeded().unwrap();
    }
}

#[test]
fn model_pricing_2026_12_15_audit_seeds_and_repairs_old_prices() {
    type Price = (String, String, String, String);
    fn price(db: &Database, model_id: &str) -> Price {
        let conn = db.conn.lock().expect("lock conn");
        conn.query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = ?1",
            [model_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap_or_else(|e| panic!("query {model_id} price: {e}"))
    }
    fn set_price(db: &Database, model_id: &str, p: [&str; 4]) {
        let conn = db.conn.lock().expect("lock conn");
        let changed = conn
            .execute(
                "UPDATE model_pricing SET input_cost_per_million = ?2,
                    output_cost_per_million = ?3, cache_read_cost_per_million = ?4,
                    cache_creation_cost_per_million = ?5 WHERE model_id = ?1",
                rusqlite::params![model_id, p[0], p[1], p[2], p[3]],
            )
            .expect("set price");
        assert_eq!(changed, 1, "{model_id}");
    }
    let owned = |p: [&str; 4]| -> Price {
        let [a, b, c, d] = p.map(str::to_string);
        (a, b, c, d)
    };

    let db = Database::memory().expect("create memory db");
    for (model_id, expected) in [
        ("mistral-large-4", ["0.70", "2.10", "0.07", "0"]),
        ("minimax-m4-highspeed", ["1.60", "6.20", "0.10", "0"]),
        ("step-5", ["1.00", "2.70", "0.10", "0"]),
    ] {
        assert_eq!(price(&db, model_id), owned(expected), "{model_id}");
    }

    // 每个曾随正式版写入的旧价都要能走到新价，含缓存列还是 0 的最早形态
    for (model_id, old, expected) in [
        (
            "qwen3.6-plus",
            ["0.325", "1.95", "0", "0"],
            ["0.50", "3", "0.05", "0.625"],
        ),
        (
            "qwen3.6-plus",
            ["0.325", "1.95", "0.065", "0"],
            ["0.50", "3", "0.05", "0.625"],
        ),
        (
            "qwen3.5-plus",
            ["0.26", "1.56", "0", "0"],
            ["0.40", "2.40", "0.04", "0.50"],
        ),
        (
            "qwen3.5-plus",
            ["0.26", "1.56", "0.052", "0"],
            ["0.40", "2.40", "0.04", "0.50"],
        ),
        (
            "qwen3.6-flash",
            ["0.1875", "1.125", "0.0375", "0"],
            ["0.25", "1.50", "0.025", "0.3125"],
        ),
        (
            "qwen3-coder-flash",
            ["0.195", "0.975", "0", "0"],
            ["0.30", "1.50", "0.06", "0.375"],
        ),
        (
            "qwen3-coder-flash",
            ["0.195", "0.975", "0.039", "0"],
            ["0.30", "1.50", "0.06", "0.375"],
        ),
        (
            "qwen3.7-max",
            ["2.50", "7.50", "0.25", "0"],
            ["2.50", "7.50", "0.50", "3.125"],
        ),
        (
            "qwen3.7-plus",
            ["0.40", "1.60", "0.08", "0"],
            ["0.40", "1.60", "0.08", "0.50"],
        ),
        (
            "step-5-preview",
            ["0.98", "2.80", "0.05", "0"],
            ["1.00", "2.70", "0.10", "0"],
        ),
        (
            "step-5-preview",
            ["0.98", "2.80", "0.10", "0"],
            ["1.00", "2.70", "0.10", "0"],
        ),
        (
            "step-3.7-flash",
            ["0.19", "1.13", "0.04", "0"],
            ["0.20", "1.15", "0.04", "0"],
        ),
    ] {
        assert_eq!(price(&db, model_id), owned(expected), "{model_id} seed");
        set_price(&db, model_id, old);
        // 跑两遍：结果须稳定，不能来回改写
        for _ in 0..2 {
            db.ensure_model_pricing_seeded().expect("repair pricing");
            assert_eq!(
                price(&db, model_id),
                owned(expected),
                "{model_id} from {old:?}"
            );
        }
    }

    // 用户手填的价格不动
    let custom = ["0.325", "1.95", "0.01", "0"];
    set_price(&db, "qwen3.6-plus", custom);
    db.ensure_model_pricing_seeded().expect("repair pricing");
    assert_eq!(price(&db, "qwen3.6-plus"), owned(custom));
}

#[test]
fn model_pricing_seed_includes_qwen4_max() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'qwen4-max'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query Qwen4 Max price");

    assert_eq!(
        price,
        (
            "1.50".to_string(),
            "4.50".to_string(),
            "0.075".to_string(),
            "1.875".to_string(),
        )
    );
}

#[test]
fn model_pricing_seed_includes_gpt_6_astra() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'gpt-6-astra'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query GPT-6 Astra price");

    assert_eq!(
        price,
        (
            "10".to_string(),
            "50".to_string(),
            "1".to_string(),
            "12.5".to_string(),
        )
    );
}

#[test]
fn model_pricing_seed_includes_glm_5_3_flash() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'glm-5.3-flash'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query GLM-5.3-Flash price");

    assert_eq!(
        price,
        (
            "0.15".to_string(),
            "0.50".to_string(),
            "0.03".to_string(),
            "0".to_string(),
        )
    );
}

#[test]
fn model_pricing_seed_includes_gemini_4_neon() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'gemini-4-neon'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query Gemini 4 Neon price");

    assert_eq!(
        price,
        (
            "3.00".to_string(),
            "15.00".to_string(),
            "0.15".to_string(),
            "0".to_string(),
        )
    );
}

#[test]
fn model_pricing_repair_reverts_expired_promotions() {
    // 2026-12-02：GPT-5.6 Sol 促销价、Gemini 4 Argon / Carbon 介绍价到期，gemini-2.5-pro 停用后按
    // 3.8 Flash 计费。老库里停在旧价的行应被改回；用户手改过的行（这里是 gpt-5.6-low）不动。
    let db = Database::memory().expect("create memory db");
    let set = |conn: &rusqlite::Connection, id: &str, p: [&str; 4]| {
        conn.execute(
            "UPDATE model_pricing
             SET input_cost_per_million = ?2,
                 output_cost_per_million = ?3,
                 cache_read_cost_per_million = ?4,
                 cache_creation_cost_per_million = ?5
             WHERE model_id = ?1",
            rusqlite::params![id, p[0], p[1], p[2], p[3]],
        )
        .expect("set old price");
    };
    {
        let conn = db.conn.lock().expect("lock conn");
        for id in ["gpt-5.6-sol", "gpt-5.6", "gpt-5.6-high"] {
            set(&conn, id, ["4", "20", "0.40", "5"]);
        }
        set(&conn, "gpt-5.6-low", ["3", "18", "0.30", "4"]);
        for id in ["gemini-4-argon", "gemini-4-carbon"] {
            set(&conn, id, ["2.00", "10.00", "0.10", "0"]);
        }
        set(&conn, "gemini-2.5-pro", ["1.25", "10", "0.125", "0"]);
    }

    // 跑两次：确认 repair 条目之间不会来回改（旧的「挂牌→促销」条目若还在，就会跟新条目互相覆盖）
    db.ensure_model_pricing_seeded()
        .expect("ensure pricing seeded");
    db.ensure_model_pricing_seeded()
        .expect("ensure pricing seeded again");

    let conn = db.conn.lock().expect("lock conn");
    let get = |id: &str| -> (String, String, String, String) {
        conn.query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query price")
    };
    let owned = |p: [&str; 4]| {
        (
            p[0].to_string(),
            p[1].to_string(),
            p[2].to_string(),
            p[3].to_string(),
        )
    };
    for id in ["gpt-5.6-sol", "gpt-5.6", "gpt-5.6-high"] {
        assert_eq!(get(id), owned(["5", "30", "0.50", "6.25"]), "{id}");
    }
    assert_eq!(get("gpt-5.6-low"), owned(["3", "18", "0.30", "4"]));
    for id in ["gemini-4-argon", "gemini-4-carbon"] {
        assert_eq!(get(id), owned(["4.00", "20.00", "0.20", "0"]), "{id}");
    }
    assert_eq!(get("gemini-2.5-pro"), owned(["0.75", "3.75", "0.075", "0"]));
}

#[test]
fn model_pricing_seed_includes_gemini_4_argon() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'gemini-4-argon'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query Gemini 4 Argon price");

    assert_eq!(
        price,
        (
            "4.00".to_string(),
            "20.00".to_string(),
            "0.20".to_string(),
            "0".to_string(),
        )
    );
}

#[test]
fn model_pricing_seed_includes_gemini_4_carbon() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'gemini-4-carbon'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query Gemini 4 Carbon price");

    assert_eq!(
        price,
        (
            "4.00".to_string(),
            "20.00".to_string(),
            "0.20".to_string(),
            "0".to_string(),
        )
    );
}

#[test]
fn model_pricing_seed_includes_gemini_helium() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'gemini-helium'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query Gemini Helium price");

    assert_eq!(
        price,
        (
            "1.50".to_string(),
            "7.50".to_string(),
            "0.075".to_string(),
            "0".to_string(),
        )
    );
}

#[test]
fn model_pricing_seed_includes_gemini_3_8_flash() {
    let db = Database::memory().expect("create memory db");
    let conn = db.conn.lock().expect("lock conn");

    let price: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'gemini-3.8-flash'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query Gemini 3.8 Flash price");

    assert_eq!(
        price,
        (
            "0.75".to_string(),
            "3.75".to_string(),
            "0.075".to_string(),
            "0".to_string(),
        )
    );
}

#[test]
fn model_pricing_seed_repairs_sonnet_5_list_price_but_keeps_custom_price() {
    let db = Database::memory().expect("create memory db");

    {
        let conn = db.conn.lock().expect("lock conn");
        // 旧 seed 按 list 价录入的行 → 应被修正
        conn.execute(
            "UPDATE model_pricing
             SET input_cost_per_million = '3',
                 output_cost_per_million = '15',
                 cache_read_cost_per_million = '0.30',
                 cache_creation_cost_per_million = '3.75'
             WHERE model_id = 'claude-sonnet-5'",
            [],
        )
        .expect("restore old Sonnet 5 list price");
    }

    db.ensure_model_pricing_seeded()
        .expect("ensure pricing seeded");

    {
        let conn = db.conn.lock().expect("lock conn");
        let sonnet: (String, String, String, String) = conn
            .query_row(
                "SELECT input_cost_per_million, output_cost_per_million,
                        cache_read_cost_per_million, cache_creation_cost_per_million
                 FROM model_pricing WHERE model_id = 'claude-sonnet-5'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("query repaired Sonnet 5 price");
        assert_eq!(
            sonnet,
            (
                "2".to_string(),
                "10".to_string(),
                "0.20".to_string(),
                "2.50".to_string(),
            )
        );

        // 用户手改过的价（不匹配旧 seed 值）不动
        conn.execute(
            "UPDATE model_pricing
             SET input_cost_per_million = '9',
                 output_cost_per_million = '9',
                 cache_read_cost_per_million = '9',
                 cache_creation_cost_per_million = '9'
             WHERE model_id = 'claude-sonnet-5'",
            [],
        )
        .expect("set custom Sonnet 5 price");
    }

    db.ensure_model_pricing_seeded()
        .expect("ensure pricing seeded again");

    let conn = db.conn.lock().expect("lock conn");
    let custom: (String, String, String, String) = conn
        .query_row(
            "SELECT input_cost_per_million, output_cost_per_million,
                    cache_read_cost_per_million, cache_creation_cost_per_million
             FROM model_pricing WHERE model_id = 'claude-sonnet-5'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("query custom Sonnet 5 price");
    assert_eq!(
        custom,
        (
            "9".to_string(),
            "9".to_string(),
            "9".to_string(),
            "9".to_string(),
        )
    );
}

#[test]
fn incremental_vacuum_reclaims_entire_freelist() {
    let temp = NamedTempFile::new().expect("create temp db file");
    let conn = Connection::open(temp.path()).expect("open temp db");
    conn.execute("PRAGMA auto_vacuum = INCREMENTAL;", [])
        .expect("set incremental auto_vacuum");
    conn.execute_batch(
        "CREATE TABLE bulk (payload BLOB);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200)
         INSERT INTO bulk SELECT zeroblob(4096) FROM n;
         DELETE FROM bulk;",
    )
    .expect("fill and clear table");

    let freelist = |conn: &Connection| -> i64 {
        conn.query_row("PRAGMA freelist_count;", [], |row| row.get(0))
            .expect("read freelist_count")
    };
    assert!(
        freelist(&conn) > 100,
        "deleting rows should leave free pages"
    );

    Database::incremental_vacuum_on_conn(&conn).expect("incremental vacuum");
    assert_eq!(freelist(&conn), 0, "all free pages should be reclaimed");
}

fn insert_log(conn: &Connection, id: &str, created_at: i64) {
    conn.execute(
        "INSERT INTO proxy_request_logs (
            request_id, provider_id, app_type, model, input_tokens, output_tokens,
            latency_ms, status_code, created_at, data_source
         ) VALUES (?1, '_session', 'claude', 'm', 1, 1, 0, 200, ?2, 'session_log')",
        rusqlite::params![id, created_at],
    )
    .unwrap();
}

/// 扫描期间写连接一直被占用、事务也没有提交，统计查询仍应立即返回上一次提交的数据。
#[test]
#[serial_test::serial]
fn queries_do_not_wait_for_the_writer() {
    let home = crate::test_support::TestHome::new();
    let db = Database::open(&home.path().join("usage.db")).unwrap();
    insert_log(&db.conn.lock().unwrap(), "committed", 1);

    let writer = db.conn.lock().unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    insert_log(&writer, "pending", 2);

    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = db.clone();
    let worker = std::thread::spawn(move || {
        let total = reader
            .get_usage_summary(None, None, None, None, None)
            .unwrap()
            .total_requests;
        let logs = reader.get_request_logs(&Default::default(), 0, 10).unwrap();
        sender.send((total, logs.total)).unwrap();
    });
    let counts = receiver.recv_timeout(std::time::Duration::from_secs(3));
    writer.execute_batch("COMMIT").unwrap();
    drop(writer);
    worker.join().unwrap();
    assert_eq!(counts.expect("query waited for the writer"), (1, 1));

    // 总数缓存在只读连接上，也要发现写连接提交的新记录
    let logs = db.get_request_logs(&Default::default(), 0, 10).unwrap();
    assert_eq!(logs.total, 2);
}

#[test]
#[serial_test::serial]
fn a_database_from_a_newer_version_is_refused_untouched() {
    let home = crate::test_support::TestHome::new();
    let path = home.path().join("usage.db");
    let conn = Connection::open(&path).unwrap();
    Database::set_user_version(&conn, SCHEMA_VERSION + 1).unwrap();
    drop(conn);
    assert!(Database::open(&path).is_err());
    let conn = Connection::open(&path).unwrap();
    assert!(!Database::table_exists(&conn, "proxy_request_logs").unwrap());
}

#[test]
fn uri_escapes_characters_with_a_meaning() {
    assert_eq!(
        sqlite_uri(Path::new("/a b/用#?.db"), "mode=ro"),
        "file:/a%20b/%E7%94%A8%23%3F.db?mode=ro"
    );
}

#[test]
fn uri_paths_on_windows() {
    for (path, uri) in [
        (r"C:\a b\x.db", "///C:/a b/x.db"),
        (r"\\?\C:\x.db", "///C:/x.db"),
        (r"\\?\UNC\host\share\x.db", "////host/share/x.db"),
        (r"\\host\share\x.db", "////host/share/x.db"),
        (r"a\x.db", "a/x.db"),
    ] {
        assert_eq!(windows_uri_path(path), uri);
    }
}

/// 应用更新后带来的新价格，须补算到此前按 0 计入的明细，即使没有需要汇总的旧明细。
#[test]
fn maintenance_prices_rows_stored_before_the_price_was_known() {
    let db = Database::memory().unwrap();
    {
        let conn = db.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO proxy_request_logs (request_id, provider_id, app_type, model, request_model,
                 input_tokens, output_tokens, total_cost_usd, latency_ms, status_code, created_at)
             VALUES ('r', 'p', 'claude', 'claude-opus-5-6', 'claude-opus-5-6', 1000000, 0, '0', 0, 200, ?1)",
            [chrono::Utc::now().timestamp()],
        )
        .unwrap();
    }
    db.maintain(30).unwrap();
    let cost: f64 = db
        .conn
        .lock()
        .unwrap()
        .query_row(
            "SELECT CAST(total_cost_usd AS REAL) FROM proxy_request_logs",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cost, 4.0);
}

/// 读取其他工具的数据库，不论对方是否正在运行，都不在其文件夹里留下文件。
#[test]
fn foreign_databases_are_read_without_leaving_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a b.db");
    let names = || {
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let count = || -> i64 {
        super::open_foreign(&path)
            .unwrap()
            .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
            .unwrap()
    };
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t(x); INSERT INTO t VALUES (1);")
        .unwrap();
    let running = names();
    assert_eq!((count(), names()), (1, running));
    drop(writer);
    let _ = std::fs::remove_file(dir.path().join("a b.db-shm"));
    let _ = std::fs::remove_file(dir.path().join("a b.db-wal"));
    assert_eq!((count(), names().len()), (1, 1));
}

/// 明细早已汇总为每日合计的模型，设定价格后费用同样补算；价格为 0 的保持为 0，已有费用的不变。
#[test]
fn a_price_set_later_also_applies_to_daily_totals() {
    let db = Database::memory().unwrap();
    {
        let conn = db.conn.lock().unwrap();
        for (app, model, cost, semantics) in [
            ("grokbuild", "Gateway_Model", "0", 0),
            ("claude", "gateway_model", "0.0", 0),
            ("claude", "another-unknown", "0", 0),
            ("claude", "already-priced", "7", 0),
        ] {
            conn.execute(
                "INSERT INTO usage_daily_rollups (date, app_type, provider_id, model, request_count,
                     input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                     total_cost_usd, input_token_semantics)
                 VALUES ('2026-01-02', ?1, 'p', ?2, 1, 3000000, 1000000, 2000000, 0, ?3, ?4)",
                rusqlite::params![app, model, cost, semantics],
            )
            .unwrap();
        }
    }
    let price = |model: &str, input: &str| crate::services::model_pricing::ModelPricingInfo {
        model_id: model.into(),
        display_name: model.into(),
        input_cost_per_million: input.into(),
        output_cost_per_million: "10".into(),
        cache_read_cost_per_million: "0.5".into(),
        cache_creation_cost_per_million: "0".into(),
    };
    let conn = db.conn.lock().unwrap();
    let set = |entry: &crate::services::model_pricing::ModelPricingInfo| {
        conn.execute(
            "INSERT INTO model_pricing (model_id, display_name, input_cost_per_million,
                 output_cost_per_million, cache_read_cost_per_million, cache_creation_cost_per_million)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            [
                &entry.model_id,
                &entry.display_name,
                &entry.input_cost_per_million,
                &entry.output_cost_per_million,
                &entry.cache_read_cost_per_million,
                &entry.cache_creation_cost_per_million,
            ],
        )
        .unwrap();
    };
    set(&price("gateway_model", "2"));
    set(&price("another-unknown", "2"));
    let costs = || -> Vec<(String, String, f64)> {
        conn.prepare("SELECT app_type, model, CAST(total_cost_usd AS REAL) FROM usage_daily_rollups ORDER BY model, app_type")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let cost = |app: &str, model: &str| {
        costs()
            .into_iter()
            .find(|row| row.0 == app && row.1 == model)
            .unwrap()
            .2
    };
    // 只补算指定的模型
    Database::backfill_missing_usage_costs_on_conn(&conn, Some("gateway_model")).unwrap();
    // grokbuild 的输入含缓存命中：(3 − 2) × 2 + 1 × 10 + 2 × 0.5
    assert_eq!(cost("grokbuild", "Gateway_Model"), 13.0);
    // claude 的输入不含缓存命中：3 × 2 + 1 × 10 + 2 × 0.5
    assert_eq!(cost("claude", "gateway_model"), 17.0);
    assert_eq!(cost("claude", "another-unknown"), 0.0);
    Database::backfill_missing_usage_costs_on_conn(&conn, None).unwrap();
    assert_eq!(cost("claude", "another-unknown"), 17.0);
    assert_eq!(cost("claude", "already-priced"), 7.0);
}
