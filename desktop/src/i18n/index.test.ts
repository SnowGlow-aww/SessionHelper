import { afterEach, expect, it } from "vitest";
import phrases from "../../fixtures/phrases.json";
import { compare, fill, setLanguage, t, tc, unit } from ".";

afterEach(() => setLanguage("zh-Hans"));

it("填入的规则与 Rust 一侧相同", () => {
  for (const { source, values, result } of phrases) expect(fill(source, values)).toBe(result);
});

it("译文", () => {
  expect([t("{0} 个 workflow", 2), tc("关闭", "状态"), t("关闭")]).toEqual(["2 个 workflow", "关闭", "关闭"]);
  setLanguage("en");
  expect([t("{0} 个 workflow", 1), t("{0} 个 workflow", 2), tc("关闭", "状态"), t("关闭"), t("没有译文的原文")]).toEqual(["1 workflow", "2 workflows", "Off", "Close", "没有译文的原文"]);
  expect([unit("days", 1), unit("days", 2), unit("MB", 1)]).toEqual(["day", "days", "MB"]);
  expect(document.documentElement.lang).toBe("en");
});

it("名称的次序", () => {
  expect(["会话 12", "备份", "会话 3", "b10", "B2", "a"].sort(compare)).toEqual(["备份", "会话 3", "会话 12", "a", "B2", "b10"]);
});
