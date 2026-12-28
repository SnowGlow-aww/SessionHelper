/** 面板的性能页：合计、已暂停的进程、干预记录与各会话的占用。版式与措辞同原版 Performance.swift 的视图。 */
import { useEffect, useMemo, useState } from "react";
import { call, failure, type Figures, type Intervention, type PausedItem, type PerformanceOrder, type PerformanceRow, type Process, type ProcessAction, type ProcessTarget } from "@/api";
import { useApp, usePanel, usePerformance, useSessions, useUi } from "@/app";
import { compare, language, t, tc } from "@/i18n";
import { memory, percent } from "@/lib/format";
import { Badge, Button, Card, Empty, HelpTip, Icon, Menu, Stat, Stats, ToolIcon, useToast, type MenuItem } from "@/ui";
import { List } from "./list";

const shown = (at: number, date: Intl.DateTimeFormatOptions = {}) => (language() === "en" ? new Date(at).toLocaleString("en-US", { ...date, hour: "numeric", minute: "2-digit" }) : new Date(at).toLocaleString("zh-Hans", { ...date, hour: "2-digit", minute: "2-digit" }));
const moment = (at: number) => shown(at, { month: "short", day: "numeric" });

/** 按显示出来的数值比较：看上去相同的以名称为序，不因细微的变化来回换位 */
function sorted(rows: PerformanceRow[], order: PerformanceOrder): PerformanceRow[] {
  const value = ({ figures }: PerformanceRow) => (order === "memory" ? Math.floor(figures.memory / 1_048_576) : Math.round((order === "cpu" ? figures.cpu : figures.gpu) ?? 0));
  return [...rows].sort((a, b) => value(b) - value(a) || compare(a.name, b.name));
}

/** 展开的会话。换页之后仍然保留 */
const opened = new Set<string>();

export function PerformancePage() {
  const load = usePerformance(), { visible } = usePanel(), { sessions } = useSessions(), { cores, platform, abilities } = useApp(), [ui, setUi] = useUi(), [toast, say] = useToast(), [, redraw] = useState(0);
  const { measured, total, pressure, paused, history } = load, order = ui.performanceOrder, rows = useMemo(() => sorted(load.rows, order), [load.rows, order]);
  useEffect(() => {
    if (!visible) return;
    void call("performance_watch", { visible: true }).catch(() => undefined);
    return () => void call("performance_watch", { visible: false }).catch(() => undefined);
  }, [visible]);

  const control = (action: ProcessAction, target: ProcessTarget) => void call("process_control", { action, target }).then((result) => say(result.done < result.total ? result.message : null), (error: unknown) => say(failure(error).message));
  const rate = (value: number | null) => (measured && value !== null ? percent(value) : "—");
  const columns = abilities.gpu ? (["cpu", "memory", "gpu"] as const) : (["cpu", "memory"] as const), names = { cpu: "CPU", memory: t("内存"), gpu: "GPU" };

  return (
    <div className="load" data-columns={columns.length}>
      <Card><Stats columns={columns.length}>
        <Stat title="CPU" value={rate(total.cpu)} share={(measured && total.cpu !== null ? total.cpu : 0) / (cores * 100)} detail={t("满载为 {0}%", cores * 100)} help={t("本机共 {0} 核，每核以 100% 计", cores)} />
        <Stat title={t("内存")} value={memory(total.memory)} share={total.memory / Math.max(load.memory, 1)} detail={pressure.text} detailWarns={pressure.level !== "normal"} help={t("系统的内存压力为 {0}%（{1}），已用交换空间 {2}", pressure.percent, { normal: t("正常"), warning: t("偏高"), critical: t("告急") }[pressure.level], memory(load.swap))} />
        {abilities.gpu && <Stat title="GPU" value={rate(total.gpu)} share={(measured && total.gpu !== null ? total.gpu : 0) / 100} detail={t("满载为 100%")} />}
      </Stats></Card>
      {/* 正在暂停的与过去的干预是同一件事的两段，合为一张卡片 */}
      {(paused.length > 0 || history.length > 0) && <Card className="load-boxes">{paused.length > 0 && <Paused items={paused} control={control} />}{history.length > 0 && <History items={history} />}</Card>}
      <Card>
        <div className="load-head">
          <span>{tc("会话", "列")}{platform !== "other" && <HelpTip title={t("占用")}>{t("各会话连同其下级进程的合计。编译一类任务中，很快结束的进程来不及计入，实际占用可能更高。")}</HelpTip>}</span>
          {columns.map((key) => <button key={key} type="button" aria-pressed={order === key} title={t("按{0}排序", names[key])} onClick={() => setUi({ performanceOrder: key })}>{order === key && <Icon name="expand" />}{names[key]}</button>)}
        </div>
        {rows.length === 0 ? <Empty>{sessions.length === 0 ? t("当前没有打开的会话") : t("正在采样…")}</Empty>
          : <List label={t("各会话的占用")}>{rows.map((row) => (
            <Block key={row.id} row={row} rate={rate} columns={columns} open={opened.has(row.id)} toggle={() => { if (!opened.delete(row.id)) opened.add(row.id); redraw((old) => old + 1); }} control={control} />
          ))}</List>}
      </Card>
      {toast}
    </div>
  );
}

