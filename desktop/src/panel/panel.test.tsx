import { act, render, screen, waitFor, within } from "@testing-library/react";
import user from "@testing-library/user-event";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import usage from "../../fixtures/demo/usage-status.json";
import type { Commands, Events } from "@/api";

history.replaceState(null, "", "?window=panel");
// 以真的演示数据，另记下发出的命令，并可自行发出事件
const sent: [string, unknown][] = [], hear = new Map<string, (value: never) => void>();
vi.mock("@/api", async (actual) => {
  const api = await actual<typeof import("@/api")>();
  return { ...api, call: (name: keyof Commands, args: never) => { sent.push([name, args]); return api.call(name, args); }, listen: async (name: keyof Events, handler: (value: never) => void) => { hear.set(name, handler); return api.listen(name, handler as () => void); } };
});
const { call } = await import("@/api"), { start, usePerformance } = await import("@/app"), { default: Panel } = await import(".");
const send = <K extends keyof Events>(name: K, value: Events[K]) => act(() => hear.get(name)!(value as never));
const calls = (name: string) => sent.filter(([own]) => own === name).map(([, args]) => args);

beforeAll(async () => { await start(); Element.prototype.getBoundingClientRect = function () { return { x: 0, y: 0, left: 0, top: 0, right: 560, bottom: 600, width: 560, height: 600.4, toJSON: () => ({}) }; }; });
afterEach(() => { sent.length = 0; });

it("三页之间切换，标题旁为今日用量", async () => {
  const hand = user.setup();
  render(<Panel />);
  expect(screen.getByText(usage.today[0]!).parentElement?.textContent).toBe(`今日${usage.today[0]}`);
  expect(screen.getByTitle(/^文档站改版 工具：Claude Code 状态：后台运行中，自 /).textContent).toContain("Sonnet 5.6 · medium · 后台命令 1 个");
  expect(screen.getByText("请求授权")).toBeTruthy();
  await hand.click(screen.getByRole("radio", { name: "性能" }));
  expect(screen.getByText("内存压力 38%")).toBeTruthy();
  expect(calls("performance_watch")).toEqual([{ visible: true }]);
  await hand.click(screen.getByRole("radio", { name: "会话" }));
  expect(calls("performance_watch")).toEqual([{ visible: true }, { visible: false }]);
  await hand.keyboard("{Escape}");
  await hand.click(screen.getByRole("button", { name: "设置" }));
  expect([calls("panel_hide").length, calls("main_open")]).toEqual([1, [{ page: null, session: null }]]);
});

it("workflow 展开后列出各代理，收起时为各模型的数量", async () => {
  const hand = user.setup();
  render(<Panel />);
  const head = screen.getByRole("button", { name: /auth-review/ });
  expect([head.getAttribute("aria-expanded"), screen.queryByText("核实：令牌过期")]).toEqual(["false", null]);
  await hand.click(head);
  expect(head.getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByText("核实：令牌过期")).toBeTruthy();
  await hand.click(head);
});

it("进程的操作可用键盘触达；会话自身的进程没有操作", async () => {
  const hand = user.setup();
  render(<Panel />);
  await hand.click(screen.getByRole("radio", { name: "性能" }));
  await hand.click(screen.getByRole("button", { name: /重构登录流程/ }));
  expect(screen.queryByRole("button", { name: "claude 4101的操作" })).toBeNull();
  screen.getByRole("button", { name: "swift-frontend 4210的操作" }).focus();
  await hand.keyboard("{Enter}");
  await screen.findByRole("menuitem", { name: "暂停" });
  await hand.keyboard("{Enter}");
  await waitFor(() => expect(calls("process_control")).toEqual([{ action: "pause", target: { kind: "process", key: { pid: 4210, started: "4210" } } }]));
  expect(await screen.findByText("已暂停", { selector: ".ui-badge" })).toBeTruthy();
  const paused = screen.getByText("已暂停的进程").parentElement!;
  await hand.click(within(paused).getByRole("button", { name: "继续运行" }));
  await waitFor(() => expect(screen.queryByText("已暂停的进程")).toBeNull());
});

it("隐藏后不再重绘，也不走时钟；再次显示时补上最新内容，并重新告知高度", async () => {
  const state = await call("panel_get"), load = await call("performance_get"), sessions = await call("sessions_get"), draws = vi.fn();
  function Probe() { usePerformance(); draws(); return null; }
  vi.useFakeTimers();
  try {
    render(<><Panel /><Probe /></>);
    expect([calls("panel_resize"), vi.getTimerCount() > 0]).toEqual([[{ height: 601 }], true]);
    send("state/panel", { ...state, visible: false });
    draws.mockClear();
    const text = document.body.textContent;
    send("state/performance", { ...load, revision: load.revision + 50 });
    send("state/sessions", { ...sessions, revision: sessions.revision + 50, sessions: [{ ...sessions.sessions[0]!, name: "新的会话" }] });
    act(() => vi.advanceTimersByTime(3_600_000));
    expect([draws.mock.calls.length, vi.getTimerCount(), document.body.textContent]).toEqual([0, 0, text]);
    send("state/panel", { ...state, visible: true, page: "sessions" });
    expect(draws).toHaveBeenCalledOnce();
    expect(screen.getByText("新的会话")).toBeTruthy();
    // 高度没有改变，仍须告知：Rust 收到后才显示窗口
    expect(calls("panel_resize")).toEqual([{ height: 601 }, { height: 601 }]);
  } finally { vi.useRealTimers(); }
});

it("打开时显示指定的页，其次为设置中的一页", async () => {
  const state = await call("panel_get"), settings = await call("settings_get");
  render(<Panel />);
  const shown = () => screen.getAllByRole("radio").find((node) => node.getAttribute("aria-checked") === "true")?.textContent;
  send("state/panel", { ...state, visible: true, page: "performance" });
  expect(shown()).toBe("性能");
  send("state/panel", { ...state, visible: false, page: null });
  send("state/panel", { ...state, visible: true, page: null });
  expect(shown()).toBe("性能");
  send("state/settings", { ...settings, revision: settings.revision + 100, app: { ...settings.app, panel: { ...settings.app.panel, openingPage: "sessions" } } });
  send("state/panel", { ...state, visible: false, page: null });
  send("state/panel", { ...state, visible: true, page: null });
  expect(shown()).toBe("会话");
});
