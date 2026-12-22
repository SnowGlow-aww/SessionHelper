// 各部件的朴素实现，签名见 DESIGN.md 第 6.4 节：使主窗口与面板在玻璃部件完成之前即可编写与运行。
// 由“界面基础与面板”部分替换为正式的部件；签名须保留，外观与动效以那时的为准，此处不作样式。
import { useId, useState, type ReactNode } from "react";
import type { Choice } from "@/api";
import { useIcons } from "@/app/store";
import { integer } from "@/lib/format";
import { t, unit as unitOf } from "@/i18n";

/** 分段选择。count 写在标题之后；iconOnly 时标题只供提示与读屏；fills 为占满整行；floating 为浮于顶栏 */
export function Segments<T extends string>({ label, items, value, onChange }: { label: string; items: { value: T; title: string; icon?: ReactNode; iconOnly?: boolean; count?: number }[]; value: T | null; onChange: (value: T) => void; floating?: boolean; compact?: boolean; fills?: boolean }) {
  return (
    <div role="radiogroup" aria-label={label} style={{ display: "inline-flex", gap: 2 }}>
      {items.map((item) => (
        <button key={item.value} type="button" role="radio" aria-checked={item.value === value} aria-label={item.title} title={item.title} onClick={() => onChange(item.value)}>
          {item.icon}{!item.iconOnly && item.title}{item.count !== undefined && ` ${integer(item.count)}`}
        </button>
      ))}
    </div>
  );
}

interface Press { onClick?: () => void; disabled?: boolean; busy?: boolean; children?: ReactNode }

/** 只有图标时为圆形，label 供提示与读屏 */
export const GlassButton = ({ icon, label, children, busy, disabled, onClick }: Press & { icon?: ReactNode; label: string }) =>
  <button type="button" aria-label={label} title={label} aria-busy={busy} disabled={disabled || busy} onClick={onClick}>{icon}{children}{!icon && !children && label}</button>;
export const Button = ({ busy, disabled, onClick, children }: Press & { small?: boolean; danger?: boolean }) => <button type="button" aria-busy={busy} disabled={disabled || busy} onClick={onClick}>{children}</button>;
/** 对话框中为默认的按钮，回车即执行 */
export const PrimaryButton = Button;
/** 没有底色的按钮，多为图标 */
export const QuietButton = ({ label, busy, disabled, onClick, children }: Press & { label: string }) => <button type="button" aria-label={label} title={label} aria-busy={busy} disabled={disabled || busy} onClick={onClick}>{children}</button>;

export const Switch = ({ checked, onChange, label, disabled }: { checked: boolean; onChange: (checked: boolean) => void; label: string; disabled?: boolean }) =>
  <input type="checkbox" role="switch" aria-label={label} checked={checked} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />;

export const Select = <T extends string>({ label, value, options, onChange, disabled, width }: { label: string; value: T; options: Choice[]; onChange: (value: T) => void; width?: number; disabled?: boolean }) =>
  <select aria-label={label} value={value} disabled={disabled} style={{ width }} onChange={(event) => onChange(event.target.value as T)}>{options.map((option) => <option key={option.value} value={option.value}>{option.title}</option>)}</select>;

/** 可直接填写，也可逐级增减；移开焦点或回车时提交，超出范围的取边界。zero 为 0 的说法 */
export function NumberField({ label, value, min, max, step, unit, zero, onChange, disabled }: { label: string; value: number; min: number; max: number; step: number; unit: string; zero?: string; onChange: (value: number) => void; disabled?: boolean }) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => { const next = Math.round(Number(draft)); if (draft?.trim() && Number.isFinite(next)) { const to = Math.min(max, Math.max(min, next)); if (to !== value) onChange(to); } setDraft(null); };
  return <span><input type="number" aria-label={label} value={draft ?? value} min={min} max={max} step={step} disabled={disabled} onChange={(event) => setDraft(event.target.value)} onBlur={commit} onKeyDown={(event) => event.key === "Enter" && commit()} /> {value === 0 && zero ? zero : unitOf(unit, value)}</span>;
}

export const TextField = ({ label, value, onChange, prompt, disabled }: { label: string; value: string; onChange: (value: string) => void; prompt?: string; disabled?: boolean }) =>
  <input type="text" aria-label={label} value={value} placeholder={prompt} disabled={disabled} onChange={(event) => onChange(event.target.value)} />;

export const SearchField = ({ prompt, value, onChange, onSubmit }: { prompt: string; value: string; onChange: (value: string) => void; onSubmit?: () => void; floating?: boolean }) =>
  <input type="search" aria-label={prompt} placeholder={prompt} value={value} onChange={(event) => onChange(event.target.value)} onKeyDown={(event) => event.key === "Enter" && onSubmit?.()} />;

/** trigger 为打开它的按钮中的内容，label 为其名称 */
export const Popover = ({ trigger, label, children }: { trigger: ReactNode; label: string; children: ReactNode | ((close: () => void) => ReactNode) }) => {
  const [open, setOpen] = useState(false);
  return <span><button type="button" aria-label={label} title={label} aria-expanded={open} onClick={() => setOpen(!open)}>{trigger}</button>{open && <div role="dialog" aria-label={label}>{typeof children === "function" ? children(() => setOpen(false)) : children}</div>}</span>;
};

/** 标题旁的问号，点按后显示说明 */
export const HelpTip = ({ title, children }: { title?: string; children: ReactNode }) => <Popover trigger="?" label={title ?? t("说明")}>{title && <strong>{title}</strong>}{children}</Popover>;

