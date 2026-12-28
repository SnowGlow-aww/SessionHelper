import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { call, type UsageRange, type UsageReport } from "@/api";
import { start } from "@/app";
import { instead, sent, seen } from "@/main/testing";
import { UsagePage, type Filter } from ".";
import { initial, RangeForm, readClock } from "./Range";

vi.mock("@/api", async (original) => (await import("@/main/testing")).watched(await original()));
beforeAll(() => start());
afterEach(() => { cleanup(); instead.clear(); seen.length = 0; });

const opened = vi.fn();
function Usage({ session = null as string | null }) { const [filter, setFilter] = useState<Filter>({ app: null, session }); return <UsagePage filter={filter} onFilter={setFilter} onOpen={opened} />; }
const names = (table: HTMLElement) => within(table).getAllByRole("row").slice(1).map((row) => row.textContent!.replace(/\d.*$/, "").trim());
/** 等演示数据的应答显示出来 */
const settled = () => act(() => new Promise<void>((done) => setTimeout(done, 40)));
const lastQuery = () => (sent("usage_report").at(-1) as { query: UsageReport["query"] }).query;

it("模型之下列出 effort，点按收起；点按会话只看该会话", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  const row = async (name: string) => (await screen.findAllByText(name)).map((node) => node.closest<HTMLElement>("[tabindex='0']")).find(Boolean)!;
  await user.click(await row("Opus 5.6"));
  expect(screen.queryByText("xhigh")).toBeNull();
  await user.click(await row("Opus 5.6"));
  expect(screen.getByText("xhigh")).toBeTruthy();
  await user.click(screen.getByRole("radio", { name: /^会话/ }));
  await user.click(await row("重构登录流程"));
  await vi.waitFor(() => expect(lastQuery().session).toBe("1"));
  await user.click(await screen.findByRole("button", { name: "查看全部用量" }));
  await vi.waitFor(() => expect(lastQuery().session).toBeNull());
});

it("指标决定走势图；收起后其中的指标换回 Tokens", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await user.click(await screen.findByRole("button", { name: "更多指标" }));
  await user.click(screen.getByRole("button", { name: /单次耗时/ }));
  await screen.findByRole("slider", { name: "单次耗时走势图" });
  await user.click(screen.getByRole("button", { name: "收起" }));
  await screen.findByRole("slider", { name: "Tokens走势图" });
});

it("以方向键逐段查看，读出该段的数值；另有同内容的表格", async () => {
  render(<Usage />);
  const chart = await screen.findByRole("slider", { name: "Tokens走势图" });
  expect(chart.getAttribute("aria-valuetext")).toMatch(/^最高为 [\d,]+，/);
  chart.focus();
  fireEvent.keyDown(chart, { key: "End" });
  const last = chart.getAttribute("aria-valuetext");
  fireEvent.keyDown(chart, { key: "ArrowLeft" });
  expect([chart.getAttribute("aria-valuenow"), chart.getAttribute("aria-valuetext") === last]).toEqual(["5", false]);
  fireEvent.keyDown(chart, { key: "Escape" });
  expect(chart.getAttribute("aria-valuetext")).toMatch(/^最高/);
  expect(names(screen.getByRole("table", { name: "Tokens走势图" }))).toHaveLength(7);
});

it("会话不在所选范围内时，随即取消选中", async () => {
  const report = await call("usage_report", { query: { range: { kind: "week" }, app: null, session: null, metric: "tokens", compact: false } });
  instead.set("usage_report", ({ query }: { query: UsageReport["query"] }) => ({ ...report, query: { ...query, session: null }, selected: null }));
  render(<Usage session="gone" />);
  await vi.waitFor(() => expect(lastQuery().session).toBeNull());
});

it("页面可见期间告知 Rust；读取失败时写明原因", async () => {
  instead.set("usage_report", () => { throw { code: "io", message: "读取用量失败：磁盘" }; });
  const { unmount } = render(<Usage />);
  await screen.findByText("读取用量失败：磁盘");
  unmount();
  expect(sent("usage_watch")).toEqual([{ visible: true }, { visible: false }]);
});

it("请求明细：更换范围后回到第一页，展开一行显示费用构成", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await user.click(await screen.findByRole("radio", { name: /^请求明细/ }));
  await user.click(await screen.findByRole("button", { name: "下一页" }));
  await vi.waitFor(() => expect(sent("usage_requests").at(-1)).toMatchObject({ page: 1, pageSize: 20 }));
  await user.click(screen.getByRole("radio", { name: "30 天" }));
  await vi.waitFor(() => expect(sent("usage_requests").at(-1)).toMatchObject({ page: 0, query: { range: { kind: "month" } } }));
  await settled();
  const rows = screen.getAllByRole("row");
  await user.click(rows.find((row) => row.textContent?.includes("high") && row.getAttribute("tabindex") === "0")!);
  expect(await screen.findByText("合计")).toBeTruthy();
});

