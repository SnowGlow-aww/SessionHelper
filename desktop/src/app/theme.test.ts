import { expect, it } from "vitest";
import type { ThemeState } from "@/api";
import cool from "../../fixtures/demo/themes.json";
import { applyTheme, points, variables } from "./theme";

const theme = cool.cool as unknown as ThemeState;

it("字号按层级推算，与原版 Layout.points 相同", () => {
  const fonts = { body: 15, note: 13, figure: 20 };
  expect([8, 10, 11, 12, 13, 14, 20].map((size) => points(fonts, size))).toEqual([10, 12, 13, 14, 15, 16, 22]);
  // 说明的字号大于正文时，中间一级不小于说明
  expect(points({ body: 13, note: 16, figure: 20 }, 12)).toBe(16);
});

it("主题写成 <html> 的样式变量，并按明暗切换", () => {
  applyTheme({ ...theme, mode: "dark" });
  const root = document.documentElement, value = (name: string) => root.style.getPropertyValue(name);
  expect([root.dataset.theme, value("--surface"), value("--series-0")]).toEqual(["dark", theme.dark.surface, theme.series.dark[0]]);
  applyTheme({ ...theme, mode: "light", corner: 6 });
  expect([root.dataset.theme, value("--surface"), value("--accent-text"), value("--f13"), value("--pill")]).toEqual(["light", theme.light.surface, theme.light["accent-text"], "15px", "4.199999999999999px"]);
});

it("圆角足够时按钮为胶囊形", () => {
  expect(variables(theme, "light")).toMatchObject({ "--corner": "18px", "--pill": "999px", "--scale": String(15 / 13) });
});