export interface MenuItem { title: string; onSelect: () => void; danger?: boolean; disabled?: boolean; checked?: boolean }
export const Menu = ({ trigger, label, items }: { trigger: ReactNode; label: string; items: MenuItem[] }) =>
  <Popover trigger={trigger} label={label}>{(close) => items.map((item) => <button key={item.title} type="button" role="menuitem" disabled={item.disabled} onClick={() => { close(); item.onSelect(); }}>{item.title}</button>)}</Popover>;

/** alert 用于确认：点按其外不关闭。actions 的次序为先取消、后主要，Windows 上由部件调换 */
export function Dialog({ open, onClose, title, children, actions, alert }: { open: boolean; onClose: () => void; title: string; children?: ReactNode; actions: ReactNode; alert?: boolean }) {
  const id = useId();
  if (!open) return null;
  return <div role={alert ? "alertdialog" : "dialog"} aria-modal aria-labelledby={id} onKeyDown={(event) => event.key === "Escape" && onClose()}><h2 id={id}>{title}</h2>{children}<div>{actions}</div></div>;
}

/** 主窗口的一页：标题与顶栏固定，内容在其下滚动 */
export const Page = ({ title, bar, children }: { title: string; bar?: ReactNode; children: ReactNode }) => <main><header><h1>{title}</h1>{bar}</header>{children}</main>;
/** 实底的卡片 */
export const Card = ({ children }: { children: ReactNode }) => <div data-card>{children}</div>;
export const StatTile = ({ title, value, detail, help }: { title: string; value: ReactNode; detail?: string; warns?: boolean; detailWarns?: boolean; help?: string }) => <div title={help}><small>{title}</small><div>{value}</div>{detail && <small>{detail}</small>}</div>;
export const Badge = ({ children }: { children: ReactNode }) => <span>{children}</span>;
export const Chip = ({ checked, onChange, children, disabled }: { checked: boolean; onChange: (checked: boolean) => void; children: ReactNode; disabled?: boolean }) => <button type="button" aria-pressed={checked} disabled={disabled} onClick={() => onChange(!checked)}>{children}</button>;
/** 运行、后台、等待、空闲的圆点；label 供读屏 */
export const StateDot = ({ state, label }: { state: "running" | "background" | "waiting" | "idle"; label: string }) => <i role="img" aria-label={label} style={{ display: "inline-block", width: 8, height: 8, borderRadius: 4, background: `var(--${state})` }} />;
export const Toast = ({ children }: { children: ReactNode }) => <div role="status">{children}</div>;

/** app 为会话的 tool，或用量中的应用标识 */
export function ToolIcon({ app, size = 16 }: { app: string; size?: number }) {
  const key = app === "claude-desktop" ? "claude" : app === "antigravity" ? "agy" : app, icon = useIcons().find((icon) => icon.key === key);
  return icon ? <img src={icon.src} width={size} height={size} alt="" data-look={icon.look} /> : <i style={{ display: "inline-block", width: size, height: size }} />;
}

export interface Order { column: string; ascending: boolean }
export interface Column<R> { id: string; title: string; width: number; help?: string; sorts?: boolean; cell: (row: R) => ReactNode }

/** 首列靠左、可伸展，其余靠右。排序由使用者完成；below 为某行之下展开的内容 */
export function DataTable<R>({ columns, rows, rowKey, order, onOrder, isChild, onOpen, onDelete, below }: {
  columns: Column<R>[]; rows: R[]; rowKey: (row: R) => string; order: Order | null; onOrder?: (order: Order) => void; isChild?: (row: R) => boolean; onOpen?: (row: R) => void; onDelete?: (row: R) => void; menu?: (row: R) => MenuItem[]; below?: (row: R) => ReactNode;
}) {
  return (
    <table>
      <thead><tr>{columns.map((column) => (
        <th key={column.id} title={column.help} aria-sort={order?.column === column.id ? (order.ascending ? "ascending" : "descending") : undefined}>
          {column.sorts && onOrder ? <button type="button" onClick={() => onOrder({ column: column.id, ascending: order?.column === column.id && !order.ascending })}>{column.title}</button> : column.title}
        </th>))}</tr></thead>
      <tbody>{rows.map((row) => {
        const extra = below?.(row);
        return [
          <tr key={rowKey(row)} data-child={isChild?.(row) || undefined} tabIndex={onOpen ? 0 : undefined} onClick={() => onOpen?.(row)} onKeyDown={(event) => { if (event.key === "Enter") onOpen?.(row); if (event.key === "Delete") onDelete?.(row); }}>
            {columns.map((column) => <td key={column.id}>{column.cell(row)}</td>)}
          </tr>,
          extra && <tr key={`${rowKey(row)}/`}><td colSpan={columns.length}>{extra}</td></tr>,
        ];
      })}</tbody>
    </table>
  );
}

/** page 从 0 起；unit 为“条”等 */
export function Pager({ total, unit, page, size, sizes, onPage, onSize }: { total: number; unit: string; page: number; size: number; sizes: number[]; onPage: (page: number) => void; onSize: (size: number) => void }) {
  const last = Math.max(0, Math.ceil(total / size) - 1);
  return (
    <div>
      {t("共 {0} {1}", integer(total), unitOf(unit, total))}
      <Select label={t("每页条数")} value={String(size)} options={sizes.map((size) => ({ value: String(size), title: String(size) }))} onChange={(value) => onSize(Number(value))} />
      <button type="button" aria-label={t("上一页")} disabled={page <= 0} onClick={() => onPage(page - 1)}>‹</button>
      {page + 1} / {last + 1}
      <button type="button" aria-label={t("下一页")} disabled={page >= last} onClick={() => onPage(page + 1)}>›</button>
    </div>
  );
}
