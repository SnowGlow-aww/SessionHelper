// 演示数据：在普通浏览器中代替 Rust，供界面开发与截图。内容取自 fixtures/demo/，与 macOS 版的演示相同；更改只在本页内有效。
//
// 地址中的参数：window=main|panel，page=usage|pricing|theme|…（主窗口的页）或 sessions|performance|usage（面板的页），
// lang=zh-Hans|en，mode=light|dark，theme=cool|graphite|paper|mint|contrast，range、metric（用量），platform=windows|linux，
// set=alerts.quietHours:true,panel.fonts.body:20（任意设置），ui={"listing":"requests"}（界面记住的选择），
// state=empty|loading（没有会话，或尚未载入）。
// 例：?window=main&page=usage&lang=en&mode=dark
import app from "../../fixtures/demo/app.json";
import backup from "../../fixtures/demo/backup.json";
import catalogPage from "../../fixtures/demo/catalog-page.json";
import catalogState from "../../fixtures/demo/catalog-state.json";
import clock from "../../fixtures/demo/clock.json";
import english from "../../fixtures/demo/en.json";
import form from "../../fixtures/demo/form.json";
import icons from "../../fixtures/demo/icons.json";
import notify from "../../fixtures/demo/notify.json";
import performance from "../../fixtures/demo/performance.json";
import codes from "../../fixtures/demo/phone-codes.json";
import phone from "../../fixtures/demo/phone.json";
import pricing from "../../fixtures/demo/pricing.json";
import reports from "../../fixtures/demo/reports.json";
import requests from "../../fixtures/demo/requests.json";
import sessions from "../../fixtures/demo/sessions.json";
import settings from "../../fixtures/demo/settings.json";
import themeEditor from "../../fixtures/demo/theme-editor.json";
import themes from "../../fixtures/demo/themes.json";
import updates from "../../fixtures/demo/updates.json";
import usageStatus from "../../fixtures/demo/usage-status.json";
import { setLanguage } from "@/i18n";
import type { Commands } from "./commands";
import type { Events } from "./events";
import type { ErrorInfo, FormItem, FormValue, Language, Navigation, PanelState, ThemeState, UiState, UsageQuery, UsageReport } from "./types";

const query = new URLSearchParams(location.search), given = (name: string) => query.get(name) ?? undefined;
const speaks = (given("lang") ?? "zh-Hans") as Language, day = 86_400_000;
setLanguage(speaks);

/** 平移到现在；用量中的时段按整天平移，再补上时区之差，使钟点不变 */
function shift(exact: boolean): number {
  const now = Date.now(), offset = -new Date(now).getTimezoneOffset() * 60_000;
  return exact ? now - clock.now : (Math.floor((now + offset) / day) - Math.floor((clock.now + clock.offset) / day)) * day + clock.offset - offset;
}

const words = english as Record<string, string>, moments = new Set(clock.fields);
function adjust(value: unknown, by: number): unknown {
  if (Array.isArray(value)) return value.map((item) => adjust(item, by));
  if (typeof value === "string") return speaks === "en" ? words[value] ?? value : value;
  if (typeof value !== "object" || value === null) return value;
  return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, typeof item === "number" && item > 0 && moments.has(key) ? item + by : adjust(item, by)]));
}
const load = <T>(file: unknown, exact = true) => adjust(file, shift(exact)) as T;

// 各份状态，键为事件的名称

const state: Events = {
  "state/app": { ...load<Events["state/app"]>(app), platform: (given("platform") ?? "other") as Events["state/app"]["platform"] },
  "state/navigation": { page: "usage", session: null, request: 0 },
  "state/panel": { visible: true, page: null, limit: 900 },
  "state/settings": { ...load<Events["state/settings"]>(settings), language: speaks },
  "state/theme": {} as ThemeState,
  "state/icons": icons as Events["state/icons"],
  "state/sessions": load(sessions),
  "state/performance": load(performance),
  "state/usage": load(usageStatus),
  "state/catalog": load(catalogState),
  "state/phone": load(phone),
  "state/backup": load(backup),
  "state/updates": load(updates),
};
const list = load<Commands["settings_form"]["result"]>(form), listeners = new Map<string, Set<(value: never) => void>>();
let ui: UiState = {
  panelPage: "sessions", windowPage: "usage", performanceOrder: "cpu", usageRange: { kind: "week" }, usageMetric: "tokens", panelRange: { kind: "week" }, panelMetric: "tokens", moreMetrics: false,
  listing: "models", requestColumns: ["time", "app", "model", "effort", "cost", "input", "output", "cacheRead", "speed", "firstToken"], requestPageSize: 20,
};

function send<K extends keyof Events>(name: K, change: Partial<Events[K]> | ((value: Events[K]) => void)) {
  const next = structuredClone(state[name]);
  if (typeof change === "function") change(next); else Object.assign(next, change);
  if (typeof next === "object" && "revision" in next) (next as { revision: number }).revision += 1;
  state[name] = next;
  listeners.get(name)?.forEach((handler) => handler(structuredClone(next) as never));
}

