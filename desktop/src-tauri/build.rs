fn main() {
    // 逐个登记后，命令只对 capabilities/ 中列明的窗口开放；不登记则对全部窗口开放
    println!("cargo:rerun-if-changed=commands.txt");
    let commands: Vec<&'static str> = include_str!("commands.txt").lines().filter(|line| !line.is_empty()).collect();
    let commands: &'static [&'static str] = commands.leak();
    let manifest = tauri_build::AppManifest::new().commands(commands);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("tauri-build");
}
