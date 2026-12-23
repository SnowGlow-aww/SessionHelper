// 每个事件一份状态：先监听、再取初值，版本号较小的丢弃。start() 完成后才绘制界面，因此各 use… 总有内容。
//
// 面板隐藏期间照常收下新的状态，但不通知界面，时钟也停下，因此隐藏的面板不再重绘；重新显示时一并更新。
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { call, failure, here, listen, type Commands, type ErrorInfo, type Events, type UiPatch, type UiState, type UsageQuery, type UsageReport } from "@/api";
import { applyGlass } from "@/glass/level";
import { setLanguage } from "@/i18n";
import { applyTheme } from "./theme";

type Name = keyof Events;
/** 各状态的初值由哪个命令取得，与所属的窗口 */
const sources = {
  "state/app": ["app_info", "both"], "state/settings": ["settings_get", "both"], "state/theme": ["theme_get", "both"], "state/icons": ["icons_get", "both"], "state/sessions": ["sessions_get", "both"],
  "state/usage": ["usage_status", "both"], "state/navigation": ["navigation_get", "main"], "state/catalog": ["catalog_get", "main"], "state/phone": ["phone_get", "main"], "state/backup": ["backup_get", "main"],
  "state/updates": ["updates_get", "main"],
  "state/panel": ["panel_get", "panel"], "state/performance": ["performance_get", "panel"],
} as const satisfies { [K in Name]: readonly [keyof Commands, "both" | "main" | "panel"] };

const values = new Map<Name, unknown>(), watchers = new Map<Name, Set<() => void>>();
/** 面板已隐藏；其间改变的各份状态记在 held 中 */
let asleep = false;
const held = new Set<Name>();

function put<K extends Name>(name: K, value: Events[K]) {
  const known = values.get(name) as { revision?: number } | undefined, next = value as { revision?: number };
  if (known?.revision !== undefined && next.revision !== undefined && next.revision < known.revision) return;
  values.set(name, value);
  if (name === "state/settings") setLanguage((value as Events["state/settings"]).language);
  if (name === "state/theme") { applyTheme(value as Events["state/theme"]); applyGlass(value as Events["state/theme"]); }
  if (name === "state/panel") sleep(!(value as Events["state/panel"]).visible);
  else if (asleep) { held.add(name); return; }
  watchers.get(name)?.forEach((notify) => notify());
}

function sleep(next: boolean) {
  if (asleep === next) return;
  asleep = next;
  if (!asleep) for (const name of [...held]) { held.delete(name); watchers.get(name)?.forEach((notify) => notify()); }
  clock();
}

let ui: UiState;
const uiWatchers = new Set<() => void>();

/** 载入本窗口的全部状态。失败时抛出 ErrorInfo */
export async function start(): Promise<void> {
  const names = (Object.keys(sources) as Name[]).filter((name) => sources[name][1] === "both" || sources[name][1] === here);
  await Promise.all(names.map(async (name) => {
    await listen(name, (value) => put(name, value));
    const first = (await call(sources[name][0] as "app_info")) as unknown;
    // 监听与取值之间已收到更新的，以收到的为准；没有版本号的同样如此
    if (!values.has(name) || (first as { revision?: number }).revision !== undefined) put(name, first as Events[Name]);
  }));
  ui = await call("ui_get");
}

function useChannel<K extends Name>(name: K): Events[K] {
  const subscribe = useCallback((notify: () => void) => {
    const all = watchers.get(name) ?? new Set();
    watchers.set(name, all.add(notify));
    return () => void all.delete(notify);
  }, [name]);
  return useSyncExternalStore(subscribe, () => values.get(name) as Events[K]);
}

// 以下各项，主窗口没有 usePanel、usePerformance，面板没有 useNavigation、useCatalog、usePhone、useBackup、useUpdates

export const useApp = () => useChannel("state/app");
export const useSettings = () => useChannel("state/settings");
export const useTheme = () => useChannel("state/theme");
export const useIcons = () => useChannel("state/icons");
export const useSessions = () => useChannel("state/sessions");
export const useUsageStatus = () => useChannel("state/usage");
export const useNavigation = () => useChannel("state/navigation");
export const useCatalog = () => useChannel("state/catalog");
export const usePhone = () => useChannel("state/phone");
export const useBackup = () => useChannel("state/backup");
export const useUpdates = () => useChannel("state/updates");
export const usePanel = () => useChannel("state/panel");
export const usePerformance = () => useChannel("state/performance");

/** 界面记住的选择。更改立即生效，随后保存 */
export function useUi(): [UiState, (patch: UiPatch) => void] {
  const value = useSyncExternalStore((notify) => { uiWatchers.add(notify); return () => void uiWatchers.delete(notify); }, () => ui);
  return [value, (patch) => { ui = { ...ui, ...patch }; uiWatchers.forEach((notify) => notify()); void call("ui_set", { patch }).catch(() => undefined); }];
}

// ───────────── 时钟 ─────────────

let now = Date.now(), timer: ReturnType<typeof setInterval> | undefined;
const ticks = new Set<() => void>();
const tick = () => { now = Date.now(); ticks.forEach((notify) => notify()); };
/** 全窗口共用一个时钟：有人使用、且窗口可见时才走 */
function clock() {
  const run = ticks.size > 0 && !asleep && !document.hidden;
  if (run === (timer !== undefined)) return;
  if (run) { tick(); timer = setInterval(tick, 1000); } else { clearInterval(timer); timer = undefined; }
}
if (typeof document !== "undefined") document.addEventListener("visibilitychange", clock);

const onTick = (notify: () => void) => {
  if (!ticks.size) now = Date.now();
  ticks.add(notify);
  clock();
  return () => { ticks.delete(notify); clock(); };
};

/** 现在的时刻，窗口可见时每秒更新一次。只需要一段随时间改变的文字时用 useClock，不必每秒重绘 */
export const useNow = (): number => useSyncExternalStore(onTick, () => now);
/** 由现在的时刻得出的文字；只在文字改变时重绘，因此数百行时长也不费力 */
export const useClock = <T extends string | null>(write: (now: number) => T): T => useSyncExternalStore(onTick, () => write(now));

/** 按查询条件取得用量；条件或数据改变后重新取，新结果到达之前保留旧内容，较早的结果丢弃 */
export function useReport(query: UsageQuery): { report: UsageReport | null; problem: ErrorInfo | null; loading: boolean } {
  const { revision } = useUsageStatus(), key = JSON.stringify([query, revision]), turn = useRef(0);
  const [state, setState] = useState<{ report: UsageReport | null; problem: ErrorInfo | null; key: string }>({ report: null, problem: null, key: "" });
  useEffect(() => {
    const own = ++turn.current;
    call("usage_report", { query }).then(
      (report) => { if (own === turn.current) setState({ report, problem: null, key }); },
      (error: unknown) => { if (own === turn.current) setState((old) => ({ ...old, problem: failure(error), key })); },
    );
    // query 以其内容为准，已包含在 key 中
  }, [key]);
  return { report: state.report, problem: state.problem, loading: state.key !== key };
}
