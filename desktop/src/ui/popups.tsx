// 弹出的说明、菜单与对话框。行为由 UI SDK 负责；玻璃按钮的浮层由按钮自身长出，没有底色的按钮的浮层就地淡入。
import { Children, Fragment, isValidElement, useState, type CSSProperties, type KeyboardEvent, type ReactElement, type ReactNode } from "react";
import { AlertDialog, AlertDialogBackdrop, AlertDialogContent, AlertDialogTitle } from "@ui-sdk/react/alert-dialog";
import { Dialog as DialogRoot, DialogBackdrop, DialogContent, DialogTitle } from "@ui-sdk/react/dialog";
import { Menu as MenuRoot, MenuCheckboxItem, MenuContent, MenuContextTrigger, MenuItem as Item, MenuItemIndicator, MenuTrigger } from "@ui-sdk/react/menu";
import { Popover as PopoverRoot, PopoverContent, PopoverTrigger } from "@ui-sdk/react/popover";
import { useApp } from "@/app/store";
import { Glass, useGlass } from "@/glass";
import { GlassPopupAnchor, GlassPopupSurface, useGlassPopup } from "@/glass/kit/glass-popup";
import { t } from "@/i18n";
import { join, OnGlass, useFloating } from "./basics";
import { Icon } from "./icons";

/** 打开浮层的按钮的样子：glass 为浮在内容之上的玻璃（在顶栏中为默认），quiet 没有底色，plain 与普通按钮相同，bare 只有内容 */
export type Look = "glass" | "quiet" | "plain" | "bare";
const faces: Record<Look, string> = { glass: "ui-float ui-glass-button", quiet: "ui-quiet", plain: "ui-button", bare: "ui-bare" };

interface Trigger { trigger: ReactNode; label: string; look?: Look; disabled?: boolean }

/** 由按钮打开的浮层共用的部分：glass 时按钮与浮层同为一块玻璃，其余的浮层自带玻璃的板。平时按钮的玻璃与其他按钮相同，打开期间才由浮层接手 */
function useSurface(given?: Look) {
  const floats = useFloating(), look = given ?? (floats ? "glass" : "quiet"), on = useGlass() !== "off", grows = look === "glass" && on;
  const popup = useGlassPopup({ opening: "grow" }), [open, setOpen] = useState(false), [moving, setMoving] = useState(false);
  return {
    events: { open, onOpenChange: (next: boolean) => { setOpen(next); setMoving(true); }, onOpenChangeComplete: setMoving },
    close: () => { setOpen(false); setMoving(true); },
    face: (trigger: ReactNode, className?: string) => ({
      className: join(faces[look], look === "glass" && isIcon(trigger) && "ui-round", className),
      ...(look === "glass" ? { "data-glass-host": "", "data-glass-fill": "" } : {}),
      children: <>{look === "glass" && (grows && (open || moving) ? <GlassPopupAnchor popup={popup} /> : <Glass />)}<span className="ui-face">{trigger}</span></>,
    }),
    content: { "data-glass-skip": "", ...(grows ? { "data-glass-popup": "" } : { "data-glass-host": "", "data-fades": "" }) },
    surface: grows ? <GlassPopupSurface popup={popup} /> : <Glass kind="pane" />,
  };
}

/** 只有一个图标的，画成圆形 */
const isIcon = (node: ReactNode) => isValidElement(node) && typeof node.type !== "string" && node.type !== Fragment;

/** trigger 为打开它的按钮中的内容，label 为其名称 */
export function Popover({ trigger, label, children, look, disabled, width }: Trigger & { children: ReactNode | ((close: () => void) => ReactNode); width?: number }) {
  const { events, close, face, content, surface } = useSurface(look);
  return (
    <PopoverRoot {...events}>
      <PopoverTrigger aria-label={label} title={label} disabled={disabled} {...face(trigger)} />
      <PopoverContent className="ui-popover" aria-label={label} align="center" sideOffset={8} collisionPadding={8} style={width ? { width: `calc(${width}px * var(--scale))` } : undefined} {...content}>
        {surface}
        <div className="ui-popover-body" data-glass-list=""><OnGlass value>{typeof children === "function" ? children(close) : children}</OnGlass></div>
      </PopoverContent>
    </PopoverRoot>
  );
}

/** 标题旁的问号，点按后显示说明。界面上只留名称与数值，解释放在这里 */
export const HelpTip = ({ title, children }: { title?: string; children: ReactNode }) => (
  <Popover look="bare" width={280} label={title ? t("{0}的说明", title) : t("说明")} trigger={<Icon name="help" className="ui-help" />}>
    {title && <strong className="ui-popover-title">{title}</strong>}<div className="ui-prose">{children}</div>
  </Popover>
);

