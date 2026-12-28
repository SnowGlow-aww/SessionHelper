// 可选择、可调整顺序的项目：选中的在前，拖动左侧的把手调整次序（@dnd-kit/react）；其余在后。以键盘操作时，在把手上按上、下方向键。
import { useEffect, useRef } from "react";
import { DragDropProvider, PointerSensor } from "@dnd-kit/react";
import { isSortable, useSortable } from "@dnd-kit/react/sortable";
import type { FormItem, FormValue } from "@/api";
import { t } from "@/i18n";
import { HelpTip, Icon, Switch } from "@/ui";

type Item = Extract<FormItem, { kind: "order" }>;

export function OrderRows({ item, change }: { item: Item; change: (value: FormValue) => void }) {
  const chosen = Array.isArray(item.value) ? item.value : [], title = new Map(item.options.map((option) => [option.value, option.title]));
  const rows = [...chosen.filter((value) => title.has(value)), ...item.options.map((option) => option.value).filter((value) => !chosen.includes(value))];
  const move = (from: number, to: number) => { if (to < 0 || to >= chosen.length || from === to) return; const next = [...chosen]; next.splice(to, 0, ...next.splice(from, 1)); change(next); };
  return (
    <DragDropProvider sensors={[PointerSensor]} onDragEnd={({ canceled, operation: { source } }) => { if (!canceled && isSortable(source)) move(source.initialIndex, source.index); }}>
      {rows.map((value, index) => (
        <OrderRow key={value} value={value} index={index} name={title.get(value) ?? value} on={index < chosen.length} item={item} count={chosen.length} note={index === 0} onMove={(by) => move(index, index + by)}
          onSwitch={(next) => change(next ? [...chosen, value] : chosen.filter((other) => other !== value))} />
      ))}
    </DragDropProvider>
  );
}

function OrderRow({ value, index, name, on, item, count, note, onMove, onSwitch }: { value: string; index: number; name: string; on: boolean; item: Item; count: number; note: boolean; onMove: (by: number) => void; onSwitch: (on: boolean) => void }) {
  const fixed = !on || count < 2 || !item.enabled, { ref, handleRef, isDragSource } = useSortable({ id: value, index, disabled: fixed });
  // 移动之后焦点仍在该行的把手上，可以接着按
  const grip = useRef<HTMLButtonElement>(null), held = useRef(false);
  useEffect(() => { if (held.current) { held.current = false; grip.current?.focus(); } }, [index]);
  return (
    <div className="ui-row ui-order" data-off={!on || undefined} data-disabled={!item.enabled || undefined} data-lifted={isDragSource || undefined} ref={ref}>
      <div className="ui-row-title">
        <button type="button" className="ui-grip" ref={(node) => { grip.current = node; handleRef(node); }} disabled={fixed} title={fixed ? undefined : t("拖动以调整次序，也可按上、下方向键")} aria-label={t("调整{0}的次序", name)}
          onKeyDown={(event) => { const by = { ArrowUp: -1, ArrowDown: 1 }[event.key]; if (by) { event.preventDefault(); held.current = true; onMove(by); } }}><Icon name="grip" /></button>
        <div className="ui-row-name">{name}{note && item.note && <HelpTip title={item.title}>{item.note}</HelpTip>}</div>
      </div>
      <div className="ui-row-control"><Switch label={name} checked={on} disabled={!item.enabled || on && count <= item.minimum} onChange={onSwitch} /></div>
    </div>
  );
}
