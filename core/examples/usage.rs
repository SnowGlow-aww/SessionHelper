//! 在命令行里执行核心库的命令，供调试与核对数据：
//!
//! ```text
//! cargo run --release --example usage -- <数据库> <命令> ['<JSON 参数>'] [<命令> '<JSON 参数>' …]
//! ```
//!
//! 每条命令的耗时输出到 stderr。

use std::ffi::{CStr, CString};
use std::time::Instant;

fn reply(pointer: *mut std::ffi::c_char) -> String {
    // SAFETY: 指针来自 usage_core_*，未释放过。
    let text = unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned();
    unsafe { usage_core::ffi::usage_core_free(pointer) };
    text
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let path = args.next().expect("缺少数据库路径");
    let path = std::path::absolute(path).expect("数据库路径");
    let options = format!("{{\"dbPath\":{:?}}}", path.to_string_lossy());
    let options = CString::new(options).unwrap();
    let start = Instant::now();
    // SAFETY: 参数是有效的 C 字符串。
    let opened = reply(unsafe { usage_core::ffi::usage_core_open(options.as_ptr()) });
    eprintln!("open {opened} {:.2?}", start.elapsed());

    while let Some(command) = args.next() {
        let input = args
            .next_if(|next| next.starts_with('{'))
            .unwrap_or_else(|| "{}".into());
        let (name, input) = (
            CString::new(command.as_str()).unwrap(),
            CString::new(input).unwrap(),
        );
        let start = Instant::now();
        // SAFETY: 参数是有效的 C 字符串。
        let output =
            reply(unsafe { usage_core::ffi::usage_core_call(name.as_ptr(), input.as_ptr()) });
        eprintln!("{command} {:.2?}", start.elapsed());
        println!("{output}");
    }
}
