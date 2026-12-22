// 替身，见 vite.config.ts。签名与 src/ui/index.tsx 相同；外观按 macOS 版关闭玻璃时的样子，供排版与截图。
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { Choice } from "@/api";
import { useIcons } from "../../app/store";
import { integer } from "@/lib/format";
import { t, unit as unitOf } from "@/i18n";
import { Glyph } from "@/main/glyphs";
import type { Column, MenuItem, Order } from "../../ui/index";
import "./ui.css";

export type { Column, MenuItem, Order };
interface Press { onClick?: () => void; disabled?: boolean; busy?: boolean; children?: ReactNode }

export function Segments<T extends string>({ label, items, value, onChange, floating, compact, fills }: { label: string; items: { value: T; title: string; icon?: ReactNode; iconOnly?: boolean; count?: number }[]; value: T | null; onChange: (value: T) => void; floating?: boolean; compact?: boolean; fills?: boolean }) {
  const box = useRef<HTMLDivElement>(null), mark = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const place = () => { const chosen = box.current?.querySelector<HTMLElement>("[aria-checked=true]"), node = mark.current; if (!node) return; node.hidden = !chosen; if (chosen) { node.style.transform = `translateX(${chosen.offsetLeft}px)`; node.style.width = `${chosen.offsetWidth}px`; } };
    place(); const watch = new ResizeObserver(place); watch.observe(box.current!); return () => watch.disconnect();
  }, [value, items.length]);
  return (
    <div ref={box} role="radiogroup" aria-label={label} className="s-segments" data-floating={floating || undefined} data-compact={compact || undefined} data-fills={fills || undefined}>
      <i ref={mark} />
      {items.map((item) => (
        <button key={item.value} type="button" role="radio" aria-checked={item.value === value} aria-label={item.title} title={item.iconOnly ? item.title : undefined} onClick={() => onChange(item.value)}>
          {item.icon}{!item.iconOnly && item.title}{item.count !== undefined && <small>{integer(item.count)}</small>}
        </button>
      ))}
    </div>
  );
}

export const GlassButton = ({ icon, label, children, busy, disabled, onClick }: Press & { icon?: ReactNode; label: string }) =>
  <button type="button" className="s-glass" data-round={(!!icon && !children) || undefined} aria-label={label} title={label} aria-busy={busy} disabled={disabled || busy} onClick={onClick}>{busy ? <i className="s-spin" /> : icon}{children}{!icon && !children && label}</button>;
export const Button = ({ small, danger, busy, disabled, onClick, children }: Press & { small?: boolean; danger?: boolean }) => <button type="button" className="s-button" data-small={small || undefined} data-danger={danger || undefined} aria-busy={busy} disabled={disabled || busy} onClick={onClick}>{busy && <i className="s-spin" />}{children}</button>;
export const PrimaryButton = ({ busy, disabled, onClick, children }: Press & { small?: boolean; danger?: boolean }) => <button type="button" className="s-button s-primary" aria-busy={busy} disabled={disabled || busy} onClick={onClick}>{busy && <i className="s-spin" />}{children}</button>;
export const QuietButton = ({ label, busy, disabled, onClick, children }: Press & { label: string }) => <button type="button" className="s-quiet" aria-label={label} title={label} aria-busy={busy} disabled={disabled || busy} onClick={onClick}>{children}</button>;

export const Switch = ({ checked, onChange, label, disabled }: { checked: boolean; onChange: (checked: boolean) => void; label: string; disabled?: boolean }) =>
  <input type="checkbox" role="switch" className="s-switch" aria-label={label} checked={checked} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />;
export const Select = <T extends string>({ label, value, options, onChange, disabled, width }: { label: string; value: T; options: Choice[]; onChange: (value: T) => void; width?: number; disabled?: boolean }) =>
  <span className="s-select" style={{ width: width && `calc(${width}px * var(--scale))` }}><select aria-label={label} value={value} disabled={disabled} onChange={(event) => onChange(event.target.value as T)}>{options.map((option) => <option key={option.value} value={option.value}>{option.title}</option>)}</select><Glyph name="down" /></span>;

