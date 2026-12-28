// 明细表：按模型、按工具或按会话列出，点表头排序。模型之下列出各 effort，可收起。
import { useState } from "react";
import type { Money, Timing, UsageFigures, UsageReport } from "@/api";
import { useSessions } from "@/app";
import { compare, language, t } from "@/i18n";
import { firstToken, integer, moment, money as write, rate, speed, tokens } from "@/lib/format";
import { Glyph } from "@/main/glyphs";
import { DataTable, QuietButton, StateDot, ToolIcon, type Column, type Order } from "@/ui";
import { share } from "./facts";
import { useSeries } from "./Trend";

export type Listing = "models" | "tools" | "sessions";

interface Row {
  id: string; name: string; figures: UsageFigures;
  app?: string; color?: number; last?: number; unpriced?: boolean; running?: string;
  /** 模型只有一种 effort 时写在名称之后 */
  note?: string | null;
  children?: Row[]; child?: boolean;
  /** 仅有每日合计、无法归到会话的部分 */
  rest?: boolean;
}

/** 某一列的数值；没有数据为 null，一律排在最后 */
function amount(row: Row, column: string): number | null {
  const { figures } = row;
  switch (column) {
    case "cost": case "requests": case "tokens": case "share": return figures[column === "share" ? "tokens" : column];
    case "hitRate": return figures.hitRate;
    case "speed": case "firstToken": return figures.timing[column];
    default: return row.last ?? null;
  }
}

export function sorter(order: Order) {
  const way = order.ascending ? 1 : -1, tie = (a: Row, b: Row) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
  return (a: Row, b: Row): number => {
    if (order.column === "name") return compare(a.name, b.name) * way || tie(a, b);
    const x = amount(a, order.column), y = amount(b, order.column);
    if (x === null || y === null) return x === y ? tie(a, b) : x === null ? 1 : -1;
    return (x - y) * way || tie(a, b);
  };
}

export function rowsOf(report: UsageReport, listing: Listing, running: Map<string, string>): Row[] {
  if (listing === "tools") return report.tools.map((tool) => ({ id: tool.app, app: tool.app, name: tool.name, figures: tool.figures }));
  if (listing === "sessions") return report.sessions.map((session) => ({ id: session.id, app: session.app, name: session.name, figures: session.figures, last: session.lastAt, running: running.get(session.id) }));
  // 不同工具可能使用同一模型，此时以图标区分
  const mixed = new Set(report.models.map((model) => model.app)).size > 1;
  return report.models.map((model) => {
    const app = mixed ? model.app : undefined, id = `${model.app}|${model.model}`, several = model.efforts.length > 1;
    return {
      id, app, color: model.color, name: model.name, figures: model.figures, unpriced: model.unpriced, note: several ? null : model.efforts[0]?.effort,
      children: several ? model.efforts.map((item) => ({ id: `${id}|${item.effort ?? ""}`, app, color: model.color, name: item.effort ?? t("未记录 effort"), figures: item.figures, unpriced: item.unpriced, child: true })) : [],
    };
  });
}

export const timing = (value: Timing, amount: number | null, text: (amount: number) => string, unit?: string) =>
  amount === null ? <span className="u-faint">—</span> : <>{value.estimated ? "≈" : ""}{text(amount)}{unit && <small className="u-unit">{unit}</small>}</>;

