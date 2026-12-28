import { act, fireEvent, render, screen, within } from "@testing-library/react";
import user from "@testing-library/user-event";
import { beforeAll, beforeEach, expect, it, vi } from "vitest";
import type { Commands, Form, FormItem } from "@/api";
import { start } from "./store";

// 以自拟的清单代替演示数据，覆盖每一种 kind
const sent: [string, unknown][] = [];
let items: FormItem[] = [], refuse = "";
vi.mock("@/api", async (actual) => {
  const api = await actual<typeof import("@/api")>();
  return { ...api, call: async (name: keyof Commands, args: never) => {
    if (name === "settings_form") return { canChange: true, sections: [{ id: "x", title: "", summary: "", groups: [{ title: "组", note: "说明在问号中", items }] }] } satisfies Form;
    if (name === "settings_change") { const { path, value } = args as { path: string; value: unknown }; sent.push([path, value]); if (refuse) throw { code: "io", message: refuse }; return null; }
    if (name === "settings_choose" || name === "sound_play") { sent.push([name, args]); return "cancelled"; }
    return api.call(name, args);
  } };
});
const { FormView } = await import("."), base = { enabled: true } as const;
beforeAll(async () => { await start(); });
beforeEach(() => { sent.length = 0; refuse = ""; });
const show = async (...list: object[]) => { items = list as FormItem[]; render(<FormView section="x" />); await screen.findByText("组"); return user.setup(); };

it("开关与下拉写回真假与文字", async () => {
  const hand = await show({ ...base, path: "a.b", title: "开关", kind: "toggle", value: false }, { ...base, path: "a.c", title: "选择", kind: "choice", value: "one", options: [{ value: "one", title: "一" }, { value: "two", title: "二" }] });
  await hand.click(screen.getByRole("switch", { name: "开关" }));
  await hand.click(screen.getByRole("combobox", { name: "选择" }));
  await hand.click(await screen.findByRole("option", { name: "二" }));
  expect(sent).toEqual([["a.b", true], ["a.c", "two"]]);
});

it("数值可填写、逐级增减，超出范围取边界，写回整数", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    await show({ ...base, path: "n", title: "数值", kind: "number", value: 5, min: 0, max: 60, step: 5, unit: "秒", zero: "立即" });
    const field = screen.getByRole("spinbutton", { name: "数值" });
    fireEvent.change(field, { target: { value: "900" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await act(() => vi.advanceTimersByTimeAsync(10));
    fireEvent.keyDown(field, { key: "ArrowDown" });
    fireEvent.keyDown(field, { key: "ArrowDown" });
    expect(field).toHaveProperty("value", "50");
    await act(() => vi.advanceTimersByTimeAsync(400));
    // 连续增减只写入最后的结果
    expect(sent).toEqual([["n", 60], ["n", 50]]);
    fireEvent.change(field, { target: { value: "没有" } });
    fireEvent.blur(field);
    fireEvent.change(field, { target: { value: "0" } });
    fireEvent.blur(field);
    await act(() => vi.advanceTimersByTimeAsync(10));
    expect(sent.at(-1)).toEqual(["n", 0]);
    expect(field.getAttribute("aria-valuetext")).toBe("立即");
  } finally { vi.useRealTimers(); }
});

it("名称停止输入一秒或移开焦点后才提交，每行一个", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    await show({ ...base, path: "names", title: "名称", kind: "names", value: ["甲"] });
    const field = screen.getByRole("textbox", { name: "名称" });
    fireEvent.change(field, { target: { value: "甲\n乙" } });
    await act(() => vi.advanceTimersByTimeAsync(800));
    expect(sent).toEqual([]);
    await act(() => vi.advanceTimersByTimeAsync(300));
    expect(sent).toEqual([["names", ["甲", "乙"]]]);
    fireEvent.change(field, { target: { value: "" } });
    fireEvent.blur(field);
    expect(sent.at(-1)).toEqual(["names", []]);
  } finally { vi.useRealTimers(); }
});

it("次序可用方向键调整、取舍，至少保留规定的个数", async () => {
  const hand = await show({ ...base, path: "order", title: "次序", kind: "order", value: ["a", "b"], minimum: 1, options: [["a", "甲"], ["b", "乙"], ["c", "丙"]].map(([value, title]) => ({ value, title })) });
  await screen.findByRole("switch", { name: "甲" });
  expect(screen.getAllByRole("switch").map((node) => node.getAttribute("aria-label"))).toEqual(["甲", "乙", "丙"]);
  // 首项不能再上移，未选中的没有把手可用
  screen.getByRole("button", { name: "调整甲的次序" }).focus();
  await hand.keyboard("{ArrowUp}");
  expect(sent).toEqual([]);
  expect(screen.getByRole("button", { name: "调整丙的次序" })).toHaveProperty("disabled", true);
  screen.getByRole("button", { name: "调整乙的次序" }).focus();
  await hand.keyboard("{ArrowUp}");
  await hand.click(screen.getByRole("switch", { name: "丙" }));
  await hand.click(screen.getByRole("switch", { name: "乙" }));
  expect(sent).toEqual([["order", ["b", "a"]], ["order", ["b", "a", "c"]], ["order", ["a", "c"]]]);
});

