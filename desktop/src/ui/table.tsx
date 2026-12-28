// 数据表格与翻页栏。以网格排版而不用 <table>：行间的细线与悬停的底色须画在行上，而部分网页引擎不支持以表格的行定位。表头固定在滚动区域顶端，行高一致，文字左对齐、数值右对齐，表头与其下的内容同侧，只有名称与排序所依的一列加粗；放不下时可横向滚动。
import { Fragment, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type MouseEvent, type ReactElement, type ReactNode } from "react";
import { integer } from "@/lib/format";
import { t, unit as unitOf } from "@/i18n";
import { join, QuietButton } from "./basics";
import { Select } from "./choices";
import { Icon } from "./icons";
import { ContextMenu, HelpTip, type MenuItem } from "./popups";

export interface Order { column: string; ascending: boolean }
/** width 为默认字号下的理想宽度，有余量时各列按比例加宽；help 收进表头的问号；number 为数值列，右对齐 */
export interface Column<R> { id: string; title: string; width: number; help?: string; sorts?: boolean; number?: boolean; cell: (row: R) => ReactNode }

const GAP = 16, EDGE = 16;

/**
 * 排序由使用者完成。isChild 为行内缩进的次级行；onOpen 可点按或以空格、回车执行，行内另有按钮时按钮优先；onDelete 为删除键；
 * menu 为右键菜单；below 为某行之下展开的内容；label 为表格的名称，供读屏
 */
export function DataTable<R>({ columns, rows, rowKey, order, onOrder, isChild, onOpen, onDelete, menu, below, label }: {
  columns: Column<R>[]; rows: R[]; rowKey: (row: R) => string; order: Order | null; onOrder?: (order: Order) => void; isChild?: (row: R) => boolean;
  onOpen?: (row: R) => void; onDelete?: (row: R) => void; menu?: (row: R) => MenuItem[]; below?: (row: R) => ReactNode; label?: string;
}) {
  const box = useRef<HTMLDivElement>(null), [tight, setTight] = useState(false), [picked, setPicked] = useState<MenuItem[]>([]);
  const ideal = columns.reduce((sum, column) => sum + column.width, 0), gaps = GAP * Math.max(columns.length - 1, 0) + EDGE * 2;
  // 横向滚动的容器会使表头不能随页面固定，因此只在放不下时才用
  useLayoutEffect(() => {
    const node = box.current;
    if (!node || typeof ResizeObserver === "undefined") return;
    const check = () => setTight(node.clientWidth + 0.5 < ideal * (parseFloat(getComputedStyle(node).getPropertyValue("--scale")) || 1) + gaps);
    check();
    const observer = new ResizeObserver(check);
    observer.observe(node);
    return () => observer.disconnect();
  }, [ideal, gaps]);

  const inner = (target: EventTarget, row: EventTarget) => target instanceof Element && target !== row && !!target.closest("button, a, input, [role=menu], [role=dialog]");
  const press = (row: R) => (event: MouseEvent) => { if (!inner(event.target, event.currentTarget)) onOpen?.(row); };
  const keys = (row: R) => (event: KeyboardEvent) => {
    if (event.target !== event.currentTarget) return;
    if ((event.key === "Enter" || event.key === " ") && onOpen) { event.preventDefault(); onOpen(row); }
    if ((event.key === "Delete" || event.key === "Backspace") && onDelete) { event.preventDefault(); onDelete(row); }
  };
  // 菜单的内容依所点的行而定。Shift+F10 不经过右键的事件，因此取得焦点时也先行备好
  const pick = (target: EventTarget) => { const key = target instanceof Element ? target.closest<HTMLElement>("[data-row]")?.dataset.row : undefined, row = rows.find((row) => rowKey(row) === key), items = row && menu ? menu(row) : []; setPicked(items); return items.length > 0; };
  const track = columns.map((column) => `minmax(calc(${column.width}px * var(--scale)), ${column.width}fr)`).join(" ");
  const body: ReactElement = (
    <div role="rowgroup" onFocusCapture={menu && ((event) => pick(event.target))} onContextMenuCapture={menu && ((event) => { if (!pick(event.target)) event.stopPropagation(); })}>
      {rows.map((row, index) => {
        const key = rowKey(row), child = isChild?.(row), extra = below?.(row), active = !child && (onOpen || onDelete || menu);
        return (
          <Fragment key={key}>
            <div role="row" data-row={key} className={join("ui-tr", child && "ui-child", !!onOpen && !child && "ui-opens", index === 0 && "ui-first")} tabIndex={active ? 0 : undefined} onClick={onOpen && !child ? press(row) : undefined} onKeyDown={active ? keys(row) : undefined}>
              {columns.map((column) => <div role="cell" key={column.id} data-number={column.number || undefined} data-sorted={(column.sorts && order?.column === column.id) || undefined}>{column.cell(row)}</div>)}
            </div>
            {extra && <div role="row" className="ui-below"><div role="cell">{extra}</div></div>}
          </Fragment>
        );
      })}
    </div>
  );
  return (
    <div className="ui-table" ref={box} data-tight={tight || undefined}>
      <div role="table" aria-label={label} style={{ "--columns": track, minWidth: `calc(${ideal}px * var(--scale) + ${gaps}px)` } as CSSProperties}>
        <div role="rowgroup" className="ui-thead"><div role="row" className="ui-tr">{columns.map((column) => {
          const active = !!column.sorts && order?.column === column.id;
          return (
            <div key={column.id} role="columnheader" data-number={column.number || undefined} className={join("ui-head", active && "ui-active")} aria-sort={active ? (order.ascending ? "ascending" : "descending") : undefined}>
              {column.sorts && onOrder
                ? <button type="button" title={t("按{0}排序", column.title)} onClick={() => onOrder({ column: column.id, ascending: active && !order.ascending })}>{column.title}{active && <Icon name={order.ascending ? "up" : "down"} />}</button>
                : <span>{column.title}</span>}
              {column.help && <HelpTip title={column.title}>{column.help}</HelpTip>}
            </div>
          );
        })}</div></div>
        {menu ? <ContextMenu items={picked}>{body}</ContextMenu> : body}
      </div>
    </div>
  );
}

/** page 从 0 起；unit 为“条”等。改变每页条数后回到第一页 */
export function Pager({ total, unit, page, size, sizes, onPage, onSize }: { total: number; unit: string; page: number; size: number; sizes: number[]; onPage: (page: number) => void; onSize: (size: number) => void }) {
  const pages = Math.max(1, Math.ceil(total / size)), at = Math.min(page + 1, pages);
  return (
    <div className="ui-pager">
      <span>{t("共 {0} {1}", integer(total), unitOf(unit, total))}</span>
      <Select label={t("每页条数")} value={String(size)} options={sizes.map((size) => ({ value: String(size), title: t("每页 {0} {1}", size, unit) }))} onChange={(value) => { onSize(Number(value)); onPage(0); }} />
      <QuietButton label={t("上一页")} disabled={page <= 0} onClick={() => onPage(page - 1)}><Icon name="back" /></QuietButton>
      <span aria-live="polite">{at} / {integer(pages)}</span>
      <QuietButton label={t("下一页")} disabled={page + 1 >= pages} onClick={() => onPage(page + 1)}><Icon name="chevron" /></QuietButton>
    </div>
  );
}