export function NumberField({ label, value, min, max, step, unit, zero, onChange, disabled }: { label: string; value: number; min: number; max: number; step: number; unit: string; zero?: string; onChange: (value: number) => void; disabled?: boolean }) {
  const [draft, setDraft] = useState<string | null>(null), put = (next: number) => { const to = Math.min(max, Math.max(min, next)); if (to !== value) onChange(to); };
  const commit = () => { const next = Math.round(Number(draft)); if (draft?.trim() && Number.isFinite(next)) put(next); setDraft(null); };
  return (
    <span className="s-number" data-off={disabled || undefined}>
      <input inputMode="numeric" aria-label={label} value={draft ?? value} disabled={disabled} onChange={(event) => setDraft(event.target.value)} onBlur={commit} onKeyDown={(event) => event.key === "Enter" && commit()} />
      <span>{value === 0 && zero ? zero : unitOf(unit, value)}</span>
      <span className="s-steps"><button type="button" tabIndex={-1} aria-label={t("增加{0}", label)} disabled={disabled || value >= max} onClick={() => put(value + step)}><Glyph name="up" /></button><button type="button" tabIndex={-1} aria-label={t("减少{0}", label)} disabled={disabled || value <= min} onClick={() => put(value - step)}><Glyph name="down" /></button></span>
    </span>
  );
}

export const TextField = ({ label, value, onChange, prompt, disabled }: { label: string; value: string; onChange: (value: string) => void; prompt?: string; disabled?: boolean }) =>
  <input type="text" className="s-field" aria-label={label} value={value} placeholder={prompt} disabled={disabled} spellCheck={false} onChange={(event) => onChange(event.target.value)} />;
export const SearchField = ({ prompt, value, onChange, onSubmit, floating }: { prompt: string; value: string; onChange: (value: string) => void; onSubmit?: () => void; floating?: boolean }) =>
  <label className="s-search" data-floating={floating || undefined}><Glyph name="search" /><input type="search" aria-label={prompt} placeholder={prompt} value={value} onChange={(event) => onChange(event.target.value)} onKeyDown={(event) => event.key === "Enter" && onSubmit?.()} /></label>;

export const Popover = ({ trigger, label, children }: { trigger: ReactNode; label: string; children: ReactNode | ((close: () => void) => ReactNode) }) => {
  const [open, setOpen] = useState(false), box = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (event: Event) => { if (event instanceof KeyboardEvent ? event.key === "Escape" : !box.current?.contains(event.target as Node)) setOpen(false); };
    addEventListener("pointerdown", away); addEventListener("keydown", away); return () => { removeEventListener("pointerdown", away); removeEventListener("keydown", away); };
  }, [open]);
  return <span ref={box} className="s-popover"><button type="button" aria-label={label} title={label} aria-expanded={open} onClick={() => setOpen(!open)}>{trigger}</button>{open && <div role="dialog" aria-label={label}>{typeof children === "function" ? children(() => setOpen(false)) : children}</div>}</span>;
};
export const HelpTip = ({ title, children }: { title?: string; children: ReactNode }) => <span className="s-help"><Popover trigger={<Glyph name="help" />} label={title ? t("{0}的说明", title) : t("说明")}>{title && <strong>{title}</strong>}<div>{children}</div></Popover></span>;
export const Menu = ({ trigger, label, items }: { trigger: ReactNode; label: string; items: MenuItem[] }) =>
  <Popover trigger={trigger} label={label}>{(close) => <div role="menu" className="s-menu">{items.map((item) => <button key={item.title} type="button" role="menuitem" disabled={item.disabled} data-danger={item.danger || undefined} onClick={() => { close(); item.onSelect(); }}>{item.title}</button>)}</div>}</Popover>;

export function Dialog({ open, onClose, title, children, actions, alert, width = alert ? 340 : 440 }: { open: boolean; onClose: () => void; title: string; children?: ReactNode; actions: ReactNode; alert?: boolean; width?: number; tall?: boolean }) {
  const id = useId(), box = useRef<HTMLDivElement>(null);
  useEffect(() => { if (open) (box.current?.querySelector<HTMLElement>("input:not([type=checkbox]):not([type=radio])") ?? box.current)?.focus(); }, [open]);
  if (!open) return null;
  return <div className="s-veil"><div ref={box} tabIndex={-1} className="s-dialog" style={{ width: `calc(${width}px * var(--scale))` }} role={alert ? "alertdialog" : "dialog"} aria-modal aria-labelledby={id} onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); onClose(); } }}><h2 id={id}>{title}</h2>{children}<footer>{actions}</footer></div></div>;
}

