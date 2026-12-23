//! Sessions Helper 的 Windows 与 Linux 版。模块划分与各自的负责部分见 DESIGN.md 第 2 节与第 6 节。

pub mod alerts;
pub mod backup;
pub mod commands;
pub mod context;
pub mod contract;
pub mod demo;
pub mod files;
pub mod form;
pub mod i18n;
pub mod icons;
pub mod journal;
pub mod phone;
pub mod settings;
pub mod shell;
pub mod sources;
pub mod sys;
pub mod themes;
pub mod updates;
pub mod usage;
pub mod watch;

use context::App;
use files::Paths;
use shell::cli::Options;
use std::time::Duration;
use tauri::{Manager, RunEvent};

/// 编入应用的页面、图标与权限。只在此处展开一次，否则可执行文件中会有两份
fn assets() -> tauri::Context {
    tauri::generate_context!()
}

pub fn run() {
    let arguments = shell::cli::arguments(std::env::args());
    let options = Options::parse(arguments.iter().cloned());
    journal::start(if options.demo { None } else { shell::cli::paths().map(|paths| paths.data) });
    if let Some(code) = shell::cli::run(&arguments) {
        std::process::exit(code);
    }
    // 须在任何 TLS 连接之前。标为弃用是因为它不含抗量子算法；aws-lc-rs 在 Windows 上另需 C 与汇编的构建工具，因此仍用 ring
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let (events, received) = tokio::sync::mpsc::unbounded_channel();

    let mut builder = tauri::Builder::default();
    if !options.demo {
        // 须最先注册。后启动的转交参数后退出，由已在运行的打开主窗口；通知中的链接由 deep-link 处理
        let events = events.clone();
        builder = builder.plugin(tauri_plugin_single_instance::init(move |_, arguments, _| {
            shell::started_again(&arguments).map(|event| events.send(event));
        }));
        builder = builder.plugin(tauri_plugin_window_state::Builder::new().with_state_flags(shell::REMEMBERED).with_denylist(&[shell::PANEL]).build());
        // 只由 updates 调用；页面没有它的权限
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    let demo = options.demo;
    let mut context = assets();
    updates::package::configure(context.config_mut());
    let app = builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::Builder::new().arg("--background").build())
        .invoke_handler(tauri::generate_handler![
            commands::app::app_info,
            commands::app::app_ready,
            commands::app::app_quit,
            commands::app::link_open,
            commands::app::main_open,
            commands::app::navigation_get,
            commands::app::panel_get,
            commands::app::panel_resize,
            commands::app::panel_hide,
            commands::app::ui_get,
            commands::app::ui_set,
            commands::settings::settings_get,
            commands::settings::settings_form,
            commands::settings::settings_change,
            commands::settings::settings_choose,
            commands::settings::settings_export,
            commands::settings::settings_import,
            commands::settings::settings_reset,
            commands::theme::theme_get,
            commands::theme::theme_edit,
            commands::theme::theme_duplicate,
            commands::theme::theme_change,
            commands::theme::theme_delete,
            commands::theme::glass_block,
            commands::theme::icons_get,
            commands::sessions::sessions_get,
            commands::sessions::session_open,
            commands::sessions::cloud_open,
            commands::performance::performance_get,
            commands::performance::performance_watch,
            commands::performance::process_control,
            commands::usage::usage_status,
            commands::usage::usage_watch,
            commands::usage::usage_report,
            commands::usage::usage_requests,
            commands::usage::usage_sync,
            commands::usage::usage_rebuild_codex,
            commands::usage::usage_import_cc_switch,
            commands::usage::usage_adopt_cc_switch,
            commands::usage::usage_refresh_rates,
            commands::pricing::pricing_list,
            commands::pricing::pricing_save,
            commands::pricing::pricing_delete,
            commands::pricing::pricing_reload,
            commands::pricing::pricing_reveal,
            commands::pricing::catalog_get,
            commands::pricing::catalog_load,
            commands::pricing::catalog_search,
            commands::pricing::catalog_pick,
            commands::pricing::catalog_import,
            commands::pricing::catalog_configure,
            commands::pricing::catalog_sync,
            commands::phone::phone_get,
            commands::phone::phone_pair,
            commands::phone::phone_pair_end,
            commands::phone::phone_offer,
            commands::phone::phone_save_certificate,
            commands::phone::phone_rename,
            commands::phone::phone_remove,
            commands::phone::phone_sign_out,
            commands::phone::phone_firewall,
            commands::backup::backup_get,
            commands::backup::backup_refresh,
            commands::backup::backup_create,
            commands::backup::backup_restore,
            commands::backup::backup_reveal,
            commands::general::notify_get,
            commands::general::notify_settings,
            commands::general::notify_test,
            commands::general::sound_play,
            commands::general::login_item_get,
            commands::general::login_item_set,
            commands::general::data_folder_open,
            commands::updates::updates_get,
            commands::updates::updates_check,
            commands::updates::updates_install,
        ])
        .setup(move |tauri| {
            let handle = tauri.handle().clone();
            let (app, lock) = if options.shot.is_some() {
                (shell::shot::app(sys::connect(&handle, events.clone(), true), options.language), None)
            } else if demo {
                (App::demo(sys::connect(&handle, events.clone(), true)), None)
            } else {
                let resolver = tauri.path();
                let data = resolver.app_local_data_dir()?.join("data");
                // 更新后换不回原处、暂以留下的一份运行时，随附的内容也在那里
                let resources = updates::resources(&data).or_else(|| resolver.resource_dir().ok());
                let paths = Paths { data, phone: files::phone_pages(resources), home: resolver.home_dir()? };
                // 单实例插件在没有 D-Bus 时不起作用。恢复备份后重新启动时，须等先前的进程放开数据文件夹
                let Some(lock) = shell::instance::acquire(&paths.data, Duration::from_secs(10)) else { std::process::exit(0) };
                (App::start(sys::connect(&handle, events.clone(), false), paths), Some(lock))
            };
            tauri.manage(app.clone());
            app.shell.attach(&app, handle.clone(), received, lock);
            if options.shot.is_some() {
                shell::shot::start(&app, handle, &options);
            } else if demo {
                app.shell.open_all(&app);
            } else if !options.background || backup::restore::outcome().is_some() {
                app.shell.summon(&app);
            } else if options.minimized {
                app.shell.linger(&app);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let Some(app) = window.try_state::<App>() {
                app.shell.window_event(&app, window, event);
            }
        })
        .build(context)
        .expect("无法启动 Sessions Helper"); // 不译
    #[cfg(target_os = "macos")]
    let app = {
        // 在 macOS 上只供开发：不出现在程序坞，也不取得焦点
        let mut app = app;
        app.set_activation_policy(tauri::ActivationPolicy::Prohibited);
        app
    };
    app.run(|_, event| {
        // 窗口都已关闭不等于退出：应用留在托盘
        if let RunEvent::ExitRequested { code: None, api, .. } = event {
            api.prevent_exit();
        }
    });
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    /// 登记的命令、权限、页面一侧的类型与 commands.txt 一致
    #[test]
    fn commands_agree() {
        let list: Vec<&str> = include_str!("../commands.txt").lines().filter(|line| !line.is_empty()).collect();
        let all: BTreeSet<&str> = list.iter().copied().collect();
        assert_eq!(all.len(), list.len(), "commands.txt 中有重复");
        let handled: BTreeSet<&str> = include_str!("lib.rs").lines().filter_map(|line| line.trim().strip_prefix("commands::")?.strip_suffix(',')?.split("::").nth(1)).collect();
        assert_eq!(handled, all, "generate_handler!");
        let typed: BTreeSet<&str> = include_str!("../../src/api/commands.ts").lines().filter_map(|line| line.trim().split_once(": { args:").map(|(name, _)| name)).collect();
        assert_eq!(typed, all, "commands.ts");
        let allowed: BTreeSet<String> = include_str!("../permissions/windows.toml").split('"').filter_map(|part| part.strip_prefix("allow-")).map(|name| name.replace('-', "_")).collect();
        assert_eq!(allowed.iter().map(String::as_str).collect::<BTreeSet<_>>(), all, "permissions/windows.toml");
        // 更新只经由 updates_* 三个命令，页面没有插件自己的权限
        assert!([include_str!("../capabilities/main.json"), include_str!("../capabilities/panel.json"), include_str!("../permissions/windows.toml")].iter().all(|text| !text.contains("updater")));
    }
}
