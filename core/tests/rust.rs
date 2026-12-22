//! Rust 直接调用的两个函数，与 C 接口的结果相同。整个进程共用一个数据库，因此只有一个测试。

use serde_json::{json, Value};

#[test]
fn commands_work_when_called_from_rust() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("CC_SWITCH_TEST_HOME", home.path());
    assert_eq!(
        usage_core::call("get_usage_summary", Value::Null).unwrap_err(),
        "尚未打开用量数据库"
    );
    assert_eq!(
        usage_core::open("relative.db".as_ref()).unwrap_err(),
        "dbPath 必须是绝对路径"
    );

    let path = home.path().join("数据 目录/usage.db");
    for _ in 0..2 {
        usage_core::open(&path).unwrap();
    }
    let summary = usage_core::call("get_usage_summary", json!({"startDate": 0})).unwrap();
    assert_eq!(summary["totalRequests"], 0);
    let result = usage_core::call("sync_session_usage", Value::Null).unwrap();
    assert_eq!(result["errors"], json!([]));
    assert_eq!(
        usage_core::call("no_such_command", Value::Null).unwrap_err(),
        "不支持的命令 no_such_command"
    );
    usage_core::set_language("en");
    assert_eq!(
        usage_core::call("no_such_command", Value::Null).unwrap_err(),
        "Unsupported command no_such_command"
    );
    usage_core::set_language("zh-Hans");

    #[cfg(feature = "test-hooks")]
    for _ in 0..2 {
        assert_eq!(
            usage_core::call("__panic", Value::Null).unwrap_err(),
            "核心库内部错误：测试用的 panic"
        );
        assert!(usage_core::call("get_usage_summary", Value::Null).is_ok());
    }
}
