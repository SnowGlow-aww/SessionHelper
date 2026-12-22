//! 以真实进程核对系统层与看护（DESIGN.md 第 5.2 节），只操作测试自己启动的进程：
//!
//! ```sh
//! cargo test --features process-tests --test processes -- --test-threads=1
//! ```
//!
//! 由“watch”部分实现；各系统特有的放在 linux/ 与 windows/ 中，由相应的部分实现。
#![cfg(feature = "process-tests")]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;