export function UsageTable({ report, listing, search, money, onSession, onPricing }: { report: UsageReport; listing: Listing; search: string; money: Money; onSession: (id: string) => void; onPricing: () => void }) {
  const { sessions } = useSessions(), color = useSeries(), [orders, setOrders] = useState<Partial<Record<Listing, Order>>>({}), [closed, setClosed] = useState<ReadonlySet<string>>(new Set()), [limit, setLimit] = useState(50);
  // 各明细表分别记录排序
  const order = orders[listing] ?? { column: "tokens", ascending: false }, english = language() === "en", now = Date.now();
  const running = new Map(sessions.filter((session) => session.state !== "idle").map((session) => [session.id, session.label]));
  const text = search.trim().toLocaleLowerCase(), all = rowsOf(report, listing, running).filter((row) => !text || row.name.toLocaleLowerCase().includes(text)).sort(sorter(order));
  const rows = all.slice(0, limit).flatMap((row) => [row, ...(closed.has(row.id) ? [] : [...(row.children ?? [])].sort(sorter(order)))]);
  // 已并入每日合计、无法归到会话的用量
  if (listing === "sessions" && !text && report.older) rows.push({ id: "", name: t("较早的用量"), figures: report.older, rest: true });

  const name = (row: Row) => (
    <span className="u-name" data-child={row.child || undefined} data-icon={row.app !== undefined || undefined} title={row.rest ? t("超过明细保留天数的请求只保留每日合计，无法归到会话。保留天数可在用量设置中修改。") : row.name}>
      {!row.child && row.color !== undefined && <i className="u-dot" style={{ background: color(row.color) }} />}
      {!row.child && row.app && <ToolIcon app={row.app} />}
      <span className={row.child || row.rest ? "u-muted" : "u-strong"}>{row.name}</span>
      {row.note && <span className="u-muted u-fixed">{row.note}</span>}
      {!!row.children?.length && <span className="u-fold" data-open={!closed.has(row.id) || undefined} role="img" aria-label={closed.has(row.id) ? t("已收起") : t("已展开")}><Glyph name="down" size={1} /></span>}
      {row.running && <StateDot state="running" label={row.running} />}
    </span>
  );
  const exact = (content: string, title: string) => <span title={title}>{content}</span>;
  const headings: Record<Listing, string> = english ? { models: "Model", tools: "Tool", sessions: "Session" } : { models: t("模型"), tools: t("工具"), sessions: t("会话") };
  const columns: (Column<Row> | false)[] = [
    { id: "name", title: headings[listing], width: listing === "sessions" ? (english ? 196 : 236) : english ? 190 : 210, sorts: true, cell: name },
    listing === "sessions" && { id: "last", title: t("最近使用"), width: 96, sorts: true, cell: (row) => <span className="u-muted">{row.last ? moment(row.last, now) : "—"}</span> },
    { id: "tokens", title: "Tokens", width: 66, sorts: true, number: true, cell: (row) => exact(tokens(row.figures.tokens), integer(row.figures.tokens)) },
    listing !== "sessions" && { id: "share", title: t("占比"), width: 90, number: true, help: t("占所选范围内 Tokens 的比例。"), cell: (row) => <span className="u-share"><i><b style={{ width: `max(3px, ${row.figures.share * 100}%)`, background: color(row.color ?? 0), opacity: row.child ? 0.55 : undefined }} /></i><span>{share(row.figures.share)}</span></span> },
    { id: "cost", title: t("费用"), width: 76, sorts: true, number: true, cell: (row) => (row.unpriced
      ? <button type="button" className="u-link" title={t("此模型尚无价格，费用未计入")} onClick={(event) => { event.stopPropagation(); onPricing(); }}>{t("设定价格")}</button>
      : exact(write.full(row.figures.cost, 2, money), t("{0} 美元", write.full(row.figures.cost, 4, { currency: "USD", symbol: "$", rate: 1, fewerDigits: 0 })))) },
    { id: "requests", title: t("请求"), width: english ? 66 : 58, sorts: true, number: true, cell: (row) => integer(row.figures.requests) },
    { id: "hitRate", title: t("命中率"), width: english ? 80 : 58, sorts: true, number: true, help: t("命中缓存的输入占全部输入的比例。"), cell: (row) => (row.figures.hitRate === null ? "—" : rate(row.figures.hitRate)) },
    { id: "speed", title: "TPS", width: english ? 64 : 72, sorts: true, number: true, help: t("每秒输出的 Token：总输出 ÷ 总耗时。带约等号的由会话日志的时间戳推算；没有计时的写“—”。"), cell: ({ figures: { timing: value } }) => timing(value, value.speed, speed, " tok/s") },
    { id: "firstToken", title: "TTFT", width: 56, sorts: true, number: true, help: t("从发出请求到收到首个 Token 的时间，取中位数。"), cell: ({ figures: { timing: value } }) => timing(value, value.firstToken, firstToken) },
  ];
  const open = (row: Row) => {
    if (listing === "sessions") { if (!row.rest) onSession(row.id); return; }
    if (row.child || !row.children?.length) return;
    const next = new Set(closed); if (!next.delete(row.id)) next.add(row.id); setClosed(next);
  };
  return (
    <>
      <DataTable columns={columns.filter((column) => column !== false)} rows={rows} rowKey={(row) => row.id || "rest"} order={order} onOrder={(next) => setOrders({ ...orders, [listing]: next })} isChild={(row) => !!row.child} onOpen={listing === "tools" ? undefined : open} />
      {!all.length && <p className="u-empty">{t("没有匹配的会话")}</p>}
      {all.length > limit && <div className="u-rest"><QuietButton label={t("显示其余 {0} 项", integer(all.length - limit))} onClick={() => setLimit(Infinity)}>{t("显示其余 {0} 项", integer(all.length - limit))}</QuietButton></div>}
    </>
  );
}
