//! 经 C 接口调用核心库。整个进程共用一个数据库，所以各项检查放在同一个测试里依次执行。

use serde_json::{json, Value};
use std::ffi::{c_char, CStr, CString};
use usage_core::ffi::{usage_core_call, usage_core_free, usage_core_open};

fn take(pointer: *mut c_char) -> Value {
    assert!(!pointer.is_null());
    // SAFETY: 指针来自核心库，未释放过。
    let text = unsafe { CStr::from_ptr(pointer) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { usage_core_free(pointer) };
    serde_json::from_str(&text).unwrap()
}

fn call(command: &str, args: Value) -> Value {
    let (command, args) = (
        CString::new(command).unwrap(),
        CString::new(args.to_string()).unwrap(),
    );
    // SAFETY: 参数是有效的 C 字符串。
    take(unsafe { usage_core_call(command.as_ptr(), args.as_ptr()) })
}

fn message(id: usize) -> String {
    let line = json!({
        "type": "assistant", "timestamp": "2026-12-01T12:00:00Z", "sessionId": "s",
        "message": {
            "id": format!("msg_{id}"), "model": "claude-opus-5", "stop_reason": "end_turn",
            "usage": {"input_tokens": 3, "output_tokens": 100, "cache_read_input_tokens": 5000}
        }
    });
    format!("{line}\n")
}

#[test]
fn commands_work_through_the_c_interface() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("CC_SWITCH_TEST_HOME", home.path());
    let project = home.path().join(".claude/projects/p");
    std::fs::create_dir_all(&project).unwrap();
    for file in 0..20 {
        let lines: String = (0..500).map(|i| message(file * 1000 + i)).collect();
        std::fs::write(project.join(format!("{file}.jsonl")), lines).unwrap();
    }

    // SAFETY: 空指针与下面的字符串都是接口允许的参数。
    unsafe {
        usage_core_free(std::ptr::null_mut());
        assert!(take(usage_core_open(std::ptr::null()))["error"].is_string());
        assert!(take(usage_core_open(c"{".as_ptr()))["error"].is_string());
        assert!(
            take(usage_core_open(c"{\"dbPath\":\"relative.db\"}".as_ptr()))["error"].is_string()
        );
        assert!(take(usage_core_open(c"\xff".as_ptr()))["error"].is_string());
    }
    assert!(call("get_usage_summary", json!({}))["error"].is_string());

    let path = home.path().join("数据 目录/usage.db");
    let options = CString::new(json!({ "dbPath": path }).to_string()).unwrap();
    for _ in 0..2 {
        // SAFETY: 参数是有效的 C 字符串。
        let opened = take(unsafe { usage_core_open(options.as_ptr()) });
        assert_eq!(opened, json!({ "ok": null }));
    }
    // SAFETY: 参数可以为空指针。
    let summary = take(unsafe { usage_core_call(c"get_usage_summary".as_ptr(), std::ptr::null()) });
    assert_eq!(summary["ok"]["totalRequests"], 0);
    assert!(call("no_such_command", json!({}))["error"].is_string());
    assert!(call("get_request_logs", json!({"page": -1, "pageSize": 5}))["error"].is_string());
    assert_eq!(
        call("get_session_usage_last_sync", json!({}))["ok"],
        json!(null)
    );

    // 扫描的同时在多个线程查询；两次并发的扫描依次执行，合计只入库一遍
    let imported: u64 = std::thread::scope(|scope| {
        let scans: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| call("sync_session_usage", json!({}))))
            .collect();
        for _ in 0..6 {
            scope.spawn(|| {
                for _ in 0..5 {
                    for command in ["get_usage_summary", "get_model_stats", "get_usage_trends"] {
                        assert!(call(command, json!({"startDate": 0}))["error"].is_null());
                    }
                    let logs = call("get_request_logs", json!({"page": 0, "pageSize": 5}));
                    assert!(logs["ok"]["total"].is_u64(), "{logs}");
                }
            });
        }
        scans
            .into_iter()
            .map(|scan| {
                let result = scan.join().unwrap();
                assert_eq!(result["ok"]["errors"], json!([]));
                result["ok"]["imported"].as_u64().unwrap()
            })
            .sum()
    });
    assert_eq!(imported, 10_000);
    let logs = call(
        "get_request_logs",
        json!({"filters": {"appType": "claude", "statusCode": 200}, "page": 1, "pageSize": 5}),
    );
    assert_eq!(logs["ok"]["total"], 10_000);
    let row = &logs["ok"]["data"][0];
    assert_eq!(row["providerName"], "Claude (Session)");
    let detail = call("get_request_detail", json!({"requestId": row["requestId"]}));
    assert_eq!(&detail["ok"], row);
    assert_eq!(
        call("get_request_detail", json!({"requestId": "none"}))["ok"],
        json!(null)
    );
    assert!(call("get_session_usage_last_sync", json!({}))["ok"].is_u64());

    for command in [
        "get_model_pricing",
        "get_provider_stats",
        "get_usage_summary_by_app",
    ] {
        assert!(
            !call(command, json!({}))["ok"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{command}"
        );
    }
    let config = call("get_models_dev_sync_config", json!({}))["ok"].clone();
    assert_eq!(
        config["configPath"],
        json!(path.with_file_name("model-pricing.json"))
    );
    let saved = call(
        "save_models_dev_sync_config",
        json!({"config": config["config"]}),
    );
    assert_eq!(saved, json!({ "ok": null }));
    let recorded = call(
        "record_models_dev_sync_result",
        json!({"expectedSource": "models.dev", "force": true,
            "result": {"status": "success", "syncedAt": 1, "entries": []}}),
    );
    assert_eq!(recorded["ok"], 0);
    // 一个月前的明细归入汇总，合计不变
    assert!(call("maintain", json!({"retainDays": 0}))["error"].is_string());
    assert!(call("maintain", json!({}))["ok"]["pruned"].is_u64());
    assert!(call("maintain", json!({"retainDays": 1}))["ok"]["pruned"].is_u64());
    assert_eq!(
        call("get_usage_summary", json!({}))["ok"]["totalRequests"],
        10_000
    );
    assert_eq!(call("rebuild_codex_usage", json!({}))["ok"]["imported"], 0);
    assert!(path.with_file_name("backups").is_dir());

    #[cfg(feature = "test-hooks")]
    for _ in 0..3 {
        let failed = call("__panic", json!({}));
        assert_eq!(failed["error"], "核心库内部错误：测试用的 panic");
        // 未提交的删除已回滚，读写都照常
        assert_eq!(
            call("get_usage_summary", json!({}))["ok"]["totalRequests"],
            10_000
        );
        assert_eq!(call("sync_session_usage", json!({}))["ok"]["imported"], 0);
    }
}
