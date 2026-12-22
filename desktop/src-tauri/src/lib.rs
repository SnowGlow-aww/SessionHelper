//! Sessions Helper 的 Windows 与 Linux 版。模块划分与各自的负责部分见 DESIGN.md 第 2 节与第 6 节；
//! 尚未建立的模块在“契约”阶段以空实现加入。

pub mod contract;
pub mod sys;

pub fn run() {
    tauri::Builder::default().run(tauri::generate_context!()).expect("无法启动 Sessions Helper");
}