type Control = (action: ProcessAction, target: ProcessTarget) => void;
/** 同名进程不止一个时注明数量 */
const named = (name: string, count: number) => (count > 1 ? t("{0}（{1} 个进程）", name, count) : name);
/** 直接结束的系统上，须在操作之前写明后果 */
const useEnding = () => { const { graceful } = useApp().abilities; return graceful ? undefined : t("直接结束，不会保存"); };

/** 由本应用暂停的进程，全部列出，直到恢复或结束 */
function Paused({ items, control }: { items: PausedItem[]; control: Control }) {
  const ending = useEnding();
  return (
    <section className="load-box">
      <h2 className="ui-warns"><Icon name="pause" />{t("已暂停的进程")}{ending && <small>{t("结束时直接终止，不会保存")}</small>}</h2>
      {items.map((item) => (
        <div key={item.id} className="paused" title={item.reason}>
          <div><div>{named(item.process, item.count)}</div><small>{[item.session, memory(item.memory), shown(item.at)].map((text, index) => <span key={index}>{text}</span>)}</small></div>
          <Button small onClick={() => control("resume", { kind: "paused", id: item.id })}>{t("继续运行")}</Button>
          <Button small onClick={() => control("terminate", { kind: "paused", id: item.id })}>{t("结束进程")}</Button>
        </div>
      ))}
    </section>
  );
}

/** 最近的干预，展开后可查看全部 */
function History({ items }: { items: Intervention[] }) {
  const [all, setAll] = useState(false);
  return (
    <section className="load-box">
      <button type="button" className="history-head" aria-expanded={all} onClick={() => setAll(!all)}>{t("干预记录")}<Icon name="chevron" className="turns" />{all && <span>{t("共 {0} 条", items.length)}</span>}</button>
      <div className="history" data-all={all || undefined}>{(all ? items : items.slice(0, 2)).map((item) => (
        <div key={item.id} title={t("{0}\n会话：{1}\n占用内存：{2}", item.reason, item.session, memory(item.memory))}><span>{item.title.replace(` · ${item.session}`, "")}<small className="history-session">{item.session}</small></span><small>{moment(item.at)}</small></div>
      ))}</div>
    </section>
  );
}

interface Shape { rate: (value: number | null) => string; columns: readonly PerformanceOrder[] }

function Block({ row, rate, columns, open, toggle, control }: Shape & { row: PerformanceRow; open: boolean; toggle: () => void; control: Control }) {
  return (
    <div className="load-row">
      <button type="button" aria-expanded={open} title={t("{0}\n共 {1} 个进程", row.name, row.processes.length + row.others)} onClick={toggle}>
        <Icon name="chevron" className="turns" /><ToolIcon app={row.tool} size={16} /><span className="load-name">{row.name}</span><Numbers figures={row.figures} rate={rate} columns={columns} />
      </button>
      {open && <div className="load-processes">
        {row.processes.map((process) => <ProcessRow key={`${process.key.pid}/${process.key.started}`} process={process} rate={rate} columns={columns} control={control} />)}
        {row.others > 0 && <div><span className="load-name">{t("其他 {0} 个进程", row.others)}</span><Numbers figures={row.otherFigures} rate={rate} columns={columns} /></div>}
      </div>}
    </div>
  );
}

/** 会话进程自身与 MCP 服务等不提供操作：停掉它们会使整个会话失去响应 */
function ProcessRow({ process, rate, columns, control }: Shape & { process: Process; control: Control }) {
  const { pause } = useApp().abilities, ending = useEnding(), target = { kind: "process", key: process.key } as const;
  const items: MenuItem[] = !process.isCommand ? [] : [
    ...(process.paused ? [{ title: t("继续运行"), onSelect: () => control("resume", target) }] : pause ? [{ title: t("暂停"), onSelect: () => control("pause", target) }] : []),
    { title: t("结束进程"), danger: true, note: ending, onSelect: () => control("terminate", target) },
  ];
  return (
    <div>
      <span className="load-name">{process.name}</span><small>{process.key.pid}</small>{process.paused && <Badge>{t("已暂停")}</Badge>}
      {items.length > 0 && <Menu trigger={<Icon name="more" />} label={t("{0}的操作", `${process.name} ${process.key.pid}`)} items={items} />}
      <Numbers figures={process.figures} rate={rate} columns={columns} />
    </div>
  );
}

const Numbers = ({ figures, rate, columns }: Shape & { figures: Figures }) => <span className="load-numbers">{columns.map((key) => <span key={key}>{key === "memory" ? memory(figures.memory) : rate(figures[key])}</span>)}</span>;
