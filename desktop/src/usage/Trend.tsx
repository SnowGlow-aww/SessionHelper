// 走势图：柱形或曲线面积，按模型分层；悬停或以方向键查看某一时段的合计与各模型的数值。
import { memo, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { Money, TrendChart, UsageReport } from "@/api";
import { useTheme } from "@/app";
import { t } from "@/i18n";
import { band, beside, columns, labelled, runs } from "./axis";
import { brief, describe, height as top, metricTitle, share } from "./facts";

/** 区分模型的颜色，按序号循环取用 */
export function useSeries() { const { series } = useTheme(), count = Math.max(1, series.light.length); return (index: number) => `var(--series-${index % count})`; }

let canvas: CanvasRenderingContext2D | null | undefined;
/** 以元素所用的字体量出文字的宽度 */
function measure(texts: string[], font: string): number {
  if (canvas === undefined) canvas = typeof navigator !== "undefined" && navigator.userAgent.includes("jsdom") ? null : document.createElement("canvas").getContext("2d");
  if (canvas) canvas.font = font;
  return Math.ceil(texts.reduce((most, text) => Math.max(most, canvas ? canvas.measureText(text).width : text.length * 8), 0));
}

interface Look { width: number; font: string; line: number }

export function Trend({ report, money, chart, height, legend = true }: { report: UsageReport; money: Money; chart: TrendChart; height: number; legend?: boolean }) {
  const box = useRef<HTMLDivElement>(null), [look, setLook] = useState<Look | null>(null), { fonts } = useTheme(), color = useSeries();
  useLayoutEffect(() => {
    const node = box.current!;
    const read = () => { const style = getComputedStyle(node), size = parseFloat(style.fontSize) || 13; setLook((old) => { const next = { width: node.clientWidth || 600, font: `${style.fontWeight || 400} ${size}px ${style.fontFamily || "sans-serif"}`, line: Math.round(size * 1.25) }; return old && old.width === next.width && old.font === next.font ? old : next; }); };
    read();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(read);
    observer.observe(node);
    return () => observer.disconnect();
  }, [fonts.note]);
  return (
    <div className="u-trend">
      <div ref={box} className="u-plot" style={{ height }}>{look && <Plot report={report} money={money} chart={chart} height={height} look={look} />}</div>
      {legend && report.additive && (
        <ul className="u-legend">{report.groups.map((group) => <li key={group.name}><i style={{ background: color(group.color) }} />{group.name}<b>{share(group.share)}</b></li>)}</ul>
      )}
    </div>
  );
}

function Plot({ report, money, chart, height, look }: { report: UsageReport; money: Money; chart: TrendChart; height: number; look: Look }) {
  const { bars, ticks } = report, [index, setIndex] = useState<number | null>(null), { fonts } = useTheme();
  const smooth = chart === "area" && bars.length > 1, floor = ticks[0]?.value ?? 0, peak = ticks.length > 1 ? ticks.at(-1)!.value : floor + 1;
  const axis = useMemo(() => measure(ticks.map((tick) => tick.label), look.font) + 8, [ticks, look]);
  const plot = { left: axis, top: 0, width: Math.max(1, look.width - axis), height: height - look.line - 4 }, step = plot.width / Math.max(1, bars.length);
  const y = (value: number) => plot.top + plot.height * (1 - (Math.max(value, floor) - floor) / (peak - floor || 1)), x = (at: number) => plot.left + (at + 0.5) * step;
  const shown = index !== null && index < bars.length ? index : null;
  const highest = useMemo(() => bars.reduce<number | null>((best, bar, at) => ((top(bar, report.additive) ?? -1) > (best === null ? -1 : top(bars[best]!, report.additive) ?? -1) ? at : best), null), [report]);

  const keys = (event: KeyboardEvent) => {
    if (event.key === "Escape" && shown !== null) { event.stopPropagation(); setIndex(null); return; }
    const from = shown ?? bars.length, to = { ArrowLeft: from - 1, ArrowRight: shown === null ? 0 : from + 1, Home: 0, End: bars.length - 1 }[event.key];
    if (to === undefined || !bars.length) return;
    event.preventDefault(); setIndex(Math.min(bars.length - 1, Math.max(0, to)));
  };
  const point = (event: { clientX: number; clientY: number; currentTarget: HTMLElement }) => {
    const home = event.currentTarget.getBoundingClientRect(), at = event.clientX - home.left, down = event.clientY - home.top;
    setIndex(bars.length && at >= plot.left && at <= plot.left + plot.width && down <= plot.height + 20 ? Math.min(bars.length - 1, Math.max(0, Math.floor((at - plot.left) / step))) : null);
  };
  return (
    <>
      <div className="u-hit" tabIndex={0} role="slider" aria-label={t("{0}走势图", metricTitle(report.query.metric))} aria-orientation="horizontal" aria-valuemin={0} aria-valuemax={Math.max(0, bars.length - 1)} aria-valuenow={shown ?? highest ?? 0}
        aria-valuetext={shown !== null ? `${bars[shown]!.title} ${describe(bars[shown]!, report, money)}` : highest === null || top(bars[highest]!, report.additive) === null ? t("暂无数据") : t("最高为 {0}，{1}", describe(bars[highest]!, report, money), bars[highest]!.title)}
        onPointerMove={point} onPointerLeave={() => setIndex(null)} onBlur={() => setIndex(null)} onKeyDown={keys}>
        <svg width={look.width} height={height} aria-hidden="true">
          {ticks.map((tick) => <g key={tick.value}><line x1={plot.left} x2={look.width} y1={Math.round(y(tick.value)) + 0.5} y2={Math.round(y(tick.value)) + 0.5} /><text x={plot.left - 8} y={y(tick.value)} dy=".35em" textAnchor="end">{tick.label}</text></g>)}
          <Labels report={report} step={step} axis={axis} look={look} base={height} />
          <Marks report={report} smooth={smooth} floor={floor} peak={peak} step={step} left={plot.left} height={plot.height} />
          {shown !== null && (smooth
            ? <g><line className="u-rule" x1={x(shown)} x2={x(shown)} y1={0} y2={plot.height} />{top(bars[shown]!, report.additive) !== null && <circle cx={x(shown)} cy={y(top(bars[shown]!, report.additive)!)} r={4.5} />}</g>
            : <rect className="u-band" x={x(shown) - Math.max(step, 2) / 2} width={Math.max(step, 2)} y={0} height={plot.height} />)}
        </svg>
      </div>
      {shown !== null && <Tip report={report} money={money} index={shown} left={beside(x(shown), step, 196 * fonts.body / 13, look.width)} />}
      <Figures report={report} money={money} />
    </>
  );
}

const Labels = memo(function Labels({ report: { bars }, step, axis, look, base }: { report: UsageReport; step: number; axis: number; look: Look; base: number }) {
  const widest = useMemo(() => measure(bars.map((bar) => bar.label), look.font), [bars, look]);
  return <g>{labelled(bars.length, step, axis, widest).map((at) => <text key={at} x={axis + (at + 0.5) * step} y={base - look.line * 0.28} textAnchor="middle">{bars[at]!.label}</text>)}</g>;
});

/** 图形本身。悬停时不重绘 */
const Marks = memo(function Marks({ report, smooth, floor, peak, step, left, height }: { report: UsageReport; smooth: boolean; floor: number; peak: number; step: number; left: number; height: number }) {
  const color = useSeries(), { bars, groups, additive } = report;
  const layers = useMemo(() => {
    const y = (value: number) => height * (1 - (Math.max(value, floor) - floor) / (peak - floor || 1)), x = (at: number) => left + (at + 0.5) * step;
    if (!smooth) return columns(additive ? bars.map((bar) => bar.values) : bars.map((bar) => [bar.ratio === null ? 0 : bar.ratio - floor]), additive ? groups.length : 1, floor, step, left, y).map((path) => ({ path, lines: [] as { area: string; line: string }[], dots: [] as [number, number][] }));
    if (!additive) {
      // 没有数据处断开；孤立的一点画成圆点，否则看不见
      const found = runs(bars.map((bar) => bar.ratio));
      return [{ path: "", lines: found.filter((run) => run.length > 1).map((run) => band(run.map((at) => ({ x: x(at), from: y(floor), to: y(bars[at]!.ratio!) })))), dots: found.filter((run) => run.length === 1).map(([at]) => [x(at!), y(bars[at!]!.ratio!)] as [number, number]) }];
    }
    const below = bars.map(() => 0);
    return groups.map((_, layer) => ({ path: "", dots: [], lines: [band(bars.map((bar, at) => { const from = below[at]!, to = from + bar.values[layer]!; below[at] = to; return { x: x(at), from: y(from), to: y(to) }; }))] }));
  }, [report, smooth, floor, peak, step, left, height]);
  // 曲线自上而下绘制，使占比最大的一层描边在最上面，不被几乎重合的薄层盖住
  return (
    <g>{layers.map((layer, index) => ({ layer, index })).reverse().map(({ layer, index }) => {
      const fill = color(additive ? groups[index]?.color ?? index : 0);
      return <g key={index} className="u-layer" style={{ color: fill }}>{layer.path && <path d={layer.path} />}{layer.lines.map((line, at) => <g key={at}><path className="u-area" d={line.area} /><path className="u-line" d={line.line} /></g>)}{layer.dots.map(([cx, cy]) => <circle key={cx} cx={cx} cy={cy} r={2.5} />)}</g>;
    })}</g>
  );
});

function Tip({ report, money, index, left }: { report: UsageReport; money: Money; index: number; left: number }) {
  const color = useSeries(), bar = report.bars[index]!, { metric } = report.query;
  const parts = report.additive ? report.groups.map((group, at) => ({ group, value: bar.values[at]! })).filter((part) => part.value > 0).sort((a, b) => b.value - a.value) : [];
  return (
    <div className="u-tip" style={{ left }} aria-hidden="true">
      <strong>{bar.title}</strong>
      <div><span>{metricTitle(metric)}</span><b>{describe(bar, report, money)}</b></div>
      {parts.length > 1 && parts.slice(0, 4).map(({ group, value }) => <div key={group.name}><i style={{ background: color(group.color) }} /><span>{group.name}</span><b>{brief(value, metric, money)}</b></div>)}
    </div>
  );
}

/** 与图同内容的表格，供读屏。段数很多时只列合计 */
const Figures = memo(function Figures({ report, money }: { report: UsageReport; money: Money }) {
  const { bars, groups, additive, query: { metric } } = report, full = additive && groups.length > 1 && bars.length <= 120;
  return (
    <div className="u-hidden"><table>
      <caption>{t("{0}走势图", metricTitle(metric))}</caption>
      <thead><tr><th>{t("时间")}</th><th>{metricTitle(metric)}</th>{full && groups.map((group) => <th key={group.name}>{group.name}</th>)}</tr></thead>
      <tbody>{bars.map((bar) => <tr key={bar.at}><th>{bar.title}</th><td>{describe(bar, report, money)}</td>{full && bar.values.map((value, at) => <td key={at}>{brief(value, metric, money)}</td>)}</tr>)}</tbody>
    </table></div>
  );
});
