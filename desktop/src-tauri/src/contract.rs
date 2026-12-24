//! Rust 与 React 之间传递的全部类型，也是各模块共用的领域类型。
//!
//! 这是唯一的定义：`src/api/types.ts` 由本文件经 ts-rs 生成（`npm run types`），不可手改；CI 核对两者一致。
//! 约定：字段名在 JSON 中为 camelCase；时刻一律为自 1970 年起的毫秒数，时长的单位写在字段说明中；
//! 金额一律为美元，由界面按 `Money` 换算（另有说明的除外）；`Option` 在 JSON 中为 null，注明“可省略”的则不写出。
//! 只在 Rust 内使用的字段标 `#[serde(skip)]`，不会发给页面，如会话的链接。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

/// 自 1970 年起的毫秒数
pub type Millis = i64;

macro_rules! wire {
    ($($(#[$m:meta])* pub $kind:ident $name:ident $body:tt)*) => {$(
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export, export_to = "types.ts")]
        $(#[$m])*
        pub $kind $name $body
    )*};
}

/// 只有名称的枚举：可比较、可作键
macro_rules! names {
    ($($(#[$m:meta])* pub enum $name:ident $body:tt)*) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export, export_to = "types.ts")]
        $(#[$m])*
        pub enum $name $body
    )*};
}

// ───────────── 通用 ─────────────

names! {
    /// 出错的类别。文字见 ErrorInfo::message，已按界面语言写好
    pub enum ErrorCode {
        /// 设置中不允许
        Locked,
        /// 没有此项（设置、进程、会话、备份……）
        NotFound,
        /// 目前不可用或不可更改
        Disabled,
        /// 参数或取值无效
        Invalid,
        /// 同类操作正在进行
        Busy,
        /// 本系统不支持
        Unsupported,
        /// 系统拒绝访问
        Denied,
        Io,
        Network,
        Internal,
    }

    /// 需要用户在系统对话框中选择的操作的结果
    pub enum Outcome { Done, Cancelled }
}

wire! {
    pub struct ErrorInfo { pub code: ErrorCode, pub message: String }
}

// ───────────── 应用与窗口 ─────────────

names! {
    pub enum Platform { Windows, Linux, Other }

    /// 主窗口的各页，与 macOS 版的 MainPage 相同
    pub enum MainPage { Usage, Pricing, Theme, MenuBar, Panel, Sessions, Alerts, Performance, UsageSettings, Phone, Backup, General }

    pub enum PanelPage { Sessions, Performance, Usage }

    /// 除 Antigravity 在用量统计中为 agy 以外，取值与用量统计的应用标识一致
    pub enum Tool { Claude, Codex, Antigravity, Opencode, Pi, Dsh, Ftai, Grokbuild }

    pub enum TrayKind {
        /// 图标可点按，面板贴近图标打开
        Click,
        /// 点按只出现菜单，面板由菜单打开
        Menu,
        /// 没有托盘
        None,
    }

    /// 应用中固定的外部地址；页面不能打开其他地址
    pub enum LinkTarget { Repository, Download, RateProvider, ModelsDev, ModelInfoDev, CcBy }
}

wire! {
    pub struct AppInfo {
        pub version: String,
        pub platform: Platform,
        /// 设备的名称，用于“在 {0} 上”一类文字
        pub device: String,
        pub cores: u32,
        /// 物理内存（字节）
        pub memory: u64,
        pub demo: bool,
        pub abilities: Abilities,
    }

    /// 本机此刻能做到的。做不到的功能由界面隐藏或停用并说明，不假装支持
    pub struct Abilities {
        pub tray: TrayKind,
        /// 能暂停进程，且应用意外退出后仍能恢复
        pub pause: bool,
        /// 能识别会话执行的命令；为假时不提供自动干预
        pub intervene: bool,
        /// 结束进程时先请求退出；为假则为直接结束
        pub graceful: bool,
        pub gpu: bool,
        /// 能得知前台是哪个应用
        pub frontmost: bool,
        /// 能读到 Claude 桌面应用的云端会话
        pub cloud: bool,
        /// 能打开会话链接的工具
        pub links: Vec<Tool>,
    }

    pub struct Navigation {
        pub page: MainPage,
        /// 用量页只看的会话
        pub session: Option<String>,
        /// 每次由别处要求打开时加一
        pub request: u32,
    }

    pub struct PanelState {
        pub visible: bool,
        /// 本次打开应显示的页；null 为上次所在的页
        pub page: Option<PanelPage>,
        /// 所在屏幕允许的最大高度（CSS 像素）
        pub limit: u32,
    }

    /// 界面记住的选择，存于 ui.json，不随设置导出
    pub struct UiState {
        pub panel_page: PanelPage,
        pub window_page: MainPage,
        pub performance_order: PerformanceOrder,
        pub usage_range: UsageRange,
        pub usage_metric: UsageMetric,
        pub panel_range: UsageRange,
        pub panel_metric: UsageMetric,
        pub more_metrics: bool,
        pub listing: UsageListing,
        pub request_columns: Vec<RequestColumn>,
        /// 20、50、100 或 200
        pub request_page_size: u32,
    }

    /// 只写要改的项
    #[derive(Default)]
    #[serde(default)]
    pub struct UiPatch {
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub panel_page: Option<PanelPage>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub window_page: Option<MainPage>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub performance_order: Option<PerformanceOrder>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub usage_range: Option<UsageRange>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub usage_metric: Option<UsageMetric>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub panel_range: Option<UsageRange>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub panel_metric: Option<UsageMetric>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub more_metrics: Option<bool>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub listing: Option<UsageListing>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub request_columns: Option<Vec<RequestColumn>>,
        #[ts(optional)] #[serde(skip_serializing_if = "Option::is_none")] pub request_page_size: Option<u32>,
    }
}

// ───────────── 设置（与 macOS 版的 AppSettings、UsageSettings 逐字段相同，见 DESIGN.md 第 4 节） ─────────────

names! {
    pub enum LanguageChoice { System, #[serde(rename = "zh-Hans")] Chinese, #[serde(rename = "en")] English }
    pub enum Language { #[serde(rename = "zh-Hans")] Chinese, #[serde(rename = "en")] English }
    pub enum AppearanceMode { System, Light, Dark }
    pub enum MenuItem { Waiting, Sessions, Agents, Workflows, Cpu, Memory, Gpu, TodayCost, TodayTokens }
    pub enum MenuStyle { IconAndValue, ValueOnly }
    pub enum SessionOrder { State, Name, Agents, Recent }
    pub enum Response { Ignore, Notify, Pause, Terminate }
    pub enum BackupSchedule { Off, Hourly, Daily, Weekly }
    pub enum PhoneNotify { Always, Away, Off }
    /// 自动更新：安装、仅提醒、不检查
    pub enum UpdateMode { Install, Notify, Off }
    pub enum Currency {
        #[serde(rename = "USD")] Usd, #[serde(rename = "CNY")] Cny, #[serde(rename = "EUR")] Eur, #[serde(rename = "JPY")] Jpy,
        #[serde(rename = "TWD")] Twd, #[serde(rename = "TRY")] Try, #[serde(rename = "KRW")] Krw, #[serde(rename = "THB")] Thb,
    }
    pub enum RateSource { Auto, Manual }
    pub enum TrendChart { Bar, Area }
    pub enum TodayItem { Cost, Tokens, Requests, HitRate }
}

wire! {
    pub struct AppSettings {
        pub appearance: Appearance,
        pub menu_bar: MenuBar,
        pub panel: Panel,
        pub sessions: SessionOptions,
        pub tools: ToolOptions,
        pub alerts: Alerts,
        pub watch: Watch,
        pub backups: Backups,
        pub phone: Phone,
        pub updates: Updates,
    }

    pub struct Appearance {
        pub language: LanguageChoice,
        pub mode: AppearanceMode,
        /// 主题的 id
        pub theme: String,
        /// 强调色；没有时可省略，采用主题自带的
        #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] pub accent: Option<String>,
        pub themes: Vec<Theme>,
        pub glass: bool,
        /// 玻璃之下底色的浓度，0–100
        pub tint: i32,
        /// 图标名称（claude、codex、agy）→ builtin 或 base64 的 PNG
        pub icons: BTreeMap<String, String>,
    }

    pub struct MenuBar {
        pub items: Vec<MenuItem>,
        pub style: MenuStyle,
        pub hide_zero: bool,
        /// macOS 版自选的 SF Symbols 名称；桌面版不使用，导入后原样保留
        pub symbols: BTreeMap<String, String>,
    }

    pub struct Fonts { pub body: i32, pub note: i32, pub figure: i32 }

    pub struct Panel {
        pub pages: Vec<PanelPage>,
        /// 可省略；没有时为上次所在的页
        #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] pub opening_page: Option<PanelPage>,
        pub width: i32,
        pub maximum_height: i32,
        pub fonts: Fonts,
        pub refresh_seconds: i32,
    }

    pub struct SessionOptions {
        pub order: SessionOrder,
        pub show_idle: bool,
        pub show_summary: bool,
        pub show_today: bool,
        pub show_model: bool,
        pub show_effort: bool,
        pub show_time: bool,
        pub show_tags: bool,
        pub show_commands: bool,
        pub show_cloud: bool,
        pub expand_workflows: bool,
        /// 分钟；0 为不标明
        pub quiet_minutes: i32,
        pub open_on_click: bool,
        pub hidden: Vec<String>,
    }

    pub struct ToolOptions {
        pub claude: bool,
        pub codex: bool,
        pub antigravity: bool,
        pub grokbuild: bool,
        pub opencode: bool,
        pub pi: bool,
        pub dsh: bool,
        pub ftai: bool,
        pub claude_folder: String,
    }

    pub struct Alerts {
        pub question: bool,
        pub permission: bool,
        pub waiting_delay: i32,
        pub repeat_minutes: i32,
        pub finished: bool,
        pub minimum_run_minutes: i32,
        pub finished_ignores_commands: bool,
        pub workflow_finished: bool,
        pub limited: bool,
        pub quiet: bool,
        pub skip_when_frontmost: bool,
        /// default 为系统默认，空为无声，其余为 NotifyState::sounds 中的名称；不认识的按系统默认
        pub waiting_sound: String,
        pub finished_sound: String,
        pub performance_sound: String,
        pub quiet_hours: bool,
        pub quiet_from: i32,
        pub quiet_to: i32,
        pub urgent_in_quiet_hours: bool,
        pub muted: Vec<String>,
    }

    pub struct Watch {
        pub sample_seconds: i32,
        pub open_sample_seconds: i32,
        pub leak: Response,
        #[serde(rename = "leakGrowthMB")] pub leak_growth_mb: i32,
        pub leak_growth_percent: i32,
        pub leak_minutes: i32,
        pub leak_only_when_tight: bool,
        pub leak_exhaust_minutes: i32,
        pub leftover: Response,
        pub leftover_minutes: i32,
        #[serde(rename = "leftoverMB")] pub leftover_mb: i32,
        pub leftover_only_when_tight: bool,
        #[serde(rename = "totalLimitGB")] pub total_limit_gb: i32,
        #[serde(rename = "sessionLimitGB")] pub session_limit_gb: i32,
        pub session_limit: Response,
        pub shortage: Response,
        #[serde(rename = "criticalMinimumMB")] pub critical_minimum_mb: i32,
        pub cpu: Response,
        pub cpu_percent: i32,
        pub cpu_minutes: i32,
        pub gpu: Response,
        pub gpu_percent: i32,
        pub gpu_minutes: i32,
        pub grace_seconds: i32,
        pub maximum_pauses: i32,
        pub maximum_terminations: i32,
        pub protected_processes: Vec<String>,
        pub protected_sessions: Vec<String>,
        pub log_count: i32,
    }

    pub struct Backups { pub schedule: BackupSchedule, pub folder: String, pub keep: i32, pub settings: bool, pub usage: bool, pub history: bool }

    pub struct Phone { pub enabled: bool, pub port: i32, pub login_days: i32, pub can_change: bool, pub notify: PhoneNotify }

    pub struct Updates { pub mode: UpdateMode }

    pub struct UsageSettings {
        pub auto_sync: bool,
        pub refresh_interval: i32,
        pub background_minutes: i32,
        pub retain_days: i32,
        pub currency: Currency,
        pub exchange_rates: BTreeMap<String, f64>,
        pub rate_source: RateSource,
        pub auto_exchange_rates: BTreeMap<String, f64>,
        /// 与 macOS 版的文件一致：自 2001 年起的**秒**数，不是毫秒。界面请用 UsageStatus::rate；可省略
        #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] pub rate_fetched_at: Option<f64>,
        /// 可省略
        #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] pub rate_provider: Option<String>,
        pub today_items: Vec<TodayItem>,
        pub trend_chart: TrendChart,
    }

    pub struct SettingsState {
        /// 每次更改加一；手机所作的更改同样计入
        pub revision: u32,
        pub app: AppSettings,
        pub usage: UsageSettings,
        /// 按设置与系统语言得出的界面语言
        pub language: Language,
    }

    /// notes 为没有照搬的项，如本机不存在的文件夹
    pub struct ImportResult { pub outcome: Outcome, pub notes: Vec<String> }
}

// ───────────── 设置清单：桌面的设置页与手机的设置页共用 ─────────────

wire! {
    /// 手机的 GET /api/settings 返回同一结构（见 DESIGN.md 第 2.5 节）
    pub struct Form { pub can_change: bool, pub sections: Vec<FormSection> }

    pub struct FormSection { pub id: String, pub title: String, pub summary: String, pub groups: Vec<FormGroup> }

    pub struct FormGroup { pub title: Option<String>, pub note: Option<String>, pub items: Vec<FormItem> }

    pub struct FormItem {
        pub path: String,
        pub title: String,
        pub value: FormValue,
        pub enabled: bool,
        /// 说明；可省略
        #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] pub note: Option<String>,
        /// 说明常驻显示，不收进问号；为假时省略
        #[ts(optional, as = "Option<bool>")] #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub pinned: bool,
        #[serde(flatten)] pub kind: FormKind,
    }

    /// 设置项的值。写回时 Rust 端按 kind 核对类型与范围，真假、数字与文字不互相代替
    #[serde(untagged)]
    pub enum FormValue { Flag(bool), Whole(i64), Real(f64), Text(String), List(Vec<String>), Empty(()) }

    pub struct Choice { pub value: String, pub title: String }

    pub struct ThemeChoice { pub value: String, pub title: String, pub light: Swatch, pub dark: Swatch }

    pub struct Swatch { pub ground: String, pub surface: String, pub text: String, pub secondary: String, pub accent: String }

    #[serde(tag = "kind", rename_all_fields = "camelCase")]
    pub enum FormKind {
        Toggle,
        Number { min: i32, max: i32, step: i32, unit: String, #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] zero: Option<String> },
        Choice { options: Vec<Choice> },
        /// 1 美元折合多少，可带小数
        Rate { unit: String },
        /// 可选择、可调整顺序
        Order { options: Vec<Choice>, minimum: u32, #[ts(optional)] #[serde(default, skip_serializing_if = "Option::is_none")] maximum: Option<u32> },
        /// 每行一个的名称
        Names,
        /// 零点起的分钟数
        Time,
        /// 值为 null 时采用 fallback
        Color { fallback: String },
        /// 值为 app、builtin、custom；写入时可为 data:image/… 的图片
        Icon { tool: String, look: IconLook, options: Vec<Choice> },
        Theme { options: Vec<ThemeChoice> },
        /// 以下两种只出现在桌面。文件夹：以 settings_choose 选取，也可直接填写
        Folder { placeholder: String },
        /// 由 React 按名称放入的部件，其值与标题不使用
        Slot { slot: FormSlot },
    }
}

names! {
    pub enum FormSlot { NotifyStatus, ThemeActions, ThemeEditor, UsageActions, RateStatus, PhoneStatus, PhoneDevices, BackupActions, BackupItems, LoginItem, Updates, SettingsFile, DataFolder, About }
}

// ───────────── 主题与图标 ─────────────

names! {
    pub enum Side { Light, Dark }
    pub enum Slot { Ground, Surface, Text, Secondary, Tertiary, Line, Track, Selection, Accent, AccentText, Running, Background, Waiting, Idle }

    /// 开启了液态玻璃而没有使用的原因
    pub enum GlassBlock { Transparency, Contrast, Webgl2, Slow }

    pub enum IconLook {
        /// 自带底色与外形的图片
        Picture,
        /// 单色，随明暗反色
        Mono,
        /// 彩色线条
        Color,
    }
}

wire! {
    pub struct Palette {
        pub ground: String, pub surface: String, pub text: String, pub secondary: String, pub tertiary: String, pub line: String, pub track: String,
        pub selection: String, pub accent: String, pub accent_text: String, pub running: String, pub background: String, pub waiting: String, pub idle: String,
    }

    pub struct Theme { pub id: String, pub name: String, pub light: Palette, pub dark: Palette, pub corner: i32 }

    /// 当前外观，已应用强调色
    pub struct ThemeState {
        pub mode: AppearanceMode,
        /// CSS 变量名（不含 --）→ 颜色；名称见 DESIGN.md 第 7.1 节，与手机的 /theme.css 相同
        pub light: BTreeMap<String, String>,
        pub dark: BTreeMap<String, String>,
        /// 区分模型的颜色，按 color 序号循环取用
        pub series: Series,
        pub corner: i32,
        pub fonts: Fonts,
        pub glass: GlassState,
    }

    pub struct Series { pub light: Vec<String>, pub dark: Vec<String> }

    pub struct GlassState { pub wanted: bool, pub tint: i32, pub blocked: Option<GlassBlock> }

    pub struct ThemeEditor { pub id: String, pub name: String, pub corner: i32, pub light: Vec<SlotValue>, pub dark: Vec<SlotValue> }

    /// warning 为对比度不足的提示
    pub struct SlotValue { pub slot: Slot, pub title: String, pub value: String, pub warning: Option<String> }

    #[serde(tag = "kind")]
    pub enum ThemeChange { Name { name: String }, Corner { corner: i32 }, Color { side: Side, slot: Slot, value: String } }

    /// key 为 ToolIcons 中的名称；src 为 data: 地址
    pub struct ToolIcon { pub key: String, pub look: IconLook, pub src: String }
}

// ───────────── 会话 ─────────────

names! {
    pub enum Activity { Busy, Waiting, Background, Idle, Other }
    pub enum WaitReason { Question, Permission, Other }
    /// 代理怎样结束。Limited 为请求出错（多为达到用量上限）而停下，等待重试
    pub enum Ending { Done, Failed, Limited }
}

wire! {
    pub struct ModelUse {
        /// 工具给出的原名；null 为未知
        pub model: Option<String>,
        pub effort: Option<String>,
        /// 供显示的名称；未知为“—”
        pub model_name: String,
        pub effort_name: String,
        /// Series 中的序号，运行期间不变
        pub color: u32,
    }

    pub struct UseCount { pub usage: ModelUse, pub count: u32 }

    pub struct Agent {
        pub id: String,
        pub title: String,
        pub phase: Option<String>,
        pub usage: ModelUse,
        pub started_at: Option<Millis>,
        pub last_activity: Option<Millis>,
        pub parent: Option<String>,
        pub depth: u32,
        /// null 为正在运行。只有 workflow 会列出已结束的代理
        pub outcome: Option<Ending>,
        pub ended_at: Option<Millis>,
    }

    pub struct Workflow {
        pub id: String,
        pub name: String,
        /// 已启动的全部代理，按启动的次序；包括已结束的
        pub agents: Vec<Agent>,
        pub finished: u32,
        pub failed: u32,
        /// 因请求出错停下、等待重试的
        pub limited: u32,
        pub started_at: Option<Millis>,
        pub uses: Vec<UseCount>,
    }

    pub struct CloudTask { pub id: String, pub title: String, pub state: Option<Activity>, pub label: String }

    pub struct Session {
        pub id: String,
        pub tool: Tool,
        pub pid: u32,
        /// 显示的名称，没有名称的已译
        pub name: String,
        /// 名称的中文原文：匹配隐藏、静音与不干预的名单，以及写入记录，均以此为准（见 DESIGN.md 第 2.6 节）
        #[serde(skip)] #[ts(skip)] pub raw_name: String,
        pub state: Activity,
        /// 状态的文字，已译；Other 时为工具给出的原文
        pub label: String,
        pub state_since: Option<Millis>,
        pub usage: ModelUse,
        pub ultracode: bool,
        /// 回复结束后仍在执行的命令数，其中监听端口的为 services
        pub commands: u32,
        pub services: u32,
        pub reason: Option<WaitReason>,
        /// 可在对应应用中打开
        pub openable: bool,
        pub workflows: Vec<Workflow>,
        pub agents: Vec<Agent>,
        pub cloud: Vec<CloudTask>,
        /// 会话进程。只在 Rust 内使用
        #[serde(skip)] #[ts(skip)] pub process: Option<ProcessKey>,
        #[serde(skip)] #[ts(skip)] pub link: Option<String>,
        /// 工具给出的等待原因原文，用于区分前后两次等待
        #[serde(skip)] #[ts(skip)] pub waiting_for: Option<String>,
    }

    pub struct SessionsSummary {
        pub agents: u32,
        pub workflows: u32,
        /// 非空闲且非等待
        pub running: u32,
        pub open: u32,
        /// 等待处理的会话名称
        pub waiting: Vec<String>,
        pub uses: Vec<UseCount>,
    }

    pub struct SessionsState {
        pub revision: u32,
        /// 首次扫描完成之前为假
        pub loaded: bool,
        pub summary: SessionsSummary,
        /// 已按设置排序并去掉隐藏的；是否显示空闲由界面按设置决定
        pub sessions: Vec<Session>,
    }
}

// ───────────── 性能 ─────────────

/// 进程的唯一标识。started 为系统给出的原始值（Linux 为开机后的滴答数，Windows 为 FILETIME），
/// 超出 JavaScript 能准确表示的整数，因此在 JSON 中为字符串。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export, export_to = "types.ts")]
pub struct ProcessKey {
    pub pid: u32,
    #[serde(with = "text")]
    #[ts(type = "string")]
    pub started: u64,
}

mod text {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(value: &u64, s: S) -> Result<S::Ok, S::Error> { s.collect_str(value) }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> { String::deserialize(d)?.parse().map_err(D::Error::custom) }
}

names! {
    pub enum PerformanceOrder { Cpu, Memory, Gpu }
    pub enum PressureLevel { Normal, Warning, Critical }
    pub enum ProcessAction { Pause, Resume, Terminate }
    /// LowerPriority 只见于早先版本留下的记录，不再执行
    pub enum InterventionKind { LowerPriority, Pause, Resume, Terminate }
}

wire! {
    /// cpu 与 gpu 为百分比，cpu 以一个核心为 100；gpu 取不到时为 null
    pub struct Figures { pub cpu: f64, pub memory: u64, pub gpu: Option<f64> }

    pub struct Process {
        pub key: ProcessKey,
        pub name: String,
        pub figures: Figures,
        /// 会话为执行命令启动的；只有这样的进程才能操作
        pub is_command: bool,
        pub paused: bool,
    }

    pub struct PerformanceRow {
        pub id: String,
        pub name: String,
        /// “已关闭的会话”一行为 claude
        pub tool: Tool,
        pub figures: Figures,
        /// 占用最多的至多 8 个
        pub processes: Vec<Process>,
        pub others: u32,
        pub other_figures: Figures,
    }

    pub struct Pressure {
        pub level: PressureLevel,
        pub percent: u32,
        /// 例如“内存压力 18%”；偏高或告急时一并注明
        pub text: String,
    }

    pub struct PausedItem {
        pub id: String,
        pub process: String,
        pub count: u32,
        pub session: String,
        pub memory: u64,
        pub at: Millis,
        pub reason: String,
        /// 预定结束的时刻；null 为不结束
        pub ends_at: Option<Millis>,
    }

    pub struct Intervention {
        pub id: String,
        pub at: Millis,
        pub kind: InterventionKind,
        /// 例如“已暂停 node（3 个进程） · 文档站改版”
        pub title: String,
        pub session: String,
        pub memory: u64,
        pub reason: String,
        pub automatic: bool,
    }

    pub struct PerformanceState {
        pub revision: u32,
        /// 取得两次采样后为真；此前没有 CPU 与 GPU
        pub measured: bool,
        pub total: Figures,
        pub cores: u32,
        pub memory: u64,
        pub swap: u64,
        pub pressure: Pressure,
        /// 未排序
        pub rows: Vec<PerformanceRow>,
        pub paused: Vec<PausedItem>,
        /// 新的在前
        pub history: Vec<Intervention>,
    }

    #[serde(tag = "kind")]
    pub enum ProcessTarget { Process { key: ProcessKey }, Paused { id: String } }

    /// done 少于 total 时 message 为原因
    pub struct ControlResult { pub done: u32, pub total: u32, pub message: Option<String> }
}

// ───────────── 用量 ─────────────

names! {
    pub enum UsageMetric { Tokens, Cost, Requests, HitRate, Speed, FirstToken, Duration }
    pub enum UsageListing { Models, Tools, Sessions, Requests }
    pub enum BarUnit { Hour, Day, Week, Month }
    pub enum RequestColumn { Time, App, Model, Effort, Cost, Input, Output, CacheRead, CacheWrite, Speed, FirstToken, Duration, Status }
    pub enum UsageJob { Rebuild, Import, Rates }
}

wire! {
    #[serde(tag = "kind", rename_all_fields = "camelCase")]
    pub enum UsageRange {
        Today, Day, Week, TwoWeeks, Month, All,
        /// to 为 null 时截至当前时间
        Custom { from: Millis, to: Option<Millis> },
    }

    pub struct UsageQuery {
        pub range: UsageRange,
        /// 只看某个工具，取值同核心库的 appType
        pub app: Option<String>,
        /// 只看某个会话
        pub session: Option<String>,
        /// 决定分段图、图例与各模型的次序；合计与各行的数值不受影响
        pub metric: UsageMetric,
        /// 面板使用：不取工具与会话两张表
        pub compact: bool,
    }

    /// speed 为 tok/s，firstToken 与 duration 为秒；estimated 为由日志时间推算，samples 为所依据的请求数
    pub struct Timing { pub speed: Option<f64>, pub first_token: Option<f64>, pub duration: Option<f64>, pub estimated: bool, pub samples: u64 }

    /// 一行或合计的数值
    pub struct UsageFigures {
        pub tokens: u64,
        pub cost: f64,
        pub requests: u64,
        /// 0–1；没有可缓存的输入时为 null
        pub hit_rate: Option<f64>,
        /// 占所选范围内 Tokens 的比例，0–1，与指标无关
        pub share: f64,
        pub timing: Timing,
    }

    /// 合计的 Token 构成：新增输入、输出、缓存写入、缓存命中
    pub struct TokenParts { pub fresh: u64, pub output: u64, pub written: u64, pub cached: u64 }

    pub struct UsageBar {
        /// 该段的开始
        pub at: Millis,
        pub label: String,
        pub title: String,
        /// 与 groups 次序一致。费用已换算为显示币种；不能相加的指标为空
        pub values: Vec<f64>,
        /// 不能相加的指标在该段的值；没有数据为 null
        pub ratio: Option<f64>,
    }

    /// share 为图例中的占比，按所选指标；不能相加的指标没有图例，按 Tokens
    pub struct UsageGroup { pub name: String, pub color: u32, pub share: f64 }

    pub struct Tick { pub value: f64, pub label: String }

    pub struct UsageEffort { pub effort: Option<String>, pub figures: UsageFigures, pub unpriced: bool }

    pub struct UsageModelRow { pub app: String, pub model: String, pub name: String, pub color: u32, pub figures: UsageFigures, pub unpriced: bool, pub efforts: Vec<UsageEffort> }

    pub struct UsageToolRow { pub app: String, pub name: String, pub figures: UsageFigures }

    pub struct UsageSessionRow {
        pub id: String,
        pub app: String,
        pub name: String,
        /// 名称取自记录；为假时 name 是“未命名会话 · 月日”
        pub named: bool,
        pub openable: bool,
        pub first_at: Millis,
        pub last_at: Millis,
        pub figures: UsageFigures,
    }

    pub struct AppName { pub app: String, pub name: String }

    pub struct UsageReport {
        /// 所依据的 UsageStatus::revision
        pub revision: u32,
        pub query: UsageQuery,
        pub start: Millis,
        pub end: Millis,
        pub totals: UsageFigures,
        pub parts: TokenParts,
        /// 与上一时段的比较，已写成文字
        pub comparison: Option<String>,
        pub unit: BarUnit,
        /// 指标可以相加：画堆叠柱；否则为一条线
        pub additive: bool,
        pub groups: Vec<UsageGroup>,
        pub bars: Vec<UsageBar>,
        /// 数值与 bars 的单位相同
        pub ticks: Vec<Tick>,
        pub models: Vec<UsageModelRow>,
        pub tools: Vec<UsageToolRow>,
        pub sessions: Vec<UsageSessionRow>,
        /// 已并入每日合计、无法归到会话的部分
        pub older: Option<UsageFigures>,
        /// 有用量的工具，用于筛选
        pub apps: Vec<AppName>,
        /// 请求明细的条数
        pub logged: u64,
        /// 有用量而没有价格的模型
        pub unpriced: Vec<String>,
        /// 选中的会话；不在范围内时为 null，query.session 随之清除
        pub selected: Option<UsageSessionRow>,
    }

    pub struct RequestCosts { pub input: f64, pub output: f64, pub cache_read: f64, pub cache_write: f64, pub total: f64 }

    pub struct RequestRow {
        pub id: String,
        pub at: Millis,
        pub app: String,
        pub app_name: String,
        pub model: String,
        pub model_name: String,
        /// 与 model 不同时才有
        pub request_model: Option<String>,
        pub effort: Option<String>,
        /// 加价档位，已译
        pub tiers: Vec<String>,
        pub multiplier: f64,
        pub fresh: u64,
        pub output: u64,
        pub cache_read: u64,
        pub cache_write: u64,
        pub costs: RequestCosts,
        pub unpriced: bool,
        pub timing: Timing,
        pub status: u32,
        pub error: Option<String>,
    }

    /// page 从 0 起
    pub struct RequestPage { pub rows: Vec<RequestRow>, pub total: u64, pub page: u32, pub page_size: u32 }

    /// 换算与写法：先乘以 rate，再按 fewer_digits 减少小数位
    pub struct Money { pub currency: Currency, pub symbol: String, pub rate: f64, pub fewer_digits: u32 }

    pub struct SyncReport { pub imported: u32, pub skipped: u32, pub files: u32, pub duplicates: u32, pub deferred: u32, pub errors: Vec<String> }

    pub struct RateStatus { pub fetched_at: Option<Millis>, pub provider: Option<String>, pub problem: Option<String> }

    pub struct UsageStatus {
        /// 数据、价格、币种或汇率改变时加一，界面据此重新取数
        pub revision: u32,
        /// 数据库可用
        pub available: bool,
        /// 尚未有任何数据，正在首次扫描
        pub first_scan: bool,
        pub syncing: bool,
        pub last_sync: Option<Millis>,
        pub last_result: Option<SyncReport>,
        pub problem: Option<String>,
        pub job: Option<UsageJob>,
        pub money: Money,
        pub rate: RateStatus,
        /// 面板标题旁的今日用量，已写成文字；设置中不显示时为空
        pub today: Vec<String>,
        /// 本机有 CC Switch 的数据
        pub cc_switch: bool,
    }

    /// offer 为沿用 CC Switch 的显示设置后会改变的项，空为没有不同
    pub struct CcSwitchResult { pub requests: u32, pub days: u32, pub pricing: u32, pub files: u32, pub offer: Vec<String> }
}

// ───────────── 定价 ─────────────

names! {
    pub enum CatalogSource { #[serde(rename = "models.dev")] ModelsDev, #[serde(rename = "modelinfo.dev")] ModelInfoDev }
    /// 导入一次，或选择自动同步的模型
    pub enum CatalogPurpose { Import, Select }
}

wire! {
    /// 单价为每百万 Token 的美元数，十进制文字
    pub struct PricingRow { pub id: String, pub name: String, pub input: String, pub output: String, pub cache_read: String, pub cache_write: String }

    pub struct PricingTable {
        pub rows: Vec<PricingRow>,
        /// 有用量而没有价格的模型，用量多的在前
        pub unpriced: Vec<UnpricedModel>,
        /// model-pricing.json 的位置，家目录写作 ~
        pub file: String,
    }

    pub struct UnpricedModel { pub model: String, pub name: String, pub tokens: u64 }

    pub struct CatalogConfig {
        pub source: CatalogSource,
        pub auto_sync: bool,
        pub include_common: bool,
        pub selected: Vec<String>,
        /// 取消勾选的常用模型
        pub excluded: Vec<String>,
    }

    pub struct CatalogState {
        pub config: CatalogConfig,
        pub last_sync: Option<Millis>,
        /// 上次自动同步失败的原因；载入目录失败时由 catalog_load 抛出
        pub problem: Option<String>,
        pub loading: bool,
        /// 正在同步
        pub syncing: bool,
        /// 已载入的条数；0 为尚未载入
        pub count: u32,
    }

    pub struct CatalogQuery {
        pub text: String,
        pub provider: Option<String>,
        pub purpose: CatalogPurpose,
        /// 选择对话框中尚未保存的勾选；null 为以已保存的为准
        pub draft: Option<CatalogConfig>,
    }

    pub struct CatalogEntry {
        pub key: String,
        pub provider: String,
        /// 写入价格表时的 ID
        pub id: String,
        pub model: String,
        pub name: String,
        pub released: String,
        pub input: String,
        pub output: String,
        /// null 为目录没有公布，不是免费
        pub cache_read: Option<String>,
        pub cache_write: Option<String>,
        /// 属于“常用模型”
        pub common: bool,
        /// 按 draft 或已保存的设置，会随自动同步更新
        pub synced: bool,
    }

    /// entries 只是前若干条，total 为符合条件的总数；selected 为会随自动同步更新的模型数，common 为“常用模型”的数量
    pub struct CatalogPage { pub total: u32, pub entries: Vec<CatalogEntry>, pub providers: Vec<Choice>, pub selected: u32, pub common: u32 }

    /// 在选择对话框中的一次勾选。All 与 None 作用于全部符合条件的，不限于已列出的
    #[serde(tag = "kind")]
    pub enum CatalogPick { Toggle { key: String }, All { query: CatalogQuery }, None { query: CatalogQuery } }

    /// checked 为检查的模型数，changed 为价格有变化的；目录已更换而没有写入时均为 0
    pub struct CatalogSyncResult { pub checked: u32, pub changed: u32 }
}

// ───────────── 手机访问 ─────────────

names! {
    pub enum ServiceStatus { Off, Starting, Running, Failed }
    pub enum FirewallState { Unknown, Open, Blocked }
}

wire! {
    pub struct PhoneDevice {
        pub id: String,
        pub name: String,
        /// 登记时本机的名称；与 PhoneState::host 不同的，须改回原名或重新添加
        pub host: String,
        pub added: Millis,
        pub last_used: Option<Millis>,
        /// 已开启通知
        pub receives: bool,
    }

    /// 二维码：path 为 SVG 路径，坐标以格为单位，边长 size（含四周空白）
    pub struct QrCode { pub text: String, pub path: String, pub size: u32 }

    pub struct Pairing { pub code: QrCode, pub expires: Millis }

    pub struct CertificateOffer { pub status: ServiceStatus, pub problem: Option<String>, pub code: Option<QrCode> }

    pub struct CertificateInfo { pub name: String, pub fingerprint: String }

    pub struct PhoneState {
        pub status: ServiceStatus,
        pub problem: Option<String>,
        /// 本机在局域网中的名称，如 sessions-4f2a.local；尚未生成时为空
        pub host: String,
        pub address: String,
        pub devices: Vec<PhoneDevice>,
        pub pairing: Option<Pairing>,
        pub offering: CertificateOffer,
        /// 根证书的名称（即手机的信任设置中显示的）与 SHA-256，后者逐字节以空格隔开；尚无证书时为 null
        pub certificate: Option<CertificateInfo>,
        pub just_added: Option<PhoneDevice>,
        pub damaged: bool,
        pub unsaved: Option<String>,
        pub firewall: FirewallState,
        /// 需要用户自行执行的命令（Linux）
        pub firewall_hint: Option<String>,
    }
}

// ───────────── 备份、通知与通用 ─────────────

names! {
    pub enum Permission { Granted, Denied, Unknown }
}

wire! {
    /// machine 为建立它的电脑，本机建立的为 null
    pub struct BackupItem { pub id: String, pub at: Millis, pub size: u64, pub machine: Option<String> }

    pub struct BackupState {
        /// 已选定文件夹；桌面版没有默认位置
        pub ready: bool,
        pub working: bool,
        pub last: Option<Millis>,
        pub message: Option<String>,
        pub failed: bool,
        pub unreadable: bool,
        pub items: Vec<BackupItem>,
    }

    pub struct NotifyState { pub permission: Permission, pub can_open_settings: bool, pub sounds: Vec<Choice> }

    pub struct LoginItemState { pub enabled: bool, pub message: Option<String> }
}

// ───────────── 更新 ─────────────

names! {
    /// 本机的安装方式能怎样更新
    pub enum UpdateWay {
        /// 可在后台安装
        Quiet,
        /// 安装时系统会请求管理员权限，因此只在点按后进行
        Asks,
        /// 程序所在的位置不可写，只能到下载页取得
        Locked,
        /// 得不出安装方式，如由源码构建的，同样只能到下载页取得
        Unknown,
    }
    pub enum UpdatePhase { Idle, Checking, Downloading, Installing }
}

wire! {
    pub struct UpdateState {
        /// 本应用的版本
        pub version: String,
        pub way: UpdateWay,
        pub phase: UpdatePhase,
        /// 下载的百分比
        pub progress: u32,
        /// 上次检查成功的时刻
        pub last: Option<Millis>,
        /// 手动检查或安装失败的原因；再次检查时清除
        pub problem: Option<String>,
        pub available: Option<UpdateNotes>,
        /// available 已经装好，重新启动后生效（.deb）。以留下的一份运行而用户已重新安装的，没有 available
        pub ready: bool,
        /// 由更新换上现在这一版时，这一版的更新内容
        pub installed: Option<UpdateNotes>,
    }

    /// changes 的键为界面语言（zh-Hans、en）
    pub struct UpdateNotes { pub version: String, pub date: Option<Millis>, pub changes: BTreeMap<String, Vec<String>> }
}
