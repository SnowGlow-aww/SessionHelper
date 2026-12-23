import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import user from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { useState } from "react";
import { beforeAll, expect, it, vi } from "vitest";
import { start } from "@/app/store";
import { Button, DataTable, Dialog, HelpTip, Menu, NumberField, Page, Pager, Popover, PrimaryButton, SearchField, Segments, Switch, ToolIcon, type Order } from ".";

vi.hoisted(() => history.replaceState(null, "", "?window=main&platform=windows"));
beforeAll(async () => { await start(); });

it("分段以方向键切换，只有选中的一段可用 Tab 到达", async () => {
  const pick = vi.fn(), hand = user.setup();
  function Probe() { const [value, set] = useState("a"); return <Segments label="范围" value={value} onChange={(next) => { pick(next); set(next); }} items={[{ value: "a", title: "当天" }, { value: "b", title: "7 天", count: 1200 }, { value: "c", title: "Codex", iconOnly: true }]} />; }
  render(<Probe />);
  await hand.tab();
  expect(document.activeElement?.getAttribute("aria-checked")).toBe("true");
  await hand.keyboard("{ArrowRight}");
  expect(pick).toHaveBeenLastCalledWith("b");
  await hand.click(screen.getByRole("radio", { name: "Codex" }));
  expect(pick).toHaveBeenLastCalledWith("c");
  expect(screen.getByRole("radiogroup", { name: "范围" }).textContent).toContain("1,200");
});

it("开关、搜索与问号", async () => {
  const set = vi.fn(), type = vi.fn(), go = vi.fn(), hand = user.setup();
  render(<><Switch label="提醒" checked={false} onChange={set} /><SearchField prompt="搜索" value="opus" onChange={type} onSubmit={go} /><HelpTip title="占比">占全部的比例</HelpTip></>);
  screen.getByRole("switch", { name: "提醒" }).focus();
  await hand.keyboard(" ");
  expect(set).toHaveBeenCalledWith(true);
  await hand.click(screen.getByRole("button", { name: "清除" }));
  expect(type).toHaveBeenCalledWith("");
  await hand.type(screen.getByRole("searchbox"), "{Enter}");
  expect(go).toHaveBeenCalledOnce();
  await hand.click(screen.getByRole("button", { name: "占比的说明" }));
  expect(within(await screen.findByRole("dialog")).getByText("占全部的比例")).toBeTruthy();
});

