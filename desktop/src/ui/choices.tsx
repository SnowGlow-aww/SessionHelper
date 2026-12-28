// 分段选择、开关与下拉。键盘、焦点与读屏由 UI SDK 负责，外观为玻璃；玻璃停用时各有普通的外观，切换同样滑动。
import { use, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/react/segmented-control";
import { Select as SelectRoot, SelectContent, SelectItem, SelectItemIndicator, SelectList, SelectTrigger, SelectValue } from "@ui-sdk/react/select";
import type { Choice } from "@/api";
import { useTheme } from "@/app/store";
import { useSide } from "@/app/theme";
import { Glass, useGlass } from "@/glass";
import { Switch as GlassSwitch } from "@/glass/kit/controls/Switch";
import { GlassLens } from "@/glass/kit/glass-lens";
import { GlassPopupAnchor, GlassPopupSurface, useGlassPopup } from "@/glass/kit/glass-popup";
import { integer } from "@/lib/format";
import { join, OnGlass, useFloating } from "./basics";
import { Icon } from "./icons";

/** 分段选择。count 写在标题之后；iconOnly 时标题只供提示与读屏；fills 为占满整行；plain 用于卡片之内的次一级选择，没有槽，只有选中的一块带浅底；floating 为浮于内容之上的玻璃，在顶栏中为默认 */
export function Segments<T extends string>({ label, items, value, onChange, floating, compact, fills, plain }: { label: string; items: { value: T; title: string; icon?: ReactNode; iconOnly?: boolean; count?: number }[]; value: T | null; onChange: (value: T) => void; floating?: boolean; compact?: boolean; fills?: boolean; plain?: boolean }) {
  const glass = useGlass() !== "off" && !plain, floats = useFloating(floating), box = useRef<HTMLDivElement>(null), text = items.map((item) => `${item.title} ${item.count}`).join();
  // 放不下时先略去数量，仍放不下的才截短标题
  useLayoutEffect(() => {
    const node = box.current, around = node?.parentElement;
    if (!node || !around) return;
    const check = () => {
      delete node.dataset.tight;
      if (node.scrollWidth > node.clientWidth + 1) node.dataset.tight = "";
    };
    check();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(check);
    observer.observe(around);
    return () => observer.disconnect();
  }, [text]);
  return (
    <SegmentedControl<T> ref={box} className={join("ui-segments", floats && "ui-float", compact && "ui-compact", fills && "ui-fills", plain && "ui-plain")} data-glass-host={floats ? "" : undefined} aria-label={label} value={value} onValueChange={(next) => { if (next !== null && next !== value) onChange(next); }}>
      {floats && <Glass still />}
      {glass ? <GlassLens value={value} /> : <SegmentedControlIndicator className="ui-thumb ui-slides" />}
      {items.map((item) => (
        <SegmentedControlItem key={item.value} value={item.value} className={join("ui-segment", item.iconOnly && "ui-icon-only")} aria-label={item.iconOnly || item.count !== undefined ? item.title : undefined} title={item.iconOnly ? item.title : undefined}>
          {glass && item.value === value && <span data-glass-highlight="" className="ui-thumb" />}
          <span className="ui-segment-label">
            {item.icon}
            {/* 选中后字重改变，先以隐藏的粗体占好宽度，各段不随之移动 */}
            {!item.iconOnly && <span className="ui-steady" data-text={item.title}><span>{item.title}</span></span>}
            {item.count !== undefined && <small>{integer(item.count)}</small>}
          </span>
        </SegmentedControlItem>
      ))}
    </SegmentedControl>
  );
}

/** label 供读屏。所示总是 checked：点按之后没有随之改变的（取消、写入失败），移回原处 */
export function Switch({ checked, onChange, label, disabled }: { checked: boolean; onChange: (checked: boolean) => void; label: string; disabled?: boolean }) {
  const glass = useGlass() !== "off" && !use(OnGlass), theme = useTheme(), side = useSide();
  const host = useRef<HTMLSpanElement>(null), held = useRef(false);
  // 玻璃的开关点按后自行移动，此后只在 checked 改变时才随之改变，因此另记下所点的一边。操作进行时停用，结束后再核对
  const [wanted, want] = useState<boolean | null>(null);
  useEffect(() => {
    if (wanted === null || disabled) return;
    const timer = setTimeout(() => want(null), wanted === checked ? 0 : 160);
    return () => clearTimeout(timer);
  }, [wanted, checked, disabled]);
  // 停用或改换外观时节点失去焦点，恢复之后还给它
  useLayoutEffect(() => { if (held.current && !disabled && document.activeElement === document.body) host.current?.querySelector<HTMLElement>("[role=switch]")?.focus(); }, [glass, disabled]);
  return (
    <span className="ui-switch-host" ref={host} onFocus={() => { held.current = true; }} onBlur={(event) => { if (!(event.target as HTMLInputElement).disabled) held.current = false; }}>
      {glass
        ? <label className="ui-glass-switch"><span className="ui-hidden">{label}</span><GlassSwitch size="sm" label="" checked={wanted ?? checked} disabled={disabled} color={theme[side].accent} onChange={(next) => { want(next); onChange(next); }} /></label>
        : <input type="checkbox" role="switch" className="ui-switch" aria-label={label} checked={checked} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />}
    </span>
  );
}

/**
 * 下拉选择。width 为默认字号下的宽度，不写时随内容。框为平面的浅底，不占用玻璃的绘制；只在打开与收起的途中成为玻璃，列表由它拉出、再收回
 */
export function Select<T extends string>({ label, value, options, onChange, disabled, width }: { label: string; value: T; options: Choice[]; onChange: (value: T) => void; width?: number; disabled?: boolean }) {
  const glass = useGlass() !== "off", popup = useGlassPopup({ matchWidth: true });
  const [open, setOpen] = useState(false), [moving, setMoving] = useState(false);
  return (
    <SelectRoot<T> items={options.map((option) => ({ value: option.value as T, label: option.title }))} value={value} disabled={disabled} modal="pointer"
      onValueChange={(next) => { if (next !== null && next !== value) onChange(next); }} onOpenChange={(next) => { setOpen(next); setMoving(true); }} onOpenChangeComplete={() => setMoving(false)}>
      <SelectTrigger className="ui-select" data-glass-host="" data-glass-fill="" data-moving={moving || undefined} aria-label={label} style={width ? { width: `calc(${width}px * var(--scale))` } : undefined}>
        {glass && (open || moving) && <GlassPopupAnchor popup={popup} />}
        <span className="ui-select-face"><SelectValue /><Icon name="expand" /></span>
      </SelectTrigger>
      <SelectContent className="ui-list" data-glass-skip="" {...(glass ? { "data-glass-popup": "" } : {})} align="start" sideOffset={glass ? 9 : 5} collisionPadding={8}>
        {glass && <GlassPopupSurface popup={popup} />}
        <SelectList className="ui-list-scroll" data-glass-list="">
          {options.map((option, index) => (
            <SelectItem key={option.value} value={option.value as T} className="ui-item" style={{ "--glass-i": index } as CSSProperties}>
              <span>{option.title}</span><SelectItemIndicator className="ui-item-check"><Icon name="check" /></SelectItemIndicator>
            </SelectItem>
          ))}
        </SelectList>
      </SelectContent>
    </SelectRoot>
  );
}
