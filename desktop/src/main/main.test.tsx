import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { call, type PricingRow, type UpdateState } from "@/api";
import { start } from "@/app";
import MainWindow from ".";
import { flaw, isPrice } from "./pricing/Editor";
import { blank, search, sorted } from "./pricing";
import { emit, instead, seen, sent } from "./testing";

vi.mock("@/api", async (original) => (await import("./testing")).watched(await original()));
beforeAll(() => start());
beforeEach(() => { seen.length = 0; });
afterEach(async () => { cleanup(); instead.clear(); await settled(); });

const settled = () => act(() => new Promise<void>((done) => setTimeout(done, 40)));
let request = 0;
/** 由面板、托盘或通知要求换页 */
const go = async (page: string, session: string | null = null) => { act(() => emit("state/navigation", { page: page as "usage", session, request: ++request })); await settled(); };
const show = async (page: string) => { const user = userEvent.setup(); render(<MainWindow />); await settled(); await go(page); return user; };
const heading = () => screen.getByRole("heading", { level: 1 }).textContent;
const nav = () => within(screen.getByRole("navigation", { name: "导航" }));

it("点按侧栏由页面自己换页并记住；别处的要求按次数处理", async () => {
  const user = await show("general");
  expect(heading()).toBe("通用");
  await user.click(nav().getByRole("button", { name: "提醒" }));
  expect([heading(), nav().getByRole("button", { name: "提醒" }).getAttribute("aria-current"), sent("ui_set").at(-1)]).toEqual(["提醒", "page", { patch: { windowPage: "alerts" } }]);
  // 同一次要求再次送达，不把用户拉回去
  act(() => emit("state/navigation", { page: "general", session: null, request }));
  expect(heading()).toBe("提醒");
  await go("usage", "1");
  expect(heading()).toBe("用量统计");
  expect(await screen.findByRole("button", { name: "查看全部用量" })).toBeTruthy();
});

it("十二页都能打开，没有要求写明却缺少的部件", async () => {
  await show("usage");
  for (const button of nav().getAllByRole("button")) {
    act(() => button.click());
    await settled();
    expect(heading()).toBe(button.textContent);
    expect(screen.queryByRole("alert")).toBeNull();
  }
  expect(nav().getAllByRole("button")).toHaveLength(12);
});

it("有对话框时不因别处的要求换页；Esc 时先确认未保存的修改", async () => {
  const user = await show("pricing");
  await user.click(await screen.findByRole("button", { name: "新增定价" }));
  await user.type(screen.getByRole("textbox", { name: "模型 ID" }), "my-model");
  await go("general");
  expect(screen.getByRole("textbox", { name: "模型 ID" })).toHaveProperty("value", "my-model");
  await user.keyboard("{Escape}");
  const ask = await screen.findByRole("alertdialog");
  await user.click(within(ask).getByRole("button", { name: "继续编辑" }));
  await settled();
  expect(screen.getByRole("textbox", { name: "模型 ID" })).toHaveProperty("value", "my-model");
  await user.click(screen.getByRole("button", { name: "取消" }));
  await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "放弃修改" }));
  await vi.waitFor(() => expect(screen.queryByRole("textbox", { name: "模型 ID" })).toBeNull());
  expect(sent("pricing_save")).toEqual([]);
});

it("没有修改时 Esc 直接关闭；回车保存，先核对各项", async () => {
  const user = await show("pricing");
  await user.click(await screen.findByRole("button", { name: "新增定价" }));
  screen.getByRole("textbox", { name: "模型 ID" }).focus();
  await user.keyboard("{Escape}");
  await vi.waitFor(() => expect(screen.queryByRole("textbox", { name: "模型 ID" })).toBeNull());
  await user.click(screen.getByRole("button", { name: "新增定价" }));
  await user.type(screen.getByRole("textbox", { name: "模型 ID" }), "claude-opus-5-6{Enter}");
  expect(screen.getByRole("alert").textContent).toBe("请填写显示名称");
  expect(screen.getByText("该模型 ID 已有定价，保存后将覆盖原有价格。")).toBeTruthy();
  await user.type(screen.getByRole("textbox", { name: "显示名称" }), " Opus ");
  const input = screen.getByRole("textbox", { name: "输入成本" });
  await user.clear(input); await user.type(input, "1e3{Enter}");
  expect(screen.getByRole("alert").textContent).toBe("价格必须为非负数");
  await user.clear(input); await user.type(input, "4.5{Enter}");
  await vi.waitFor(() => expect(sent("pricing_save")).toEqual([{ row: { id: "claude-opus-5-6", name: "Opus", input: "4.5", output: "0", cacheRead: "0", cacheWrite: "0" } }]));
  await screen.findByText("定价已添加。");
});

