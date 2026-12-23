import { act, render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { call } from "@/api";
import { FormView, start, useReport, useSettings, useUi } from ".";

function Probe() {
  const { app, revision } = useSettings(), [ui, setUi] = useUi(), { report } = useReport({ range: ui.usageRange, app: null, session: null, metric: "tokens", compact: false });
  return <><output>{`${app.alerts.quietHours} ${ui.usageRange.kind} ${report?.bars.length ?? "-"} ${revision}`}</output><button onClick={() => setUi({ usageRange: { kind: "month" } })}>换</button><FormView section="alerts" /></>;
}

it("状态随事件更新，用量随条件重取，清单由同一处写回", async () => {
  await start();
  render(<Probe />);
  const text = () => screen.getByRole("status").textContent ?? "";
  await screen.findByText(/^false week 7 /);
  await act(() => call("settings_change", { path: "alerts.quietHours", value: true }));
  expect(text()).toMatch(/^true week/);
  act(() => screen.getByText("换").click());
  await screen.findByText(/^true month 30 /);
  const toggle = await screen.findByRole("switch", { name: "会话提问时" });
  expect((toggle as HTMLInputElement).checked).toBe(true);
  await act(async () => toggle.click());
  const settings = await call("settings_get");
  expect(settings.app.alerts.question).toBe(false);
});
