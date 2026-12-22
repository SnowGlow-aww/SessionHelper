// 各指标的名称、写法与说明，主窗口与面板共用。
import type { BarUnit, Money, UsageBar, UsageFigures, UsageMetric, UsageReport } from "@/api";
import { t } from "@/i18n";
import { additive, fixed, integer, metric as write, money, rate, tokens } from "@/lib/format";

/** Tokens 居首；次要的几项平时收起 */
export const mainMetrics = ["tokens", "cost", "requests", "hitRate", "speed", "firstToken"] as const satisfies UsageMetric[];

export const metricTitle = (metric: UsageMetric): string => ({
  tokens: "Tokens", cost: t("费用"), requests: t("请求"), hitRate: t("缓存命中率"), speed: "TPS", firstToken: "TTFT", duration: t("单次耗时"),
})[metric];

export const unitTitle = (unit: BarUnit, bars: number): string => (bars < 2 ? t("合计") : { hour: t("按小时"), day: t("按天"), week: t("按周"), month: t("按月") }[unit]);

const amount = (figures: UsageFigures, metric: UsageMetric): number | null =>
  metric === "tokens" || metric === "cost" || metric === "requests" ? figures[metric] : metric === "hitRate" ? figures.hitRate : figures.timing[metric];

/** 没有请求时写“—”：0 表示有数据而结果为零 */
export function value(totals: UsageFigures, metric: UsageMetric, m: Money): string {
  const found = amount(totals, metric);
  if (!totals.requests || found === null) return "—";
  // 数额较大时略去小数，以免挤占位置；完整数额见提示
  if (metric === "cost") return money.full(found, found * m.rate >= 10_000 ? 0 : 2, m);
  return (additive(metric) || metric === "hitRate" || !totals.timing.estimated ? "" : "≈") + write(metric, found, m);
}

/** 大号数值的数字与单位，后者用小一号的字 */
export function figure(totals: UsageFigures, metric: UsageMetric, m: Money): [string, string] {
  const text = value(totals, metric, m), cut = text.lastIndexOf(" ");
  return cut < 0 || additive(metric) || metric === "hitRate" ? [text, ""] : [text.slice(0, cut), text.slice(cut)];
}

export const count = (totals: UsageFigures, amount: number) => (totals.requests ? tokens(amount) : "—");
export const average = (totals: UsageFigures, m: Money, digits = 3) => (totals.requests ? money.full(totals.cost / totals.requests, digits, m) : "—");

/** 悬停时的说明，首行为完整的数值 */
export function explain(totals: UsageFigures, metric: UsageMetric, m: Money): string {
  const samples = integer(totals.timing.samples), timed = !totals.requests ? "" : "\n" + (totals.timing.estimated ? t("依据 {0} 次请求，由会话日志的时间戳推算，与实际略有出入。只含仍保留明细的请求", samples) : t("依据 {0} 次请求。只含仍保留明细的请求", samples));
  switch (metric) {
    case "tokens": return [integer(totals.tokens), t("新增输入、输出、缓存写入与缓存命中之和")].join("\n");
    case "cost": return [money.full(totals.cost, 2, m), totals.requests ? t("平均每次 {0}", average(totals, m, 4)) : "", t("按各模型的 API 单价估算")].filter(Boolean).join("\n");
    case "requests": return t("发往模型的请求数");
    case "hitRate": return t("命中缓存的输入占全部输入的比例");
    case "speed": return t("每秒输出的 Token：总输出 ÷ 总耗时，只计输出较多的请求") + timed;
    case "firstToken": return t("从发出请求到收到首个 Token 的时间，取中位数") + timed;
    case "duration": return t("单次请求从发出到结束的时间，取中位数") + timed;
  }
}

/** 图中一段的高度，单位与 ticks 相同；没有数据为 null */
export const height = (bar: UsageBar, additive: boolean): number | null => (additive ? bar.values.reduce((sum, value) => sum + value, 0) : bar.ratio);

/** 图中一段的完整数值。费用在 bars 中已换算为显示币种 */
export function describe(bar: UsageBar, { query: { metric }, additive }: UsageReport, m: Money): string {
  const found = height(bar, additive);
  if (found === null) return "—";
  return metric === "cost" ? money.shown(found, 2, m) : additive ? integer(Math.round(found)) : write(metric, found, m);
}

/** 各模型在一段中的数值，用于狭窄处 */
export const brief = (amount: number, metric: UsageMetric, m: Money) => (metric === "cost" ? money.shownShort(amount, m) : metric === "tokens" ? tokens(Math.round(amount)) : integer(Math.round(amount)));

/** 图例与表格中的占比 */
export const share = (value: number) => (value < 0.001 ? "<0.1%" : rate(value));

/** 每百万 Token 的单价：$4.00、$0.075，至少两位小数，最多四位 */
export function unitPrice(text: string): string {
  const value = Number(text);
  if (!text.trim() || !Number.isFinite(value)) return `$${text}`;
  return `$${fixed(value, 4).replace(/0{1,2}$/, "")}`;
}
