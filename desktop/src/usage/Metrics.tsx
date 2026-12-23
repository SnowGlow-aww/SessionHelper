// 用量指标条：等宽的几格，点选其一即切换下方走势图，选中项底边有一道线；次要的几项平时收起。
import type { CSSProperties } from "react";
import type { Money, UsageMetric, UsageReport } from "@/api";
import { useTheme } from "@/app";
import { t } from "@/i18n";
import { integer } from "@/lib/format";
import { Glyph } from "@/main/glyphs";
import { useSlide } from "@/main/slide";
import { GlassButton } from "@/ui";
import { average, count, explain, figure, mainMetrics, metricTitle, value } from "./facts";

/** 单位的字较小，按一半计 */
const long = (text: string, unit = "") => ({ "--n": text.length + unit.length / 2 }) as CSSProperties;

export function Metrics({ report, metric, onMetric, more, onMore, money }: { report: UsageReport; metric: UsageMetric; onMetric: (metric: UsageMetric) => void; more: boolean; onMore: (more: boolean) => void; money: Money }) {
  const { totals, parts } = report, { fonts } = useTheme(), { box, mark } = useSlide<HTMLDivElement, HTMLElement>(metric, more, fonts.body, fonts.note, fonts.figure);
  const cell = (name: UsageMetric) => {
    const [number, unit] = figure(totals, name, money);
    return <button key={name} type="button" className="u-metric" data-slide={name} aria-pressed={name === metric} title={explain(totals, name, money)} onClick={() => onMetric(name)}><small>{metricTitle(name)}</small><strong style={long(number, unit)}>{number}{unit && <em>{unit}</em>}</strong></button>;
  };
  const part = (title: string, amount: number) => <div className="u-part" title={integer(amount)}><small>{title}</small><strong style={long(count(totals, amount))}>{count(totals, amount)}</strong></div>;
  return (
    <div className="u-metrics" ref={box} role="group" aria-label={t("走势图的指标")}>
      <i ref={mark} className="u-mark" aria-hidden="true" />
      <div className="u-grid">{mainMetrics.map(cell)}</div>
      <div className="u-more" data-open={more || undefined} inert={!more}><div>
        <div className="u-grid">
          {part(t("新增输入"), parts.fresh)}{part(t("输出"), parts.output)}{part(t("缓存写入"), parts.written)}{part(t("缓存命中"), parts.cached)}
          <button type="button" className="u-part" data-slide="duration" aria-pressed={metric === "duration"} title={explain(totals, "duration", money)} onClick={() => onMetric("duration")}><small>{metricTitle("duration")}</small><strong style={long(value(totals, "duration", money))}>{value(totals, "duration", money)}</strong></button>
          <div className="u-part" title={t("平均每次请求的费用")}><small>{t("每次费用")}</small><strong style={long(average(totals, money))}>{average(totals, money)}</strong></div>
        </div>
      </div></div>
      {/* 展开按钮压在分隔线正中 */}
      <div className="u-toggle" data-open={more || undefined}><GlassButton icon={<Glyph name="down" size={1.1} />} label={more ? t("收起") : t("更多指标")} onClick={() => onMore(!more)} /></div>
    </div>
  );
}
