//! `include/usage_core.h` 声明的 C 接口：解析参数、转交 [`crate::open`] 与 [`crate::call`]、把结果包成 JSON。
//! panic 不能越过 C 边界，由这两个函数接住并当作错误返回。

use crate::commands;
use crate::error::{set_english, tr};
use crate::live::{Host, Live, Process};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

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

type Query = unsafe extern "C" fn(*const c_char) -> *mut c_char;

/// 经由 C 函数取得的进程信息
struct Caller(Query);

impl Caller {
    fn ask<T: DeserializeOwned + Default>(&self, request: Value) -> T {
        extern "C" {
            fn free(pointer: *mut c_void);
        }
        let request = CString::new(request.to_string()).unwrap_or_default();
        // SAFETY: 参数以 NUL 结尾；返回值为空，或以 malloc 分配、以 NUL 结尾，见头文件
        let reply = unsafe { (self.0)(request.as_ptr()) };
        if reply.is_null() {
            return T::default();
        }
        // SAFETY: 同上，只释放一次
        unsafe {
            let found = serde_json::from_slice(CStr::from_ptr(reply).to_bytes()).unwrap_or_default();
            free(reply.cast());
            found
        }
    }
}

impl Host for Caller {
    fn processes(&self) -> Vec<Process> {
        self.ask(json!({ "ask": "processes" }))
    }

    fn arguments(&self, pid: u32) -> Vec<String> {
        self.ask(json!({ "ask": "arguments", "pid": pid }))
    }

    fn environment(&self, pid: u32, names: &[&str]) -> HashMap<String, String> {
        self.ask(json!({ "ask": "environment", "pid": pid, "names": names }))
    }

    fn folder(&self, pid: u32) -> Option<PathBuf> {
        self.ask(json!({ "ask": "folder", "pid": pid }))
    }

    fn holders(&self, files: &[PathBuf], among: &[u32]) -> HashMap<PathBuf, Vec<u32>> {
        // 内核记录的路径不含符号链接
        let files: Vec<(PathBuf, &PathBuf)> = files.iter().map(|file| (file.canonicalize().unwrap_or_else(|_| file.clone()), file)).collect();
        let mut result: HashMap<PathBuf, Vec<u32>> = HashMap::new();
        for pid in among {
            let open: Vec<PathBuf> = self.ask(json!({ "ask": "writable", "pid": pid }));
            for (_, file) in files.iter().filter(|(real, _)| open.contains(real)) {
                result.entry((*file).clone()).or_default().push(*pid);
            }
        }
        result
    }
}

/// 打开着的会话，见头文件。
///
/// # Safety
/// `args_json` 为空指针，或指向以 NUL 结尾、调用期间有效的字符串；`host` 符合头文件的约定。
#[no_mangle]
pub unsafe extern "C" fn usage_core_live(args_json: *const c_char, host: Query) -> *mut c_char {
    static LIVE: Mutex<Option<Live>> = Mutex::new(None);
    let scan = || {
        // SAFETY: 由调用方保证，见函数说明。
        let args = if args_json.is_null() { Value::Null } else { parse(unsafe { text(args_json, "args") }?)? };
        let off: Vec<String> = serde_json::from_value(args["off"].clone()).unwrap_or_default();
        let sessions = crate::guarded(|| {
            let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
            let now = chrono::Utc::now().timestamp_millis();
            Ok(live.get_or_insert_default().scan(&Caller(host), &crate::config::get_home_dir(), &off, now))
        })?;
        serde_json::to_value(sessions).map_err(|error| error.to_string())
    };
    respond(scan())
}

/// 除 Claude Code、Codex 与 Antigravity 以外，在本机有数据的工具，见头文件。
#[no_mangle]
pub extern "C" fn usage_core_live_found() -> *mut c_char {
    respond(crate::guarded(|| Ok(json!(crate::live::found(&crate::config::get_home_dir())))))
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
