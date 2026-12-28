// 请求明细：按时间倒序，分页列出；点按一行，在其下显示费用构成。
import { useEffect, useRef, useState } from "react";
import { call, failure, type Money, type RequestColumn, type RequestPage, type RequestRow, type UsageQuery } from "@/api";
import { useUi, useUsageStatus } from "@/app";
import { language, t, tc } from "@/i18n";
import { firstToken, fixed, integer, moment, money as write, seconds, speed, timed, tokens, trimmed } from "@/lib/format";
import { Glyph } from "@/main/glyphs";
import { Check, Notice } from "@/main/parts";
import { Button, DataTable, Pager, Popover, QuietButton, ToolIcon, type Column } from "@/ui";
import { timing } from "./Tables";

const standard: RequestColumn[] = ["time", "app", "model", "effort", "cost", "input", "output", "cacheRead", "speed", "firstToken"];
const all: RequestColumn[] = ["time", "app", "model", "effort", "cost", "input", "output", "cacheRead", "cacheWrite", "speed", "firstToken", "duration", "status"];
const heading = (column: RequestColumn): string => ({
  time: t("时间"), app: tc("工具", "列"), model: t("模型"), effort: "effort", cost: t("费用"), input: t("新增输入"), output: t("输出"), cacheRead: t("缓存命中"), cacheWrite: t("缓存写入"),
  speed: "TPS", firstToken: "TTFT", duration: t("耗时"), status: t("状态码"),
})[column];

/** 选择显示的列及其顺序。至少保留一列 */
export function ColumnsMenu() {
  const [{ requestColumns: chosen }, setUi] = useUi(), set = (requestColumns: RequestColumn[]) => setUi({ requestColumns });
  const move = (at: number, to: number) => { const next = [...chosen]; [next[at], next[to]] = [next[to]!, next[at]!]; set(next); };
  return (
    <Popover trigger={<Glyph name="columns" size={1.35} />} label={t("显示的列")}>
      <div className="u-columns">
        <header><strong>{t("显示的列与顺序")}</strong><Button small disabled={chosen.join() === standard.join()} onClick={() => set(standard)}>{t("恢复默认")}</Button></header>
        {chosen.map((column, at) => (
          <div key={column}>
            <Check checked disabled={chosen.length <= 1} onChange={() => set(chosen.filter((other) => other !== column))}>{heading(column)}</Check>
            <QuietButton label={t("上移{0}", heading(column))} disabled={at === 0} onClick={() => move(at, at - 1)}><Glyph name="up" size={1.1} /></QuietButton>
            <QuietButton label={t("下移{0}", heading(column))} disabled={at === chosen.length - 1} onClick={() => move(at, at + 1)}><Glyph name="down" size={1.1} /></QuietButton>
          </div>
        ))}
        {all.filter((column) => !chosen.includes(column)).map((column) => <div key={column}><Check checked={false} onChange={() => set([...chosen, column])}>{heading(column)}</Check></div>)}
      </div>
    </Popover>
  );
}

