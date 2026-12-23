import { expect, it } from "vitest";
import reports from "../../fixtures/demo/reports.json";
import type { Money, UsageFigures, UsageReport } from "@/api";
import { average, brief, describe as full, explain, figure, height, mainMetrics, metricTitle, share, unitPrice, unitTitle, value } from "./facts";
import { rowsOf, sorter } from "./Tables";

const usd: Money = { currency: "USD", symbol: "$", rate: 1, fewerDigits: 0 }, cny: Money = { currency: "CNY", symbol: "¥", rate: 7, fewerDigits: 2 };
const week = (metric: string) => (reports as unknown as UsageReport[]).find(({ query: q }) => q.metric === metric && q.range.kind === "week" && !q.app && !q.session)!;
// 数值自行写定，演示数据重新生成后不必改动
const report = week("tokens"), totals: UsageFigures = { ...report.totals, tokens: 400_394_055, cost: 236.32, requests: 3961, hitRate: 0.976, timing: { speed: 63.2, firstToken: 1.8, duration: 11, estimated: true, samples: 3961 } }, none: UsageFigures = { tokens: 0, cost: 0, requests: 0, hitRate: null, share: 0, timing: { speed: null, firstToken: null, duration: null, estimated: false, samples: 0 } };

it("Tokens 居首；没有请求时写“—”，推算的标以约等号", () => {
  expect(mainMetrics.map(metricTitle)).toEqual(["Tokens", "费用", "请求", "缓存命中率", "TPS", "TTFT"]);
  expect([...mainMetrics, "duration" as const].map((metric) => value(totals, metric, usd))).toEqual(["400M", "$236.32", "3,961", "97.6%", "≈63 tok/s", "≈1.8 秒", "≈11 秒"]);
  expect([...mainMetrics, "duration" as const].every((metric) => value(none, metric, usd) === "—")).toBe(true);
  expect(average(none, usd)).toBe("—");
  // 数额较大时略去小数，按显示的币种判断
  expect([value({ ...totals, cost: 12_345.6 }, "cost", usd), value({ ...totals, cost: 2000 }, "cost", cny), value({ ...totals, cost: 1000 }, "cost", cny)]).toEqual(["$12,346", "¥14,000", "¥7,000"]);
});

it("大号数值只把单位改用小字", () => {
  expect([figure(totals, "speed", usd), figure(totals, "firstToken", usd), figure(totals, "tokens", usd), figure(none, "speed", usd)]).toEqual([["≈63", " tok/s"], ["≈1.8", " 秒"], ["400M", ""], ["—", ""]]);
  expect(explain(totals, "tokens", usd)).toBe("400,394,055\n新增输入、输出、缓存写入与缓存命中之和");
  expect(explain(totals, "speed", usd)).toContain("依据 3,961 次请求");
});

it("图中一段的数值：费用已换算，不再乘以汇率", () => {
  const cost = week("cost"), rate = week("hitRate"), bar = cost.bars[0]!;
  expect(full(bar, cost, cny)).toBe(`¥${height(bar, true)!.toFixed(0)}`);
  expect(full(bar, cost, usd)).toBe(`$${height(bar, true)!.toFixed(2)}`);
  expect(full(rate.bars[0]!, rate, usd)).toMatch(/^97\.\d%$/);
  expect(full({ ...rate.bars[0]!, ratio: null }, rate, usd)).toBe("—");
  expect([brief(12_345_678, "tokens", usd), brief(250.4, "cost", usd), brief(12, "requests", usd), share(0.0004), share(0.5)]).toEqual(["12.3M", "$250", "12", "<0.1%", "50.0%"]);
  expect([unitTitle("day", 7), unitTitle("day", 1)]).toEqual(["按天", "合计"]);
});

it("单价至少两位小数，最多四位", () => {
  expect(["4", "0.075", "1.5625", "0", "2.5", "abc"].map(unitPrice)).toEqual(["$4.00", "$0.075", "$1.5625", "$0.00", "$2.50", "$abc"]);
});

it("effort 归在模型之下；只有一种的写在名称之后", () => {
  const rows = rowsOf(report, "models", new Map());
  const written = rows.map((row) => [row.name, row.note, row.children!.map((child) => child.name)]);
  expect(written).toHaveLength(5);
  expect(written).toEqual(expect.arrayContaining([["Opus 5.6", null, ["xhigh", "high"]], ["Haiku 5.5", "high", []], ["GPT-5 Codex", "high", []], ["Gemini 4 Neon", "high", []], ["Sonnet 5.6", "medium", []]]));
  expect(rows[0]!.app).toBe("claude");
  // 只有一种工具时不必标明
  expect(rowsOf({ ...report, models: report.models.slice(0, 2) }, "models", new Map())[0]!.app).toBeUndefined();
});

it("排序：没有数据的一律在最后，名称中的数字按大小", () => {
  const rows = [["会话 10", 5], ["会话 9", null], ["会话 2", 8]].map(([name, speed], id) => ({ id: String(id), name: String(name), figures: { ...none, timing: { ...none.timing, speed: speed as number | null } } }));
  const by = (column: string, ascending: boolean) => [...rows].sort(sorter({ column, ascending })).map((row) => row.name);
  expect([by("speed", false), by("speed", true), by("name", true)]).toEqual([["会话 2", "会话 10", "会话 9"], ["会话 10", "会话 2", "会话 9"], ["会话 2", "会话 9", "会话 10"]]);
});
