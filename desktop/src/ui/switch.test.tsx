// 玻璃开关：jsdom 没有 WebGL2，玻璃总是停用，因此在此另行指定它的档。
import { act, render, screen } from "@testing-library/react";
import user from "@testing-library/user-event";
import { useState } from "react";
import { beforeAll, expect, it, vi } from "vitest";
import { start } from "@/app/store";

let level = "full";
vi.mock("@/glass", async (original) => ({ ...await original<typeof import("@/glass")>(), useGlass: () => level }));
const { Switch } = await import(".");
beforeAll(async () => { await start(); });

const knob = () => screen.getByRole("switch", { name: "同步" }), shown = () => knob().getAttribute("aria-checked");
const pause = (time: number) => act(() => new Promise<void>((done) => setTimeout(done, time)));

it("取消或失败后移回原处；进行期间保持，成功后不再移动", async () => {
  const hand = user.setup(), asked = vi.fn();
  let finish: (succeeded: boolean) => void = () => undefined;
  function Probe({ confirms }: { confirms?: boolean }) {
    const [on, set] = useState(false), [busy, wait] = useState(false);
    return <Switch label="同步" checked={on} disabled={busy} onChange={(next) => { asked(next); if (confirms) return; wait(true); finish = (succeeded) => { if (succeeded) set(next); wait(false); }; }} />;
  }
  const { rerender } = render(<Probe confirms />);
  await hand.click(knob());
  await pause(220);
  expect([shown(), asked.mock.calls]).toEqual(["false", [[true]]]);
  // 再点一次仍为开启，而不是关闭
  await hand.click(knob());
  await pause(220);
  expect([shown(), asked.mock.calls]).toEqual(["false", [[true], [true]]]);
  rerender(<Probe />);
  await hand.click(knob());
  await pause(220);
  expect(shown()).toBe("true");
  act(() => finish(false));
  await pause(220);
  expect(shown()).toBe("false");
  await hand.click(knob());
  act(() => finish(true));
  await pause(220);
  expect(shown()).toBe("true");
});

it("停用再恢复、改换外观之后，焦点仍在开关上", async () => {
  const hand = user.setup(), draw = (disabled: boolean) => <Switch label="同步" checked={false} disabled={disabled} onChange={vi.fn()} />;
  const { rerender } = render(draw(false));
  await hand.tab();
  expect(document.activeElement).toBe(knob());
  level = "off";
  rerender(draw(false));
  expect([knob().className, document.activeElement === knob()]).toEqual(["ui-switch", true]);
  level = "full";
  rerender(draw(false));
  expect([knob().className === "ui-switch", document.activeElement === knob()]).toEqual([false, true]);
  // 浏览器在控件停用时移走焦点，jsdom 不会
  rerender(draw(true));
  (document.activeElement as HTMLElement).blur();
  rerender(draw(false));
  expect(document.activeElement).toBe(knob());
  // 自行移开的不再取回
  act(() => knob().blur());
  rerender(draw(true));
  rerender(draw(false));
  expect(document.activeElement).toBe(document.body);
});
