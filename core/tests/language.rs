//! 错误信息的语言。设置对整个进程有效，因此单独成为一个测试程序。

use serde_json::Value;
use std::ffi::{c_char, CStr};
use usage_core::ffi::{usage_core_call, usage_core_free, usage_core_open, usage_core_set_language};

fn error(pointer: *mut c_char) -> String {
    // SAFETY: 指针来自核心库，未释放过。
    let text = unsafe { CStr::from_ptr(pointer) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { usage_core_free(pointer) };
    let reply: Value = serde_json::from_str(&text).unwrap();
    reply["error"].as_str().unwrap().to_owned()
}

#[test]
fn errors_follow_the_chosen_language() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("usage.db"), "not a database".repeat(100)).unwrap();
    let options = serde_json::json!({ "dbPath": folder.path().join("usage.db") }).to_string();
    let options = std::ffi::CString::new(options).unwrap();
    // SAFETY: 参数均为有效的 C 字符串或空指针。
    unsafe {
        let open = || error(usage_core_open(options.as_ptr()));
        let call = || {
            error(usage_core_call(
                c"get_usage_summary".as_ptr(),
                std::ptr::null(),
            ))
        };
        assert_eq!(call(), "尚未打开用量数据库");
        assert!(open().starts_with("数据库错误："), "{}", open());
        usage_core_set_language(c"en".as_ptr());
        assert_eq!(call(), "The usage database isn’t open");
        assert!(open().starts_with("Database error: "), "{}", open());
        assert_eq!(
            error(usage_core_open(std::ptr::null())),
            "Missing argument options"
        );
        usage_core_set_language(c"zh-Hans".as_ptr());
        assert_eq!(call(), "尚未打开用量数据库");
        usage_core_set_language(c"en".as_ptr());
        usage_core_set_language(std::ptr::null());
        assert_eq!(call(), "尚未打开用量数据库");
    }
}