it("弹出的内容可自行关闭，Esc 也关闭", async () => {
  const hand = user.setup();
  render(<Popover trigger="日期" label="选择日期">{(close) => <button onClick={close}>应用</button>}</Popover>);
  const open = () => hand.click(screen.getByRole("button", { name: "选择日期" }));
  await open();
  await hand.click(await screen.findByRole("button", { name: "应用" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await open();
  await screen.findByRole("dialog");
  await hand.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("菜单可用键盘操作，操作的后果写在名称之下", async () => {
  const end = vi.fn(), hand = user.setup();
  render(<Menu trigger="…" label="操作" items={[{ title: "暂停", onSelect: vi.fn() }, { title: "结束进程", note: "不会保存", danger: true, onSelect: end }]} />);
  screen.getByRole("button", { name: "操作" }).focus();
  await hand.keyboard("{Enter}");
  await screen.findByText("不会保存");
  await hand.keyboard("{ArrowDown}{Enter}");
  expect(end).toHaveBeenCalledOnce();
});

it("对话框：回车执行主要按钮，Esc 关闭；Windows 上主要按钮居左", async () => {
  const save = vi.fn(), close = vi.fn(), hand = user.setup();
  render(<Dialog open title="新增定价" onClose={close} actions={<><Button onClick={close}>取消</Button><PrimaryButton onClick={save}>保存</PrimaryButton></>}><input aria-label="名称" /><textarea aria-label="说明" /></Dialog>);
  const dialog = await screen.findByRole("dialog", { name: "新增定价" });
  expect(within(dialog).getAllByRole("button").map((node) => node.textContent)).toEqual(["保存", "取消"]);
  await hand.type(screen.getByLabelText("名称"), "opus{Enter}");
  expect(save).toHaveBeenCalledOnce();
  // 多行的框中回车为换行；输入法选字时的回车不算
  await hand.type(screen.getByLabelText("说明"), "{Enter}");
  fireEvent.keyDown(screen.getByLabelText("名称"), { key: "Enter", isComposing: true });
  expect(save).toHaveBeenCalledOnce();
  await hand.keyboard("{Escape}");
  expect(close).toHaveBeenCalledOnce();
});

it("表格：排序、键盘执行与删除、右键菜单，行内按钮优先", async () => {
  const open = vi.fn(), remove = vi.fn(), inner = vi.fn(), sorted = vi.fn(), hand = user.setup();
  function Probe() {
    const [order, set] = useState<Order>({ column: "n", ascending: false });
    return <DataTable label="模型" rows={["甲", "乙", "丙"]} rowKey={(row) => row} order={order} onOrder={(next) => { sorted(next); set(next); }} isChild={(row) => row === "乙"} onOpen={open} onDelete={remove} menu={(row) => [{ title: `查看${row}`, onSelect: () => open(`菜单 ${row}`) }]}
      columns={[{ id: "name", title: "名称", width: 100, cell: (row) => <>{row}<button onClick={inner}>价格</button></> }, { id: "n", title: "数量", width: 50, sorts: true, help: "说明", cell: () => 1 }]} below={(row) => (row === "丙" ? "展开的内容" : null)} />;
  }
  render(<Probe />);
  const row = (name: string) => screen.getByText(name).closest<HTMLElement>("[role=row]")!;
  expect(screen.getByRole("columnheader", { name: /数量/ }).getAttribute("aria-sort")).toBe("descending");
  await hand.click(screen.getByRole("button", { name: "数量" }));
  expect(sorted).toHaveBeenLastCalledWith({ column: "n", ascending: true });
  row("甲").focus();
  await hand.keyboard("{Enter}{Delete}");
  expect([open.mock.calls, remove.mock.calls]).toEqual([[["甲"]], [["甲"]]]);
  await hand.click(within(row("丙")).getByRole("button"));
  expect([inner.mock.calls.length, open.mock.calls.length]).toEqual([1, 1]);
  // 次级行不可执行
  await hand.click(screen.getByText("乙"));
  expect(open).toHaveBeenCalledOnce();
  await hand.pointer({ target: screen.getByText("丙"), keys: "[MouseRight]" });
  await hand.click(await screen.findByRole("menuitem", { name: "查看丙" }));
  expect(open).toHaveBeenLastCalledWith("菜单 丙");
  expect(screen.getByText("展开的内容")).toBeTruthy();
});

it("翻页：改变每页条数后回到第一页", async () => {
  const page = vi.fn(), size = vi.fn(), hand = user.setup();
  render(<Pager total={1200} unit="条" page={3} size={20} sizes={[20, 50]} onPage={page} onSize={size} />);
  expect(screen.getByText("4 / 60")).toBeTruthy();
  await hand.click(screen.getByRole("button", { name: "下一页" }));
  expect(page).toHaveBeenLastCalledWith(4);
  await hand.click(screen.getByRole("combobox", { name: "每页条数" }));
  await hand.click(await screen.findByRole("option", { name: "每页 50 条" }));
  expect([size.mock.calls.at(-1), page.mock.calls.at(-1)]).toEqual([[50], [0]]);
});

it("数值在连续增减时不被送来的旧值打断", () => {
  vi.useFakeTimers();
  try {
    const change = vi.fn(), field = (value: number) => <NumberField label="宽度" value={value} min={0} max={100} step={10} unit="" onChange={change} />;
    const { rerender } = render(field(50)), box = screen.getByRole("spinbutton");
    fireEvent.keyDown(box, { key: "ArrowUp" });
    rerender(field(40));
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box).toHaveProperty("value", "70");
    act(() => vi.advanceTimersByTime(300));
    expect(change.mock.calls).toEqual([[70]]);
    rerender(field(70));
    rerender(field(20));
    expect(box).toHaveProperty("value", "20");
  } finally { vi.useRealTimers(); }
});

it("数值由正在键入的数增减，不丢弃", () => {
  vi.useFakeTimers();
  try {
    const change = vi.fn();
    render(<NumberField label="浓度" value={45} min={0} max={100} step={5} unit="%" onChange={change} />);
    const box = screen.getByRole("spinbutton"), type = (value: string) => fireEvent.change(box, { target: { value } });
    type("30");
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box).toHaveProperty("value", "35");
    type("60");
    fireEvent.pointerDown(document.querySelector(".ui-steps button")!);
    fireEvent.pointerUp(document.querySelector(".ui-steps button")!);
    fireEvent.blur(box);
    expect(box).toHaveProperty("value", "65");
    type("不是数");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box).toHaveProperty("value", "60");
    act(() => vi.advanceTimersByTime(300));
    expect(change.mock.calls).toEqual([[60]]);
  } finally { vi.useRealTimers(); }
});

it("翻到末页的按钮留住焦点而不再执行，移开后停用", async () => {
  const turned = vi.fn(), hand = user.setup();
  function Probe() { const [page, set] = useState(0); return <Pager total={60} unit="条" page={page} size={20} sizes={[20]} onPage={(next) => { turned(next); set(next); }} onSize={vi.fn()} />; }
  render(<Probe />);
  const next = screen.getByRole("button", { name: "下一页" }) as HTMLButtonElement;
  next.focus();
  await hand.keyboard("{Enter}{Enter}{Enter}{Enter}");
  expect([turned.mock.calls, document.activeElement === next, next.getAttribute("aria-disabled"), next.disabled]).toEqual([[[1], [2]], true, "true", false]);
  await hand.tab({ shift: true });
  expect([next.disabled, document.activeElement?.getAttribute("aria-label")]).toEqual([true, "上一页"]);
});

it("渐隐的位置与玻璃停用时的底板", () => {
  const parts = readFileSync("src/styles/parts.css", "utf8");
  render(<Page title="页面" tools={<button>同步</button>}>内容</Page>);
  const page = document.querySelector<HTMLElement>(".ui-page")!;
  expect(["--fade-from", "--fade-by", "--fade-to"].map((name) => page.style.getPropertyValue(name))).toEqual(["-30px", "-14px", "2px"]);
  // 玻璃取图时认不出 calc()
  expect(/mask-image: ([^;]+);/.exec(parts)?.[1]).not.toContain("calc(");
  expect(parts).toContain(".glass-off {");
});

it("单色图标以文字的颜色重画，其余照原样", () => {
  const { container } = render(<><ToolIcon app="codex" /><ToolIcon app="claude" /><ToolIcon app="antigravity" /><ToolIcon app="nothing" /></>);
  expect(container.querySelectorAll("svg path")).toHaveLength(1);
  expect(container.querySelectorAll("svg image")).toHaveLength(2);
  expect(container.children).toHaveLength(4);
});