it("保存失败时对话框不关闭，内容保留", async () => {
  instead.set("pricing_save", () => { throw { code: "io", message: "无法写入" }; });
  const user = await show("pricing");
  await user.click((await screen.findAllByText("claude-sonnet-5-6"))[0]!);
  const name = await screen.findByRole("textbox", { name: "显示名称" });
  await user.type(name, " 2{Enter}");
  expect((await screen.findByRole("alert")).textContent).toBe("无法写入");
  expect(name).toHaveProperty("value", "claude-sonnet-5-6 2");
});

it("删除、重建、恢复备份与恢复默认都先确认", async () => {
  const user = await show("pricing");
  await user.click(await screen.findByRole("button", { name: "删除 gpt-5-codex 的定价" }));
  await user.keyboard("{Enter}{Escape}");
  await settled();
  expect(sent("pricing_delete")).toEqual([]);
  await user.click(screen.getByRole("button", { name: "删除 gpt-5-codex 的定价" }));
  await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "删除" }));
  expect(sent("pricing_delete")).toEqual([{ id: "gpt-5-codex" }]);
  for (const [page, open, act, command] of [["usageSettings", "重建 Codex 用量…", "备份并重建", "usage_rebuild_codex"], ["general", "恢复默认设置…", "恢复默认", "settings_reset"]] as const) {
    await go(page);
    await user.click(await screen.findByRole("button", { name: open }));
    expect(sent(command)).toEqual([]);
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: act }));
    await vi.waitFor(() => expect(sent(command)).toHaveLength(1));
    await settled();
  }
  await go("backup");
  await user.click((await screen.findAllByRole("button", { name: "恢复…" }))[2]!);
  const ask = await screen.findByRole("alertdialog");
  expect(ask.textContent).toContain("将以“Laptop”于");
  await user.click(within(ask).getByRole("button", { name: "恢复并重新启动" }));
  expect(sent("backup_restore")).toEqual([{ id: "b3" }]);
});

it("导入目录中的价格：选定后才可导入", async () => {
  const user = await show("pricing");
  await user.click(await screen.findByRole("button", { name: "从 models.dev 导入…" }));
  const dialog = await screen.findByRole("dialog", { name: "从 models.dev 导入定价" }), go = within(dialog).getByRole("button", { name: "导入" }) as HTMLButtonElement;
  const choice = await within(dialog).findByRole("radio", { name: /Opus 5\.6/ });
  expect(go.disabled).toBe(true);
  await user.click(choice);
  await user.click(go);
  expect(sent("catalog_import")).toEqual([{ keys: ["anthropic/claude-opus-5-6"] }]);
  await screen.findByText("已导入 Opus 5.6 的定价。");
});

it("选择同步的模型：勾选由 Rust 计算，保存时一并写入；开启自动同步先确认", async () => {
  const user = await show("pricing");
  await user.click(await screen.findByRole("button", { name: "选择模型…" }));
  const dialog = await screen.findByRole("dialog", { name: "选择自动同步定价的模型" });
  await user.click(await within(dialog).findByRole("checkbox", { name: /Opus 5\.6/ }));
  await user.click(within(dialog).getByRole("checkbox", { name: /Haiku 5\.5/ }));
  await vi.waitFor(() => expect(sent("catalog_pick")).toHaveLength(2));
  await user.click(within(dialog).getByRole("button", { name: "保存" }));
  await vi.waitFor(() => expect(sent("catalog_configure")).toMatchObject([{ config: { selected: ["anthropic/claude-sonnet-5-6", "anthropic/claude-opus-5-6", "anthropic/claude-haiku-5-5"] } }]));
  await screen.findByText("自动定价同步选择已保存。");
  const toggle = screen.getByRole("switch", { name: "自动同步 models.dev 定价" });
  await user.click(toggle);
  await vi.waitFor(() => expect(sent("catalog_configure").at(-1)).toMatchObject({ config: { autoSync: false } }));
  await settled();
  await user.click(screen.getByRole("switch", { name: "自动同步 models.dev 定价" }));
  expect(sent("catalog_configure")).toHaveLength(2);
  await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "开启自动同步" }));
  await vi.waitFor(() => expect(sent("catalog_configure").at(-1)).toMatchObject({ config: { autoSync: true } }));
});