/** note 为写在名称之下的一行小字，用于须在操作之前让人看到的后果 */
export interface MenuItem { title: string; onSelect: () => void; danger?: boolean; disabled?: boolean; checked?: boolean; note?: string }

const Items = ({ items }: { items: MenuItem[] }) => items.map((item, index) => {
  const common = { className: "ui-item", disabled: item.disabled, label: item.title, style: { "--glass-i": index } as CSSProperties };
  const text = <span>{item.title}{item.note && <small>{item.note}</small>}</span>;
  return item.checked === undefined
    ? <Item key={item.title} {...common} destructive={item.danger} onSelect={item.onSelect}>{text}</Item>
    : <MenuCheckboxItem key={item.title} {...common} data-glass-item="" value={item.title} checked={item.checked} onCheckedChange={item.onSelect}>{text}<MenuItemIndicator className="ui-item-check"><Icon name="check" /></MenuItemIndicator></MenuCheckboxItem>;
});

export function Menu({ trigger, label, items, look, disabled }: Trigger & { items: MenuItem[] }) {
  const { events, face, content, surface } = useSurface(look);
  return (
    <MenuRoot modal="pointer" {...events}>
      <MenuTrigger aria-label={label} title={label} disabled={disabled} {...face(trigger)} />
      <MenuContent className="ui-list ui-menu" align="end" sideOffset={6} collisionPadding={8} {...content}>{surface}<div className="ui-list-scroll" data-glass-list=""><Items items={items} /></div></MenuContent>
    </MenuRoot>
  );
}

/** 在 children 中点按右键（或菜单键、Shift+F10）打开的菜单。整个表格共用一个，items 依所点的行而定 */
export function ContextMenu({ items, children }: { items: MenuItem[]; children: ReactElement }) {
  return (
    <MenuRoot modal="pointer">
      <MenuContextTrigger render={children} />
      <MenuContent className="ui-list ui-menu" collisionPadding={8} data-glass-skip="" data-glass-host="" data-fades=""><Glass kind="pane" /><div className="ui-list-scroll" data-glass-list=""><Items items={items} /></div></MenuContent>
    </MenuRoot>
  );
}

/** 片段中的各按钮逐个取出，以便调换次序 */
const flat = (node: ReactNode): ReactNode[] => Children.toArray(node).flatMap((child) => (isValidElement<{ children?: ReactNode }>(child) && child.type === Fragment ? flat(child.props.children) : [child]));

const parts = { plain: [DialogRoot, DialogBackdrop, DialogContent, DialogTitle], alert: [AlertDialog, AlertDialogBackdrop, AlertDialogContent, AlertDialogTitle] } as const;

/** alert 用于确认：点按其外不关闭。actions 的次序为先取消、后主要，Windows 上由此处调换；extra 放在同一行的另一端。width 为默认字号下的宽度，tall 的内容自行滚动 */
export function Dialog({ open, onClose, title, children, actions, extra, alert, width = alert ? 340 : 440, tall }: { open: boolean; onClose: () => void; title: string; children?: ReactNode; actions: ReactNode; extra?: ReactNode; alert?: boolean; width?: number; tall?: boolean }) {
  const windows = useApp().platform === "windows", [Root, Backdrop, Content, Title] = parts[alert ? "alert" : "plain"] as typeof parts.plain, answers = flat(actions);
  // 回车执行主要按钮。输入法选字时的回车不算；按钮与多行的框自己处理回车
  const enter = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key !== "Enter" || event.defaultPrevented || event.nativeEvent.isComposing || !(event.target instanceof Element) || event.target.closest("button, textarea, a, [role=combobox], [role=option]")) return;
    const primary = event.currentTarget.querySelector<HTMLButtonElement>("[data-primary]:not(:disabled)");
    if (primary) { event.preventDefault(); primary.click(); }
  };
  // 确认时先落在不改变任何东西的一个按钮上，与按钮的次序无关
  const focus = alert ? ".ui-dialog-actions button:not([data-primary])" : "auto";
  return (
    <Root open={open} onOpenChange={(next) => { if (!next) onClose(); }}>
      <Backdrop className="ui-backdrop" data-glass-skip="" />
      <Content className={join("ui-dialog", tall && "ui-tall")} data-glass-skip="" data-glass-host="" initialFocus={focus} style={{ "--width": `calc(${width}px * var(--scale))` } as CSSProperties} onKeyDown={enter}>
        <Glass kind="pane" />
        <Title className="ui-dialog-title">{title}</Title>
        {children !== undefined && <div className="ui-dialog-body"><OnGlass value>{children}</OnGlass></div>}
        <div className="ui-dialog-actions">{extra && <div className="ui-dialog-extra">{extra}</div>}{windows ? answers.reverse() : answers}</div>
      </Content>
    </Root>
  );
}