/** 演示中只换用各内置主题已算好的颜色；自选的强调色不另推算 */
function theme(): ThemeState {
  const { appearance, panel } = state["state/settings"].app, all = themes as unknown as Record<string, ThemeState>, own = structuredClone(all[appearance.theme] ?? all.cool!);
  if (appearance.accent) for (const side of [own.light, own.dark]) Object.assign(side, { accent: appearance.accent, "accent-text": appearance.accent });
  return { ...own, mode: appearance.mode, fonts: panel.fonts, glass: { wanted: appearance.glass, tint: appearance.tint, blocked: state["state/theme"].glass?.blocked ?? null } };
}

const items = () => list.sections.flatMap((section) => section.groups).flatMap((group) => group.items);

/** 写入一项设置。清单与设置中的值一同改变；另有含义的项（文字大小、自动干预）只改清单 */
function change(path: string, value: FormValue) {
  const item = items().find((item) => item.path === path);
  if (item) item.value = value;
  send("state/settings", (settings) => {
    const [root, ...keys] = path.split("."), last = keys.pop();
    let node = (root === "usage" ? settings.usage : settings.app[root as keyof typeof settings.app]) as Record<string, unknown> | undefined;
    for (const key of keys) node = node?.[key] as Record<string, unknown> | undefined;
    if (node && last && (last in node || path === "appearance.accent" || path === "panel.openingPage")) node[last] = value;
  });
  state["state/theme"] = theme();
  send("state/theme", {});
}

function report(query: UsageQuery): UsageReport {
  const all = reports as unknown as UsageReport[], same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
  const score = ({ query: q }: UsageReport) => (q.metric === query.metric ? 8 : 0) + (q.session === query.session ? 4 : 0) + (q.app === query.app ? 2 : 0) + (same(q.range, query.range) ? 1 : 0);
  const found = all.reduce((best, item) => (score(item) > score(best) ? item : best));
  return { ...load<UsageReport>(found, false), query, revision: state["state/usage"].revision };
}

const refuse = (code: ErrorInfo["code"], message: string): never => { throw { code, message } satisfies ErrorInfo; };
const none = () => null;
const sync = () => ({ imported: 12, skipped: 0, files: 86, duplicates: 0, deferred: 0, errors: [] });