it("添加手机：核对指纹之后才给出第二步；关闭时一并停止", async () => {
  const user = await show("phone");
  await user.click(await screen.findByRole("button", { name: "添加手机…" }));
  const dialog = await screen.findByRole("dialog", { name: "添加手机" });
  expect(within(dialog).queryByRole("img", { name: "二维码" })).toBeNull();
  await user.click(within(dialog).getByRole("button", { name: "扫码下载" }));
  await within(dialog).findByText("SHA-256 指纹");
  await user.click(within(dialog).getByRole("button", { name: "指纹一致，下一步" }));
  await vi.waitFor(() => expect(within(dialog).getAllByRole("img", { name: "二维码" })).toHaveLength(2));
  const state = await call("phone_get");
  act(() => emit("state/phone", { ...state, justAdded: state.devices[0]! }));
  await within(dialog).findByText("已添加 iPhone");
  await user.click(within(dialog).getByRole("button", { name: "完成" }));
  expect(sent("phone_pair_end")).toHaveLength(1);
});

it("手机名称移开焦点后提交，空白的不提交；移除先确认", async () => {
  const user = await show("phone");
  const [first] = await screen.findAllByRole("textbox", { name: "手机名称" });
  await user.clear(first!); await user.tab();
  expect(sent("phone_rename")).toEqual([]);
  await user.clear(first!); await user.type(first!, "  办公手机 {Enter}");
  await vi.waitFor(() => expect(sent("phone_rename")).toEqual([{ id: "d1", name: "办公手机" }]));
  await user.click(screen.getAllByRole("button", { name: "移除" })[1]!);
  await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "移除" }));
  expect(sent("phone_remove")).toEqual([{ id: "d2" }]);
});

it("系统禁止通知时说明并可前往设置；导入后写明没有照搬的项", async () => {
  const denied = { ...(await call("notify_get")), permission: "denied" };
  instead.set("notify_get", () => denied);
  const user = await show("watch"); await go("performance");
  expect(await screen.findByText("系统未允许 Sessions Helper 发送通知")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "打开系统设置" }));
  expect(sent("notify_settings")).toHaveLength(1);
  instead.set("settings_import", () => ({ outcome: "done", notes: ["备份文件夹在本机不存在"] }));
  await go("general");
  await user.click(await screen.findByRole("button", { name: "导入…" }));
  expect((await screen.findByText(/^已导入/)).textContent).toBe("已导入\n备份文件夹在本机不存在");
  await go("alerts"); await go("general");
  expect(screen.queryByText(/^已导入/)).toBeNull();
});

it("自定义主题：显示各色与对比度提示，写回一种颜色", async () => {
  const user = await show("theme");
  await user.click(await screen.findByRole("button", { name: "复制并自定义" }));
  const field = await screen.findByRole("textbox", { name: "主要文字 色值" });
  expect(screen.getAllByText(/^对比度 /).length).toBeGreaterThan(0);
  await user.clear(field); await user.type(field, "nonsense"); await user.tab();
  expect(sent("theme_change")).toEqual([]);
  await user.clear(screen.getByRole("textbox", { name: "主要文字 色值" })); await user.type(screen.getByRole("textbox", { name: "主要文字 色值" }), "0AF{Enter}");
  await vi.waitFor(() => expect(sent("theme_change")).toMatchObject([{ change: { kind: "color", side: "light", slot: "text", value: "#00aaff" } }]));
});

it("价格表的查找与排序", () => {
  const rows = [["claude-opus-5-6", "Opus", "5"], ["gpt-5", "GPT-5", "1.25"], ["gpt-5-codex", "Codex", "10"], ["x-opus", "", "0"]].map(([id, name, input]) => ({ ...blank(id), name, input }) as PricingRow), ids = (list: PricingRow[]) => list.map((row) => row.id);
  // 词首匹配，不匹配词中的；完全一致的排在最前
  expect([ids(search(rows, "opus")), ids(search(rows, "pus")), ids(search([...rows].reverse(), " GPT-5 ")), ids(search(rows, ""))]).toEqual([["claude-opus-5-6", "x-opus"], [], ["gpt-5", "gpt-5-codex"], ids(rows)]);
  expect([ids(sorted(rows, { column: "input", ascending: true })), ids(sorted(rows, null))]).toEqual([["x-opus", "gpt-5", "claude-opus-5-6", "gpt-5-codex"], ids(rows)]);
  expect(["0", "1.25", " 3 ", "-1", "+1", "1e3", ".5", "1.", ""].map(isPrice)).toEqual([true, true, true, false, false, false, false, false, false]);
  expect([flaw(blank()), flaw(blank("a")), flaw({ ...blank("a"), name: "b" })]).toEqual(["请填写模型 ID", "请填写显示名称", ""]);
});