// 自定义起止时间

const now = new Date(2026, 11, 23, 10, 30).getTime(), at = (month: number, day: number, hours = 0, minutes = 0, seconds = 0) => new Date(2026, month - 1, day, hours, minutes, seconds).getTime();
function Range({ range = { kind: "week" } as UsageRange, start = at(12, 17) as number | null }) { return <RangeForm range={range} start={start} onApply={applied} onClose={closed} />; }
const applied = vi.fn(), closed = vi.fn();
const fixed = () => { vi.useFakeTimers({ toFake: ["Date"], now }); applied.mockClear(); closed.mockClear(); };
afterEach(() => vi.useRealTimers());

it("起点取自正在显示的范围，“全部”取三个月前；默认截至当前时间", () => {
  expect(initial({ kind: "week" }, { start: at(12, 17) }, now)).toEqual({ from: at(12, 17), to: now, live: true });
  expect(initial({ kind: "all" }, { start: 0 }, now)).toEqual({ from: at(9, 23), to: now, live: true });
  expect(initial({ kind: "custom", from: 5, to: 9 }, null, now)).toEqual({ from: 5, to: 9, live: false });
  expect(initial({ kind: "custom", from: 5, to: null }, null, now)).toEqual({ from: 5, to: now, live: true });
});

it("时刻的写法不拘，认不出的不采用", () => {
  expect(["9:05", "0905", "9", " 23：59 ", "24:00", "9:60", "x", ""].map(readClock)).toEqual([[9, 5], [9, 5], [9, 0], [23, 59], null, null, null, null]);
});

it("日历中文自周一起，列出相邻月份的日期", () => {
  fixed();
  render(<Range />);
  // 2026 年 12 月 1 日是周二
  const days = screen.getAllByRole("gridcell").map((cell) => cell.querySelector("button")?.getAttribute("aria-label"));
  expect(days.slice(0, 2)).toEqual(["11 月 30 日", "12 月 1 日"]);
  expect(days).toHaveLength(35);
});

it("截至当前时间：只选开始，结束为空", async () => {
  fixed();
  const user = userEvent.setup();
  render(<Range />);
  await user.click(screen.getByRole("button", { name: "12 月 10 日" }));
  await user.clear(screen.getByRole("textbox", { name: "开始时刻" }));
  await user.type(screen.getByRole("textbox", { name: "开始时刻" }), "830{Enter}");
  expect(applied).toHaveBeenCalledWith({ kind: "custom", from: at(12, 10, 8, 30), to: null });
  expect(closed).toHaveBeenCalledOnce();
});

it("另定结束：结束须晚于开始，且不晚于现在；将来的日期不可选", async () => {
  fixed();
  const user = userEvent.setup();
  render(<Range />);
  expect((screen.getByRole("button", { name: "12 月 24 日" }) as HTMLButtonElement).disabled).toBe(true);
  await user.click(screen.getByRole("checkbox", { name: "截至当前时间" }));
  await user.click(screen.getByRole("button", { name: "12 月 5 日" }));
  expect(screen.getByRole("alert").textContent).toBe("结束时间须晚于开始时间");
  expect((screen.getByRole("button", { name: "确定" }) as HTMLButtonElement).disabled).toBe(true);
  await user.click(screen.getByRole("button", { name: "12 月 20 日" }));
  await user.click(screen.getByRole("button", { name: "确定" }));
  expect(applied).toHaveBeenCalledWith({ kind: "custom", from: at(12, 17), to: at(12, 20, 10, 30, 59) });
});

it("日历可用方向键移动、回车选定，翻页键换月", async () => {
  fixed();
  const user = userEvent.setup();
  render(<Range />);
  const day = (name: string) => within(screen.getByRole("grid")).getByRole("button", { name });
  await user.click(day("12 月 17 日"));
  await user.keyboard("{ArrowUp}");
  expect(document.activeElement?.getAttribute("aria-label")).toBe("12 月 10 日");
  await user.keyboard("{PageUp}");
  expect(document.activeElement?.getAttribute("aria-label")).toBe("11 月 10 日");
  // 选定一天的回车不会同时提交整个表单
  await user.keyboard("{Enter}");
  expect(applied).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "确定" }));
  expect(applied).toHaveBeenCalledWith({ kind: "custom", from: at(11, 10), to: null });
});