it("只能选少数几项的写成标签，选满后其余不可选", async () => {
  const hand = await show({ ...base, path: "today", title: "今日", kind: "order", value: ["b"], minimum: 0, maximum: 2, options: ["a", "b", "c"].map((value) => ({ value, title: value })) });
  await hand.click(screen.getByRole("button", { name: "a" }));
  expect(sent).toEqual([["today", ["a", "b"]]]);
  expect(screen.getByRole("button", { name: "c" })).toHaveProperty("disabled", true);
});

it("主题、颜色、图标、文件夹、汇率", async () => {
  const swatch = { ground: "#fff", surface: "#fff", text: "#000", secondary: "#555", accent: "#c8c" };
  const hand = await show(
    { ...base, path: "theme", title: "主题", kind: "theme", value: "cool", options: ["cool", "mint"].map((value) => ({ value, title: value, light: swatch, dark: swatch })) },
    { ...base, path: "accent", title: "强调色", kind: "color", value: "#112233", fallback: "#ce8cb9" },
    { ...base, path: "icon", title: "Codex", kind: "icon", tool: "codex", look: "mono", value: "builtin", options: [{ value: "builtin", title: "内置图标" }, { value: "custom", title: "自选图片" }] },
    { ...base, path: "folder", title: "目录", kind: "folder", value: "", placeholder: "~/.claude" },
    { ...base, path: "rate", title: "汇率", kind: "rate", value: 7.2, unit: "CNY" },
  );
  screen.getByRole("radio", { name: "cool" }).focus();
  await hand.keyboard("{ArrowRight}");
  await hand.click(screen.getByRole("button", { name: "使用主题自带的颜色" }));
  const color = screen.getByRole("textbox", { name: "强调色 色值" });
  await hand.clear(color);
  await hand.type(color, "abc{Enter}");
  // 自选图片须先选取，不直接写入
  await hand.click(screen.getByRole("combobox", { name: "Codex" }));
  await hand.click(await screen.findByRole("option", { name: "自选图片" }));
  await hand.type(screen.getByRole("textbox", { name: "目录" }), "/data");
  const rate = screen.getByRole("textbox", { name: "汇率" });
  await hand.clear(rate);
  await hand.type(rate, "-3{Enter}");
  await hand.clear(rate);
  await hand.type(rate, "7.25{Enter}");
  expect(sent).toEqual([["theme", "mint"], ["accent", null], ["accent", "#aabbcc"], ["settings_choose", { path: "icon" }], ["folder", "/data"], ["rate", 7.25]]);
});

it("时刻以自零点起的分钟数写回", async () => {
  const hand = await show({ ...base, path: "from", title: "开始", kind: "time", value: 1380 });
  const [hours] = within(screen.getByRole("group", { name: "开始" })).getAllByRole("spinbutton");
  hours!.focus();
  await hand.keyboard("{ArrowDown}");
  expect(sent).toEqual([["from", 1320]]);
});

it("写入失败时写明原因并回到原来的值；不可用的项不能操作", async () => {
  refuse = "无法写入文件";
  const hand = await show({ ...base, path: "a", title: "甲", kind: "toggle", value: true }, { ...base, enabled: false, path: "b", title: "乙", kind: "toggle", value: false });
  await hand.click(screen.getByRole("switch", { name: "甲" }));
  const told = await screen.findByRole("alert");
  expect([told.textContent, told.parentElement?.previousElementSibling?.textContent]).toEqual(["无法写入文件", "甲"]);
  expect(screen.getByRole("switch", { name: "甲" })).toHaveProperty("checked", true);
  await hand.click(screen.getByRole("switch", { name: "乙" }));
  expect(sent).toEqual([["a", false]]);
});

it("专用部件由使用者给出，没有给出的不占位置；不认识的种类只显示其值", async () => {
  items = [{ ...base, path: "", title: "", kind: "slot", slot: "about", value: null }, { ...base, path: "", title: "", kind: "slot", slot: "loginItem", value: null }, { ...base, path: "z", title: "将来", kind: "future", value: ["一", "二"] }] as unknown as FormItem[];
  render(<FormView section="x" slots={{ about: <p>关于本应用</p> }} />);
  expect((await screen.findByText("关于本应用")).parentElement?.children).toHaveLength(2);
  expect(screen.getByText("一、二")).toBeTruthy();
});