it("更新：检查、下载与失败的说明；有已暂停的进程时先确认", async () => {
  const user = await show("general"), notes = { version: "0.2.1", date: null, changes: { "zh-Hans": ["修正一处问题"], en: ["Fixed a problem"] } };
  const base = { version: "0.2.0", way: "quiet", phase: "idle", progress: 0, last: 1, problem: null, available: null, ready: false, installed: null } as const;
  const tell = async (patch: Partial<UpdateState>) => { act(() => emit("state/updates", { ...base, ...patch })); await settled(); };
  const button = (name: string) => screen.queryByRole("button", { name });
  expect([screen.queryByText("已是最新版本") !== null, button("立即更新"), button("打开下载页")]).toEqual([true, null, null]);
  await user.click(button("检查更新")!);
  await settled();
  expect(sent("updates_check")).toHaveLength(1);

  // 从未检查成功，而手动检查失败
  await tell({ last: null, problem: "更新信息无法识别" });
  expect([screen.queryByText("尚未检查更新") !== null, screen.queryByText("未能更新：更新信息无法识别") !== null]).toEqual([true, true]);
  await tell({ last: null });
  instead.set("updates_check", () => Promise.reject({ code: "busy", message: "正在进行同类操作，请稍候" }));
  await user.click(button("检查更新")!);
  expect(await screen.findByText("正在进行同类操作，请稍候")).toBeTruthy();

  await tell({ available: notes });
  expect(["0.2.1 可用", "将在空闲时自动安装。", "修正一处问题"].filter((text) => !screen.queryByText(text))).toEqual([]);
  instead.set("updates_install", ({ force }: { force: boolean }) => (force ? 0 : 2));
  await user.click(button("立即更新")!);
  const ask = await screen.findByRole("alertdialog");
  expect(ask.textContent).toContain("由它暂停的进程将随之继续运行");
  await user.click(within(ask).getByRole("button", { name: "立即更新" }));
  await vi.waitFor(() => expect(sent("updates_install")).toEqual([{ force: false }, { force: true }]));
  await vi.waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());

  await tell({ available: notes, phase: "downloading", progress: 42 });
  // 屏幕阅读器读出状态的改变，但不逐次读出百分比
  const live = screen.getAllByRole("status").map((element) => element.textContent), bar = screen.getByRole("progressbar");
  expect([live.includes("正在下载…"), bar.getAttribute("aria-valuenow"), bar.textContent, bar.closest("[role=status]"), (button("检查更新") as HTMLButtonElement).disabled]).toEqual([true, "42", " 42%", null, true]);
  await tell({ available: notes, problem: "下载的文件与更新信息不符" });
  expect([screen.queryByText("未能更新：下载的文件与更新信息不符") !== null, screen.queryByText("将在空闲时自动安装。"), button("打开下载页") !== null]).toEqual([true, null, true]);
  await tell({ available: notes, ready: true, way: "asks" });
  expect([screen.queryByText("0.2.1 已安装，重新启动后生效") !== null, button("重新启动") !== null, button("立即更新"), button("打开下载页")]).toEqual([true, true, null, null]);
  // 以留下的一份运行，而用户已重新安装：不知其版本
  await tell({ ready: true, way: "locked" });
  expect([screen.queryByText("已重新安装，重新启动后生效") !== null, screen.queryByText("将在空闲时自动重新启动。") !== null, button("重新启动") !== null, button("打开下载页")]).toEqual([true, true, true, null]);
  await tell({ available: notes, way: "unknown" });
  expect([button("立即更新"), screen.queryByText("无法得知应用的安装方式，只提醒，不自动安装。") !== null]).toEqual([null, true]);
  await user.click(button("打开下载页")!);
  expect(sent("link_open")).toEqual([{ target: "download" }]);
  await tell({ installed: { ...notes, version: "0.2.0" } });
  expect([screen.queryByText("已是最新版本") !== null, screen.queryByText("修正一处问题") !== null]).toEqual([true, true]);
});