export const Page = ({ title, bar, children }: { title: string; bar?: ReactNode; children: ReactNode }) => <main className="s-page"><header><h1>{title}</h1>{bar && <div>{bar}</div>}</header>{children}</main>;
export const Card = ({ children }: { children: ReactNode }) => <div className="s-card" data-card>{children}</div>;
export const StatTile = ({ title, value, detail, help, warns, detailWarns }: { title: string; value: ReactNode; detail?: string; warns?: boolean; detailWarns?: boolean; help?: string }) => <div className="s-card s-tile" title={help}><small>{title}</small><div data-warns={warns || undefined}>{value}</div>{detail && <small data-warns={detailWarns || undefined}>{detail}</small>}</div>;
export const Badge = ({ children }: { children: ReactNode }) => <span className="s-badge">{children}</span>;
export const Chip = ({ checked, onChange, children, disabled }: { checked: boolean; onChange: (checked: boolean) => void; children: ReactNode; disabled?: boolean }) => <button type="button" className="s-chip" aria-pressed={checked} disabled={disabled} onClick={() => onChange(!checked)}>{children}</button>;
export const StateDot = ({ state, label }: { state: "running" | "background" | "waiting" | "idle"; label: string }) => <i role="img" aria-label={label} title={label} style={{ display: "inline-block", flex: "none", width: 7, height: 7, borderRadius: 4, background: `var(--${state})` }} />;
export const Toast = ({ children }: { children: ReactNode }) => <div role="status">{children}</div>;

export function ToolIcon({ app, size = 16 }: { app: string; size?: number }) {
  const key = app === "claude-desktop" ? "claude" : app === "antigravity" ? "agy" : app, icon = useIcons().find((icon) => icon.key === key);
  return icon ? <img className="s-tool" src={icon.src} width={size} height={size} alt="" data-look={icon.look} /> : <i style={{ display: "inline-block", width: size, height: size }} />;
}

export function DataTable<R>({ columns, rows, rowKey, order, onOrder, isChild, onOpen, onDelete, below }: {
  columns: Column<R>[]; rows: R[]; rowKey: (row: R) => string; order: Order | null; onOrder?: (order: Order) => void; isChild?: (row: R) => boolean; onOpen?: (row: R) => void; onDelete?: (row: R) => void; menu?: (row: R) => MenuItem[]; below?: (row: R) => ReactNode;
}) {
  const total = columns.reduce((sum, column) => sum + column.width, 0);
  return (
    <div className="s-table"><table style={{ minWidth: `calc(${total}px * var(--scale) + ${(columns.length - 1) * 14 + 36}px)` }}>
      <colgroup>{columns.map((column) => <col key={column.id} style={{ width: `${(column.width / total) * 100}%` }} />)}</colgroup>
      <thead><tr>{columns.map((column) => (
        <th key={column.id} aria-sort={order?.column === column.id ? (order.ascending ? "ascending" : "descending") : undefined}>
          <span>{column.sorts && onOrder ? <button type="button" onClick={() => onOrder({ column: column.id, ascending: order?.column === column.id && !order.ascending })}>{column.title}{order?.column === column.id && <Glyph name={order.ascending ? "arrowUp" : "arrowDown"} />}</button> : column.title}{column.help && <HelpTip title={column.title}>{column.help}</HelpTip>}</span>
        </th>))}</tr></thead>
      <tbody>{rows.map((row) => {
        const extra = below?.(row), child = isChild?.(row), open = child ? undefined : onOpen;
        return [
          <tr key={rowKey(row)} data-child={child || undefined} data-tap={open ? "" : undefined} tabIndex={open ? 0 : undefined} onClick={() => open?.(row)} onKeyDown={(event) => { if (event.target !== event.currentTarget) return; if (event.key === "Enter" || event.key === " ") { event.preventDefault(); open?.(row); } if (event.key === "Delete" || event.key === "Backspace") onDelete?.(row); }}>
            {columns.map((column) => <td key={column.id}>{column.cell(row)}</td>)}
          </tr>,
          extra && <tr key={`${rowKey(row)}/`} className="s-below"><td colSpan={columns.length}>{extra}</td></tr>,
        ];
      })}</tbody>
    </table></div>
  );
}

export function Pager({ total, unit, page, size, sizes, onPage, onSize }: { total: number; unit: string; page: number; size: number; sizes: number[]; onPage: (page: number) => void; onSize: (size: number) => void }) {
  const last = Math.max(0, Math.ceil(total / size) - 1);
  return (
    <div className="s-pager">
      <span>{t("共 {0} {1}", integer(total), unitOf(unit, total))}</span>
      <Select label={t("每页条数")} value={String(size)} options={sizes.map((size) => ({ value: String(size), title: t("每页 {0} {1}", size, unit) }))} onChange={(value) => onSize(Number(value))} />
      <QuietButton label={t("上一页")} disabled={page <= 0} onClick={() => onPage(page - 1)}><Glyph name="left" /></QuietButton>
      <span>{page + 1} / {integer(last + 1)}</span>
      <QuietButton label={t("下一页")} disabled={page >= last} onClick={() => onPage(page + 1)}><Glyph name="right" /></QuietButton>
    </div>
  );
}
