//! 默认值，与 macOS 版的 `AppSettings`、`UsageSettings` 相同（由 fixtures/settings/defaults.json 核对）。

use crate::contract::*;
use std::collections::BTreeMap;

/// 文字大小的四档：小、标准、大、特大。各项另行修改后为“自定义”
pub const FONTS: [(&str, Fonts); 4] = [
    ("small", Fonts { body: 13, note: 11, figure: 17 }),
    ("standard", Fonts { body: 15, note: 13, figure: 20 }),
    ("large", Fonts { body: 17, note: 15, figure: 23 }),
    ("huge", Fonts { body: 20, note: 17, figure: 27 }),
];

pub fn defaults() -> AppSettings {
    let sound = || "default".to_string();
    AppSettings {
        appearance: Appearance {
            language: LanguageChoice::System,
            mode: AppearanceMode::System,
            theme: crate::themes::STANDARD.into(),
            accent: None,
            themes: vec![],
            glass: true,
            tint: 45,
            icons: BTreeMap::new(),
        },
        menu_bar: MenuBar { items: vec![MenuItem::Waiting, MenuItem::Sessions, MenuItem::Agents], style: MenuStyle::IconAndValue, hide_zero: true, symbols: BTreeMap::new() },
        panel: Panel { pages: vec![PanelPage::Sessions, PanelPage::Performance, PanelPage::Usage], opening_page: None, width: 560, maximum_height: 620, fonts: FONTS[1].1.clone(), refresh_seconds: 2 },
        sessions: SessionOptions {
            order: SessionOrder::State,
            show_idle: true,
            show_summary: true,
            show_today: true,
            show_model: true,
            show_effort: true,
            show_time: true,
            show_tags: true,
            show_commands: true,
            show_cloud: true,
            expand_workflows: false,
            quiet_minutes: 10,
            open_on_click: true,
            hidden: vec![],
        },
        tools: ToolOptions { claude: true, codex: true, antigravity: true, claude_folder: String::new() },
        alerts: Alerts {
            question: true,
            permission: true,
            waiting_delay: 2,
            repeat_minutes: 0,
            finished: true,
            minimum_run_minutes: 1,
            finished_ignores_commands: false,
            workflow_finished: false,
            limited: true,
            quiet: false,
            skip_when_frontmost: false,
            waiting_sound: sound(),
            finished_sound: sound(),
            performance_sound: sound(),
            quiet_hours: false,
            quiet_from: 23 * 60,
            quiet_to: 8 * 60,
            urgent_in_quiet_hours: true,
            muted: vec![],
        },
        watch: Watch {
            sample_seconds: 10,
            open_sample_seconds: 1,
            leak: Response::Notify,
            leak_growth_mb: 1024,
            leak_growth_percent: 50,
            leak_minutes: 5,
            leak_only_when_tight: true,
            leak_exhaust_minutes: 15,
            leftover: Response::Notify,
            leftover_minutes: 10,
            leftover_mb: 1024,
            leftover_only_when_tight: true,
            total_limit_gb: 0,
            session_limit_gb: 0,
            session_limit: Response::Notify,
            shortage: Response::Notify,
            critical_minimum_mb: 4096,
            cpu: Response::Notify,
            cpu_percent: 85,
            cpu_minutes: 5,
            gpu: Response::Ignore,
            gpu_percent: 90,
            gpu_minutes: 10,
            grace_seconds: 10,
            maximum_pauses: 5,
            maximum_terminations: 5,
            protected_processes: vec![],
            protected_sessions: vec![],
            log_count: 200,
        },
        backups: Backups { schedule: BackupSchedule::Off, folder: String::new(), keep: 10, settings: true, usage: true, history: true },
        phone: Phone { enabled: false, port: 8443, login_days: 30, can_change: true, notify: PhoneNotify::Always },
    }
}

pub fn usage_defaults() -> UsageSettings {
    UsageSettings {
        auto_sync: true,
        refresh_interval: 60,
        background_minutes: 10,
        retain_days: 30,
        currency: Currency::Usd,
        exchange_rates: BTreeMap::new(),
        rate_source: RateSource::Manual,
        auto_exchange_rates: BTreeMap::new(),
        rate_fetched_at: None,
        rate_provider: None,
        today_items: vec![TodayItem::Cost],
        trend_chart: TrendChart::Bar,
    }
}