const commands: { [K in keyof Commands]: (args: Commands[K]["args"]) => Commands[K]["result"] } = {
  app_info: () => state["state/app"], app_ready: () => { document.documentElement.dataset.ready = ""; return null; }, app_quit: none, link_open: none, main_open: none,
  navigation_get: () => state["state/navigation"], panel_get: () => state["state/panel"], panel_resize: ({ height }) => { document.documentElement.dataset.height = String(height); return null; }, panel_hide: none,
  ui_get: () => ui, ui_set: ({ patch }) => { ui = { ...ui, ...patch }; return null; },

  settings_get: () => state["state/settings"],
  settings_form: ({ section }) => ({ ...list, canChange: state["state/settings"].app.phone.canChange, sections: list.sections.filter((item) => item.id === section) }),
  settings_change: ({ path, value }) => {
    if (!items().some((item: FormItem) => item.path === path)) refuse("notFound", "没有此项设置，请刷新页面后再试"); // 不译
    change(path, value); return null;
  },
  settings_choose: () => "cancelled", settings_export: () => "cancelled", settings_import: () => ({ outcome: "cancelled", notes: [] }), settings_reset: none,

  theme_get: () => state["state/theme"], theme_edit: () => load(themeEditor), theme_duplicate: () => load(themeEditor), theme_change: () => load(themeEditor), theme_delete: none,
  glass_block: ({ reason }) => { send("state/theme", (theme) => { theme.glass.blocked = reason; }); return null; }, icons_get: () => state["state/icons"],

  sessions_get: () => state["state/sessions"], session_open: none, cloud_open: none, performance_get: () => state["state/performance"], performance_watch: none,
  process_control: ({ action, target }) => {
    send("state/performance", (value) => {
      if (target.kind === "paused") value.paused = value.paused.filter((item) => item.id !== target.id);
      else for (const row of value.rows) {
        if (action === "terminate") row.processes = row.processes.filter((process) => process.key.pid !== target.key.pid);
        for (const process of row.processes) if (process.key.pid === target.key.pid) process.paused = action === "pause";
      }
    });
    return { done: 1, total: 1, message: null };
  },

  usage_status: () => state["state/usage"], usage_watch: none, usage_report: ({ query }) => report(query),
  usage_requests: ({ page, pageSize }) => ({ rows: load((requests as unknown[]).slice(page * pageSize, (page + 1) * pageSize)), total: requests.length, page, pageSize }),
  usage_sync: () => { send("state/usage", { lastSync: Date.now() }); return sync(); }, usage_rebuild_codex: sync,
  usage_import_cc_switch: () => ({ requests: 1200, days: 90, pricing: 40, files: 300, offer: [] }), usage_adopt_cc_switch: none, usage_refresh_rates: none,

  pricing_list: () => load(pricing), pricing_save: none, pricing_delete: none, pricing_reload: none, pricing_reveal: none, catalog_get: () => state["state/catalog"], catalog_load: none,
  catalog_search: ({ query }) => {
    const all = load<Commands["catalog_search"]["result"]>(catalogPage), text = query.text.trim().toLowerCase(), chosen = (query.draft ?? state["state/catalog"].config).selected;
    const entries = all.entries.filter((item) => (!query.provider || item.key.startsWith(`${query.provider}/`)) && `${item.name} ${item.id} ${item.provider}`.toLowerCase().includes(text))
      .map((item) => ({ ...item, synced: chosen.includes(item.key) }));
    return { ...all, entries, total: entries.length, selected: chosen.length };
  },
  catalog_pick: ({ draft, pick }) => {
    if (pick.kind !== "toggle") return { ...draft, selected: pick.kind === "all" ? (catalogPage.entries.map((item) => item.key)) : [] };
    return { ...draft, selected: draft.selected.includes(pick.key) ? draft.selected.filter((key) => key !== pick.key) : [...draft.selected, pick.key] };
  },
  catalog_import: ({ keys }) => keys.length, catalog_configure: ({ config }) => { send("state/catalog", { config }); return state["state/catalog"]; }, catalog_sync: () => ({ checked: 42, changed: 3 }),

  phone_get: () => state["state/phone"],
  phone_pair: () => { send("state/phone", { pairing: load<typeof codes>(codes).pairing, justAdded: null }); return null; },
  phone_pair_end: () => { send("state/phone", { pairing: null, justAdded: null, offering: { status: "off", problem: null, code: null } }); return null; },
  phone_offer: ({ on }) => { send("state/phone", { offering: { status: on ? "running" : "off", problem: null, code: on ? codes.certificate : null } }); return null; },
  phone_save_certificate: () => "cancelled", phone_firewall: none, phone_sign_out: none,
  phone_rename: ({ id, name }) => { send("state/phone", (value) => value.devices.forEach((device) => { if (device.id === id) device.name = name; })); return null; },
  phone_remove: ({ id }) => { send("state/phone", (value) => { value.devices = value.devices.filter((device) => device.id !== id); }); return null; },

  backup_get: () => state["state/backup"], backup_refresh: none, backup_create: () => { send("state/backup", { last: Date.now() }); return null; }, backup_restore: none, backup_reveal: none,
  notify_get: () => load(notify), notify_settings: none, notify_test: none, sound_play: none,
  login_item_get: () => ({ enabled: true, message: null }), login_item_set: ({ enabled }) => ({ enabled, message: null }), data_folder_open: none,
  updates_get: () => state["state/updates"], updates_check: () => { send("state/updates", { last: Date.now() }); return null; }, updates_install: () => 0,
};

// 地址中的参数

for (const [name, path] of [["mode", "appearance.mode"], ["theme", "appearance.theme"]] as const) if (given(name)) change(path, given(name)!);
for (const pair of given("set")?.split(",") ?? []) {
  const [path, text = ""] = pair.split(":");
  change(path!, text === "true" || text === "false" ? text === "true" : text !== "" && Number.isFinite(Number(text)) ? Number(text) : text);
}
state["state/theme"] = theme();
const page = given("page");
if (page) {
  ui = { ...ui, windowPage: page as Navigation["page"], panelPage: page as UiState["panelPage"] };
  state["state/navigation"].page = page as Navigation["page"];
  if (query.get("window") === "panel") state["state/panel"].page = page as PanelState["page"];
}
if (given("range")) ui.usageRange = ui.panelRange = { kind: given("range") } as UiState["usageRange"];
if (given("metric")) ui.usageMetric = ui.panelMetric = given("metric") as UiState["usageMetric"];
if (given("ui")) Object.assign(ui, JSON.parse(given("ui")!));
if (given("state")) {
  Object.assign(state["state/sessions"], { loaded: given("state") !== "loading", sessions: [], summary: { agents: 0, workflows: 0, running: 0, open: 0, waiting: [], uses: [] } });
  Object.assign(state["state/performance"], { rows: [], paused: [], history: [], measured: false });
}

export const call = async <K extends keyof Commands>(name: K, args: Commands[K]["args"]): Promise<Commands[K]["result"]> => {
  await new Promise((done) => setTimeout(done, 4));
  return structuredClone(commands[name](args));
};

export const listen = async <K extends keyof Events>(name: K, handler: (value: Events[K]) => void): Promise<() => void> => {
  const all = listeners.get(name) ?? new Set();
  listeners.set(name, all.add(handler as (value: never) => void));
  return () => void all.delete(handler as (value: never) => void);
};
