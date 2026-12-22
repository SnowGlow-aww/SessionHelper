import { expect, it, vi } from "vitest";
import type { Commands } from "./commands";
import type { UsageQuery } from "./types";

const query: UsageQuery = { range: { kind: "month" }, app: null, session: null, metric: "tokens", compact: false };

it("取数的命令都有内容，英文时没有残留的中文", async () => {
  history.replaceState(null, "", "?window=main&lang=en&mode=dark&set=panel.width:600");
  const { call, here } = await import(".");
  const names = ["app_info", "navigation_get", "panel_get", "ui_get", "theme_get", "icons_get", "sessions_get", "performance_get", "usage_status", "pricing_list", "catalog_get", "phone_get", "backup_get", "notify_get", "login_item_get"] as const;
  const all = await Promise.all(names.map((name) => call(name as "app_info")));
  const [form, report, page] = await Promise.all([call("settings_form", { section: "alerts" }), call("usage_report", { query }), call("usage_requests", { query, page: 1, pageSize: 20 })]);
  expect(here).toBe("main");
  expect(JSON.stringify([all, form, report, page])).not.toMatch(/[\u3400-\u9fff]/);
  expect([form.sections.length, report.bars.length, page.rows.length]).toEqual([1, 30, 20]);
  const settings = await call("settings_get");
  expect([settings.language, settings.app.appearance.mode, settings.app.panel.width]).toEqual(["en", "dark", 600]);
});

it("更改设置后发出事件，版本号随之增加", async () => {
  const { call, listen, failure } = await import("."), seen = vi.fn(), before = (await call("settings_get")).revision;
  const stop = await listen("state/settings", seen);
  await call("settings_change", { path: "alerts.quietHours", value: true });
  expect(seen).toHaveBeenCalledOnce();
  expect(seen.mock.calls[0]![0]).toMatchObject({ revision: before + 1, app: { alerts: { quietHours: true } } });
  stop();
  await call("settings_change", { path: "alerts.quietHours", value: false });
  expect(seen).toHaveBeenCalledOnce();
  await expect(call("settings_change", { path: "nothing", value: 1 }).catch((error) => failure(error).code)).resolves.toBe("notFound");
});

it("未满足的查询也有结果", async () => {
  const { call } = await import(".");
  for (const change of [{ app: "none", session: "none" }, { range: { kind: "custom", from: 1, to: null }, metric: "duration" }] as Partial<UsageQuery>[]) {
    const report: Commands["usage_report"]["result"] = await call("usage_report", { query: { ...query, ...change } });
    expect(report.query).toEqual({ ...query, ...change });
    expect(report.bars.length).toBeGreaterThan(0);
  }
});
