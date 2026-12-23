/** 面板的用量页，由面板的框架引用：合计、走势图与模型构成。 */
import { useState } from "react";
import { call, type UsageMetric, type UsageRange } from "@/api";
import { useReport, useSettings, useUi, useUsageStatus } from "@/app";
import { t } from "@/i18n";
import { money, tokens } from "@/lib/format";
import { Glyph } from "@/main/glyphs";
import { Notice } from "@/main/parts";
import { Button, Card, Segments, StatTile, ToolIcon } from "@/ui";
import { average, count, explain, figure, mainMetrics, metricTitle, unitTitle, value } from "./facts";
import { Trend, useSeries } from "./Trend";
import "./usage.css";

const shown = 5;

export function PanelUsage() {
  const [ui, setUi] = useUi(), status = useUsageStatus(), { usage: settings } = useSettings(), [opened, setOpened] = useState<ReadonlySet<string>>(new Set()), color = useSeries(), m = status.money;
  // 面板不提供单次耗时
  const metric: UsageMetric = ui.panelMetric === "duration" ? "tokens" : ui.panelMetric;
  const { report, problem } = useReport({ range: ui.panelRange, app: null, session: null, metric, compact: true });
  const ranges = [{ value: "today", title: t("当天") }, { value: "week", title: t("7 天") }, { value: "month", title: t("30 天") }, { value: "all", title: t("全部") }] as const;
  const totals = report?.totals, empty = !totals?.requests, mixed = new Set(report?.models.map((model) => model.app)).size > 1;
  const large = (name: UsageMetric) => { const [number, unit] = figure(totals!, name, m); return <>{number}{unit && <small className="u-unit">{unit}</small>}</>; };
  const amounts = (used: number, cost: number) => <><span className="u-amount">{tokens(used)}</span><span className="u-amount u-cost">{money.full(cost, 2, m)}</span></>;
  const toggle = (id: string) => { const next = new Set(opened); if (!next.delete(id)) next.add(id); setOpened(next); };
  const unpriced = report?.unpriced ?? [];
  return (
    <div className="u-panel">
      <Segments fills label={t("时间范围")} items={[...ranges]} value={ranges.some((range) => range.value === ui.panelRange.kind) ? ui.panelRange.kind : null} onChange={(kind) => setUi({ panelRange: { kind } as UsageRange })} />
      {status.problem && <Notice tone="warning">{status.problem}</Notice>}
      {!report || !totals ? <p className="u-empty">{problem?.message ?? t("正在读取…")}</p> : (
        <>
          {/* 上排附一行小字，下排只有数值 */}
          <div className="u-tiles">
            <StatTile title="Tokens" value={value(totals, "tokens", m)} detail={empty ? undefined : t("输出 {0}", count(totals, report.parts.output))} help={explain(totals, "tokens", m)} />
            <StatTile title={t("费用")} value={value(totals, "cost", m)} detail={empty ? undefined : t("每次 {0}", average(totals, m))} help={explain(totals, "cost", m)} />
            <StatTile title={t("请求")} value={value(totals, "requests", m)} detail={empty ? undefined : t("每次 {0}", value(totals, "duration", m))} help={explain(totals, "requests", m)} />
            <StatTile title={t("缓存命中率")} value={value(totals, "hitRate", m)} help={explain(totals, "hitRate", m)} />
            <StatTile title="TPS" value={large("speed")} help={explain(totals, "speed", m)} />
            <StatTile title="TTFT" value={large("firstToken")} help={explain(totals, "firstToken", m)} />
          </div>
          {!empty && (
            <Card><div className="u-small">
              <div className="u-heading"><span>{unitTitle(report.unit, report.bars.length)}</span><Segments compact label={t("走势图的指标")} items={mainMetrics.map((name) => ({ value: name, title: name === "hitRate" ? t("命中率") : metricTitle(name) }))} value={metric as (typeof mainMetrics)[number]} onChange={(panelMetric) => setUi({ panelMetric })} /></div>
              <Trend report={report} money={m} chart={settings.trendChart} height={138} legend={false} />
            </div></Card>
          )}
          {unpriced.length > 0 && <div className="u-hint"><span title={unpriced.join(t("、"))}>{t("{0}尚无价格，费用未计入", unpriced.join(t("、")))}</span><Button small onClick={() => void call("main_open", { page: "pricing", session: null })}>{t("设定价格")}</Button></div>}
          <Card>
            {!report.models.length && <p className="u-empty">{status.firstScan ? t("正在首次扫描会话日志，可能需要一两分钟…") : t("所选范围内暂无用量")}</p>}
            <ul className="u-models">
              {report.models.slice(0, shown).map((model) => {
                const id = `${model.app}|${model.model}`, several = model.efforts.length > 1, open = opened.has(id);
                const line = <><i className="u-dot" style={{ background: color(model.color) }} />{mixed && <ToolIcon app={model.app} />}<span className="u-strong u-label">{model.name}</span>{several ? <span className="u-fold" data-side="" data-open={open || undefined}><Glyph name="down" size={1} /></span> : model.efforts[0]?.effort && <span className="u-muted">{model.efforts[0].effort}</span>}<span className="u-space" />{amounts(model.figures.tokens, model.figures.cost)}</>;
                return (
                  <li key={id}>
                    {several ? <button type="button" className="u-model" aria-expanded={open} onClick={() => toggle(id)}>{line}</button> : <div className="u-model">{line}</div>}
                    {several && <div className="u-more" data-open={open || undefined} inert={!open}><ul className="u-efforts" data-icon={mixed || undefined}>{model.efforts.map((item) => <li key={item.effort ?? ""}><span className="u-label">{item.effort ?? t("未记录 effort")}</span><span className="u-space" />{amounts(item.figures.tokens, item.figures.cost)}</li>)}</ul></div>}
                  </li>
                );
              })}
            </ul>
          </Card>
        </>
      )}
    </div>
  );
}
