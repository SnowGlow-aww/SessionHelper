// 页面可以调用的全部命令。名称须与 src-tauri/commands.txt 一致（由测试核对）；参数在 Rust 中为同名的 snake_case。
// 失败时抛出 ErrorInfo。各命令的含义与所属窗口见 DESIGN.md 第 3 节。
import type {
  AppInfo, BackupState, CatalogConfig, CatalogPage, CatalogPick, CatalogQuery, CatalogState, CatalogSyncResult, CcSwitchResult, ControlResult, Form, FormValue, GlassBlock, ImportResult, LinkTarget,
  LoginItemState, MainPage, Navigation, NotifyState, Outcome, PanelState, PerformanceState, PhoneState, PricingRow, PricingTable, ProcessAction, ProcessTarget, RequestPage, SessionsState, SettingsState,
  SyncReport, ThemeChange, ThemeEditor, ThemeState, ToolIcon, UiPatch, UiState, UpdateState, UsageQuery, UsageReport, UsageStatus,
} from "./types";

/** 没有参数 */
type None = Record<string, never>;

export interface Commands {
  // 应用与窗口
  app_info: { args: None; result: AppInfo };
  app_ready: { args: None; result: null };
  app_quit: { args: None; result: null };
  link_open: { args: { target: LinkTarget }; result: null };
  main_open: { args: { page: MainPage | null; session: string | null }; result: null };
  navigation_get: { args: None; result: Navigation };
  panel_get: { args: None; result: PanelState };
  panel_resize: { args: { height: number }; result: null };
  panel_hide: { args: None; result: null };
  ui_get: { args: None; result: UiState };
  ui_set: { args: { patch: UiPatch }; result: null };

  // 设置
  settings_get: { args: None; result: SettingsState };
  settings_form: { args: { section: string }; result: Form };
  settings_change: { args: { path: string; value: FormValue }; result: null };
  settings_choose: { args: { path: string }; result: Outcome };
  settings_export: { args: None; result: Outcome };
  settings_import: { args: None; result: ImportResult };
  settings_reset: { args: None; result: null };

  // 主题与图标
  theme_get: { args: None; result: ThemeState };
  theme_edit: { args: { id: string }; result: ThemeEditor };
  theme_duplicate: { args: None; result: ThemeEditor };
  theme_change: { args: { id: string; change: ThemeChange }; result: ThemeEditor };
  theme_delete: { args: { id: string }; result: null };
  glass_block: { args: { reason: GlassBlock | null }; result: null };
  icons_get: { args: None; result: ToolIcon[] };

  // 会话与性能
  sessions_get: { args: None; result: SessionsState };
  session_open: { args: { id: string }; result: null };
  cloud_open: { args: { id: string }; result: null };
  performance_get: { args: None; result: PerformanceState };
  performance_watch: { args: { visible: boolean }; result: null };
  process_control: { args: { action: ProcessAction; target: ProcessTarget }; result: ControlResult };

  // 用量
  usage_status: { args: None; result: UsageStatus };
  usage_watch: { args: { visible: boolean }; result: null };
  usage_report: { args: { query: UsageQuery }; result: UsageReport };
  usage_requests: { args: { query: UsageQuery; page: number; pageSize: number }; result: RequestPage };
  usage_sync: { args: None; result: SyncReport };
  usage_rebuild_codex: { args: None; result: SyncReport };
  usage_import_cc_switch: { args: None; result: CcSwitchResult };
  usage_adopt_cc_switch: { args: None; result: null };
  usage_refresh_rates: { args: None; result: null };

  // 定价
  pricing_list: { args: None; result: PricingTable };
  pricing_save: { args: { row: PricingRow }; result: null };
  pricing_delete: { args: { id: string }; result: null };
  pricing_reload: { args: None; result: null };
  pricing_reveal: { args: None; result: null };
  catalog_get: { args: None; result: CatalogState };
  catalog_load: { args: { force: boolean }; result: null };
  catalog_search: { args: { query: CatalogQuery }; result: CatalogPage };
  catalog_pick: { args: { draft: CatalogConfig; pick: CatalogPick }; result: CatalogConfig };
  catalog_import: { args: { keys: string[] }; result: number };
  catalog_configure: { args: { config: CatalogConfig }; result: CatalogState };
  catalog_sync: { args: None; result: CatalogSyncResult };

  // 手机访问
  phone_get: { args: None; result: PhoneState };
  phone_pair: { args: None; result: null };
  phone_pair_end: { args: None; result: null };
  phone_offer: { args: { on: boolean }; result: null };
  phone_save_certificate: { args: None; result: Outcome };
  phone_rename: { args: { id: string; name: string }; result: null };
  phone_remove: { args: { id: string }; result: null };
  phone_sign_out: { args: None; result: null };
  phone_firewall: { args: None; result: null };

  // 备份、通知与通用
  backup_get: { args: None; result: BackupState };
  backup_refresh: { args: None; result: null };
  backup_create: { args: None; result: null };
  backup_restore: { args: { id: string }; result: null };
  backup_reveal: { args: None; result: null };
  notify_get: { args: None; result: NotifyState };
  notify_settings: { args: None; result: null };
  notify_test: { args: None; result: null };
  sound_play: { args: { name: string }; result: null };
  login_item_get: { args: None; result: LoginItemState };
  login_item_set: { args: { enabled: boolean }; result: LoginItemState };
  data_folder_open: { args: None; result: null };

  // 更新
  updates_get: { args: None; result: UpdateState };
  updates_check: { args: None; result: null };
  /** 开始安装时为 0。有已暂停的进程而 force 为假的，不进行，返回其数量 */
  updates_install: { args: { force: boolean }; result: number };
}
