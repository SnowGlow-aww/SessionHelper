//! Linux 系统层中不依赖系统的部分：解读 `/proc` 的文字、由虚构的 `/proc` 得出各进程的情况、内存压力、登记文件、X11 协议与托盘图标。
//! 在 macOS 上同样可以运行，因此直接引入源文件；真实进程的测试在 `mod.rs`（由 `tests/processes.rs` 引入）。
#![cfg(unix)]

use sessions_helper::{contract, sys};

#[allow(dead_code)]
#[path = "../../src/sys/linux"]
mod linux {
    pub mod desktop;
    pub mod draw;
    pub mod gpu;
    pub mod parse;
    pub mod pressure;
    pub mod proc;
    pub mod x11;
}

mod machine;
mod texts;