export function Requests({ query, money }: { query: UsageQuery; money: Money }) {
  const { revision } = useUsageStatus(), [{ requestColumns, requestPageSize: size }, setUi] = useUi();
  const scope = JSON.stringify([query.range, query.app, query.session]), [at, setAt] = useState({ scope, page: 0 }), page = at.scope === scope ? at.page : 0;
  const [found, setFound] = useState<RequestPage | null>(null), [problem, setProblem] = useState(""), [chosen, setChosen] = useState<string | null>(null), turn = useRef(0), english = language() === "en", now = Date.now();
  useEffect(() => {
    const own = ++turn.current;
    call("usage_requests", { query, page, pageSize: size }).then((next) => {
      if (own !== turn.current) return;
      setProblem(""); setFound(next);
      // 数据减少后所在的页可能已不存在
      if (!next.rows.length && page > 0) setAt({ scope, page: Math.max(0, Math.ceil(next.total / size) - 1) });
    }, (error: unknown) => { if (own === turn.current) setProblem(t("读取请求明细失败：{0}", failure(error).message)); });
    return () => { turn.current++; };
    // 查询条件以 scope 为准：指标不影响明细
  }, [scope, page, size, revision]);

  const number = (value: number) => <span title={integer(value)}>{tokens(value)}</span>;
  const columns: Record<RequestColumn, Omit<Column<RequestRow>, "id" | "title">> = {
    time: { width: 100, cell: (row) => moment(row.at, now) },
    app: { width: 32, cell: (row) => <span title={row.appName} role="img" aria-label={row.appName}><ToolIcon app={row.app} /></span> },
    model: { width: 104, cell: (row) => <span className="u-strong" title={row.model}>{row.modelName}</span> },
    effort: { width: 48, cell: (row) => <span className="u-muted">{row.effort ?? "—"}</span> },
    cost: { width: 62, number: true, cell: (row) => (row.unpriced ? t("未定价") : write.full(row.costs.total, 4, money)) },
    input: { width: english ? 60 : 56, number: true, cell: (row) => number(row.fresh) }, output: { width: 46, number: true, cell: (row) => number(row.output) },
    cacheRead: { width: english ? 64 : 56, number: true, cell: (row) => number(row.cacheRead) }, cacheWrite: { width: english ? 76 : 56, number: true, cell: (row) => number(row.cacheWrite) },
    speed: { width: 72, number: true, cell: (row) => timing(row.timing, row.timing.speed, speed, " tok/s") },
    firstToken: { width: english ? 48 : 44, number: true, cell: (row) => timing(row.timing, row.timing.firstToken, firstToken) },
    duration: { width: 58, number: true, cell: (row) => (row.timing.duration === null ? "—" : seconds(row.timing.duration)) },
    status: { width: 44, number: true, cell: (row) => <span className={row.status >= 200 && row.status < 300 ? "u-muted" : "u-bad"}>{row.status}</span> },
  };
  return (
    <>
      <DataTable columns={requestColumns.map((id) => ({ id, title: heading(id), ...columns[id] }))} rows={found?.rows ?? []} rowKey={(row) => row.id} order={null} onOpen={(row) => setChosen(chosen === row.id ? null : row.id)} below={(row) => (chosen === row.id ? <Detail row={row} money={money} now={now} /> : null)} />
      {problem ? <div className="u-empty"><Notice tone="error">{problem}</Notice></div> : !found?.rows.length && <p className="u-empty">{found ? t("所选范围内没有请求明细") : t("正在读取…")}</p>}
      <Pager total={found?.total ?? 0} unit={t("条")} page={page} size={size} sizes={[20, 50, 100, 200]} onPage={(page) => { setAt({ scope, page }); setChosen(null); }} onSize={(requestPageSize) => { setUi({ requestPageSize }); setAt({ scope, page: 0 }); }} />
    </>
  );
}

/** 一次请求的费用构成 */
function Detail({ row, money, now }: { row: RequestRow; money: Money; now: number }) {
  const part = (title: string, amount: number, cost: number) => <div><small>{title}</small><span>{integer(amount)}</span><small>{write.full(cost, 6, money)}</small></div>;
  const facts = [
    moment(row.at, now), row.model, row.requestModel && t("请求模型 {0}", row.requestModel), row.effort && `effort ${row.effort}`,
    row.timing.duration !== null && t("耗时 {0} 秒", fixed(row.timing.duration, 1)), row.timing.firstToken !== null && t("首字 {0}", timed(row.timing, row.timing.firstToken, firstToken)), ...row.tiers,
  ].filter(Boolean);
  return (
    <div className="u-detail">
      <div className="u-parts">
        {part(t("新增输入"), row.fresh, row.costs.input)}{part(t("输出"), row.output, row.costs.output)}{part(t("缓存命中"), row.cacheRead, row.costs.cacheRead)}{part(t("缓存写入"), row.cacheWrite, row.costs.cacheWrite)}
        <div><small>{t("合计")}</small><strong>{write.full(row.costs.total, 6, money)}</strong><small>{row.multiplier !== 1 && row.multiplier !== 0 && t("倍率 {0}", trimmed(row.multiplier, 4))}</small></div>
      </div>
      <p>{facts.map((fact, index) => <span key={index}>{fact}</span>)}</p>
      {row.error && <p className="u-bad">{row.error}</p>}
    </div>
  );
}
