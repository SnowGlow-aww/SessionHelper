// 可选择、可调整顺序的项目：选中的在前，可上移、下移；其余在后。改变次序时各行滑到新的位置。
import { useLayoutEffect, useRef } from "react";
import type { FormItem, FormValue } from "@/api";
import { t } from "@/i18n";
import { HelpTip, Icon, QuietButton, Switch } from "@/ui";

export function OrderRows({ item, change }: { item: Extract<FormItem, { kind: "order" }>; change: (value: FormValue) => void }) {
  const chosen = Array.isArray(item.value) ? item.value : [], title = new Map(item.options.map((option) => [option.value, option.title]));
  const rows = [...chosen.filter((value) => title.has(value)), ...item.options.map((option) => option.value).filter((value) => !chosen.includes(value))];
  const nodes = useRef(new Map<string, HTMLElement>()), tops = useRef(new Map<string, number>());
  useLayoutEffect(() => {
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    for (const [value, node] of nodes.current) {
      const top = node.offsetTop, before = tops.current.get(value);
      if (before !== undefined && before !== top && !still) node.animate?.([{ translate: `0 ${before - top}px` }, { translate: "0 0" }], { duration: 240, easing: "cubic-bezier(0.23, 1, 0.32, 1)" });
      tops.current.set(value, top);
    }
  }, [rows.join()]);
  const move = (from: number, by: number) => { const next = [...chosen]; [next[from], next[from + by]] = [next[from + by]!, next[from]!]; change(next); };
  return rows.map((value, index) => {
    const at = chosen.indexOf(value), on = at >= 0, name = title.get(value) ?? value;
    return (
      <div key={value} className="ui-row ui-order" data-off={!on || undefined} data-disabled={!item.enabled || undefined} ref={(node) => { if (node) nodes.current.set(value, node); else nodes.current.delete(value); }}>
        <div className="ui-row-title"><div className="ui-row-name">{name}{index === 0 && item.note && <HelpTip title={item.title}>{item.note}</HelpTip>}</div></div>
        <div className="ui-row-control">
          {on && chosen.length > 1 && <>
            <QuietButton label={t("上移{0}", name)} disabled={!item.enabled || at === 0} onClick={() => move(at, -1)}><Icon name="collapse" /></QuietButton>
            <QuietButton label={t("下移{0}", name)} disabled={!item.enabled || at === chosen.length - 1} onClick={() => move(at, 1)}><Icon name="expand" /></QuietButton>
          </>}
          <Switch label={name} checked={on} disabled={!item.enabled || on && chosen.length <= item.minimum} onChange={(next) => change(next ? [...chosen, value] : chosen.filter((other) => other !== value))} />
        </div>
      </div>
    );
  });
}
