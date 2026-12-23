// Rust 发给页面的全部事件。内容都是完整的当前状态，不是增量；带 revision 的，较小的一律丢弃。
import type { AppInfo, BackupState, CatalogState, Navigation, PanelState, PerformanceState, PhoneState, SessionsState, SettingsState, ThemeState, ToolIcon, UpdateState, UsageStatus } from "./types";

export interface Events {
  /** 托盘、暂停等能力改变 */
  "state/app": AppInfo;
  /** 只发给主窗口 */
  "state/navigation": Navigation;
  /** 只发给面板 */
  "state/panel": PanelState;
  "state/settings": SettingsState;
  "state/theme": ThemeState;
  "state/icons": ToolIcon[];
  /** 只发给可见的窗口，重新可见时立即补发一次。主窗口以此标明正在运行的会话 */
  "state/sessions": SessionsState;
  /** 只发给面板，且仅在性能页可见时 */
  "state/performance": PerformanceState;
  "state/usage": UsageStatus;
  /** 以下各项只发给主窗口 */
  "state/catalog": CatalogState;
  "state/phone": PhoneState;
  "state/backup": BackupState;
  "state/updates": UpdateState;
}
