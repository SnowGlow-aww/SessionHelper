//! `include/usage_core.h` 声明的 C 接口：解析参数、转交 [`crate::open`] 与 [`crate::call`]、把结果包成 JSON。
//! panic 不能越过 C 边界，由这两个函数接住并当作错误返回。

use crate::commands;
use crate::error::{set_english, tr};
use serde_json::{json, Value};
use std::ffi::{c_char, CStr, CString};

/// # Safety
/// `text` 为空指针，或指向以 NUL 结尾、调用期间有效的字符串。
unsafe fn text<'a>(text: *const c_char, name: &str) -> Result<&'a str, String> {
    if text.is_null() {
        return Err(tr!("缺少参数 {name}", "Missing argument {name}"));
    }
    // SAFETY: 由调用方保证，见上。
    unsafe { CStr::from_ptr(text) }.to_str().map_err(|_| {
        tr!(
            "参数 {name} 不是有效的 UTF-8",
            "Argument {name} isn’t valid UTF-8"
        )
    })
}

fn parse(json: &str) -> Result<Value, String> {
    if json.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(json).map_err(|error| {
        tr!(
            "参数不是有效的 JSON：{error}",
            "The arguments aren’t valid JSON: {error}"
        )
    })
}

fn respond(result: Result<Value, String>) -> *mut c_char {
    let reply = match result {
        Ok(value) => json!({ "ok": value }),
        Err(message) => json!({ "error": message }),
    };
    // JSON 会转义控制字符，文本里不会出现 NUL
    CString::new(reply.to_string())
        .unwrap_or_default()
        .into_raw()
}

/// 打开（必要时创建）数据库。重复打开同一个文件时沿用已有的连接。
///
/// # Safety
/// `options_json` 为空指针，或指向以 NUL 结尾、调用期间有效的字符串。
#[no_mangle]
pub unsafe extern "C" fn usage_core_open(options_json: *const c_char) -> *mut c_char {
    let open = || {
        // SAFETY: 由调用方保证，见函数说明。
        let options = parse(unsafe { text(options_json, "options") }?)?;
        let path = commands::db_path(options).map_err(|error| error.to_string())?;
        crate::open(&path).map(|()| Value::Null)
    };
    respond(open())
}

/// 执行一条命令。
///
/// # Safety
/// 两个参数为空指针，或指向以 NUL 结尾、调用期间有效的字符串。
#[no_mangle]
pub unsafe extern "C" fn usage_core_call(
    command: *const c_char,
    args_json: *const c_char,
) -> *mut c_char {
    let call = || {
        // SAFETY: 由调用方保证，见函数说明。
        let command = unsafe { text(command, "command") }?;
        let args = if args_json.is_null() {
            Value::Null
        } else {
            // SAFETY: 同上。
            parse(unsafe { text(args_json, "args") }?)?
        };
        crate::call(command, args)
    };
    respond(call())
}

/// 设置错误信息的语言：`en` 为英文，其余为中文。只影响之后产生的错误。
///
/// # Safety
/// `language` 为空指针，或指向以 NUL 结尾、调用期间有效的字符串。
#[no_mangle]
pub unsafe extern "C" fn usage_core_set_language(language: *const c_char) {
    // SAFETY: 由调用方保证，见函数说明。
    set_english(!language.is_null() && unsafe { CStr::from_ptr(language) } == c"en");
}

/// 释放 `usage_core_open` 与 `usage_core_call` 返回的字符串。
///
/// # Safety
/// `text` 为空指针，或上述两个函数返回、尚未释放的指针。
#[no_mangle]
pub unsafe extern "C" fn usage_core_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: 由调用方保证来自 `CString::into_raw`。
        drop(unsafe { CString::from_raw(text) });
    }
}
