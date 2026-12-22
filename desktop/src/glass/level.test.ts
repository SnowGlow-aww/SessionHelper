import { beforeEach, expect, it, vi } from "vitest";
import type { ThemeState } from "@/api";
import cool from "../../fixtures/demo/themes.json";

const told: unknown[] = [];
let able = true;
vi.mock("@/api", () => ({ call: async (name: string, args: unknown) => { told.push([name, args]); return null; } }));
vi.mock("./kit/engine", () => ({ getGlassEngine: () => (able ? {} : null) }));
beforeEach(() => { told.length = 0; able = true; vi.resetModules(); history.replaceState(null, "", "/"); });

const theme = (glass: Partial<ThemeState["glass"]>) => ({ ...(cool.cool as unknown as ThemeState), glass: { wanted: true, tint: 45, blocked: null, ...glass } });
const level = () => document.documentElement.dataset.glass;

it("设置、系统与显卡任何一项不允许时停用", async () => {
  const { applyGlass } = await import("./level");
  applyGlass(theme({}));
  expect(level()).toBe("full");
  applyGlass(theme({ wanted: false }));
  expect(level()).toBe("off");
  applyGlass(theme({ blocked: "transparency" }));
  expect(level()).toBe("off");
  expect(told).toEqual([]);
  able = false;
  applyGlass(theme({}));
  expect([level(), told]).toEqual(["off", [["glass_block", { reason: "webgl2" }]]]);
});

it("因过慢而停用之后，把设置关闭再打开即重试", async () => {
  const { applyGlass } = await import("./level");
  applyGlass(theme({ blocked: "slow" }));
  applyGlass(theme({ blocked: "slow", wanted: false }));
  expect(told).toEqual([]);
  applyGlass(theme({ blocked: "slow", wanted: true }));
  expect(told).toEqual([["glass_block", { reason: null }]]);
  applyGlass(theme({}));
  expect(level()).toBe("full");
});

it("网址写明的档优先，供截图使用", async () => {
  history.replaceState(null, "", "?glass=calm");
  const { applyGlass } = await import("./level");
  applyGlass(theme({ blocked: "slow" }));
  expect(level()).toBe("calm");
});

it("开关的颜色由主题推算：未开启时为面色与文字色相混", async () => {
  const { applyGlass } = await import("./level"), { glassTokens } = await import("./kit/controls/glass/tokens");
  applyGlass(theme({}));
  expect([glassTokens.light.surface, glassTokens.light.track, glassTokens.dark.surface]).toEqual(["#ffffff", "#dedfe0", "#26202d"]);
});
