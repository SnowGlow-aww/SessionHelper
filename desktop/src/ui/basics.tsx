// 按钮、卡片、标签与页面。版式与原版 Parts.swift 相同：玻璃只用于浮在内容之上的一层，卡片实底，圆角自外向内递减。
import { createContext, use, useEffect, useLayoutEffect, useRef, useState, type ComponentProps, type ReactNode } from "react";
import { useIcons } from "@/app/store";
import { Glass } from "@/glass";
import { t } from "@/i18n";
import { Icon } from "./icons";
import { HelpTip } from "./popups";

export const join = (...names: (string | false | null | undefined)[]) => names.filter(Boolean).join(" ");

/** 位于玻璃的浮层或对话框之中：其中的开关不再用玻璃，否则两层玻璃会不断相互重新取图 */
export const OnGlass = createContext(false);

/** 位于 Page 的顶栏之中：其中的分段、搜索与弹出按钮默认为玻璃 */
export const InBar = createContext(false);

export const Spinner = () => <i className="ui-spinner" aria-hidden />;

// ───────────── 按钮 ─────────────

interface Press { onClick?: () => void; disabled?: boolean; busy?: boolean; children?: ReactNode }

type Face = Omit<ComponentProps<"button">, "children"> & { busy?: boolean; children?: ReactNode };
/** 移到首位、翻到末页或开始等待的按钮按下后随即停用，焦点若因此丢失，其后的按键便没有着落：停用时仍有焦点的先留住焦点，只是不再执行，移开后才真正停用 */
function Plain({ busy, disabled, children, onClick, ...rest }: Face) {
  const [held, hold] = useState(false), off = disabled || busy;
  return <button type="button" aria-busy={busy || undefined} disabled={off && !held} aria-disabled={off || undefined} onFocus={() => hold(true)} onBlur={() => hold(false)} onClick={off ? undefined : onClick} {...rest}>{children}</button>;
}

/** 只有图标时为圆形，label 供提示与读屏 */
export function GlassButton({ icon, label, children, busy, disabled, onClick }: Press & { icon?: ReactNode; label: string }) {
  const text = children ?? (icon ? null : label);
  return (
    <Plain className={join("ui-float ui-glass-button", !text && "ui-round")} data-glass-host="" aria-label={label} title={text === label ? undefined : label} busy={busy} disabled={disabled} onClick={onClick}>
      <Glass />{busy ? <Spinner /> : icon}{text !== null && <span>{text}</span>}
    </Plain>
  );
}

/** 浅色底的胶囊；danger 为红字 */
export const Button = ({ small, danger, busy, children, ...rest }: Press & { small?: boolean; danger?: boolean }) =>
  <Plain className={join("ui-button", small && "ui-small", danger && "ui-danger")} busy={busy} {...rest}>{busy && <Spinner />}{children}</Plain>;

/** 对话框中为默认的按钮，回车即执行 */
export const PrimaryButton = ({ busy, children, ...rest }: Press & { small?: boolean; danger?: boolean }) =>
  <Plain className="ui-primary" data-glass-host="" data-primary="" busy={busy} {...rest}><Glass kind="painted" />{busy && <Spinner />}<span>{children}</span></Plain>;

/** 没有底色的按钮，悬停时才显出，多为图标 */
export const QuietButton = ({ label, busy, children, ...rest }: Press & { label: string }) =>
  <Plain className="ui-quiet" aria-label={label} title={label} busy={busy} {...rest}>{busy ? <Spinner /> : children}</Plain>;

// ───────────── 卡片与标签 ─────────────

/** 实底的卡片 */
export const Card = ({ children, className }: { children: ReactNode; className?: string }) => <div className={join("ui-card", className)}>{children}</div>;

/** 合计一格：名称、数值与一行小字。help 为完整的说明，悬停时显示 */
export const StatTile = ({ title, value, detail, warns, detailWarns, help }: { title: string; value: ReactNode; detail?: string; warns?: boolean; detailWarns?: boolean; help?: string }) => (
  <div className="ui-card ui-tile" title={help}>
    <div className="ui-tile-title">{title}</div>
    <div className={join("ui-figure", warns && "ui-warns")}>{value}</div>
    {detail && <div className={join("ui-tile-detail", detailWarns && "ui-warns")} title={help ? undefined : detail}>{detail}</div>}
  </div>
);

/** 计数与短标签 */
export const Badge = ({ children }: { children: ReactNode }) => <span className="ui-badge">{children}</span>;

/** 可多选的一组短标签，选中的为淡底色 */
export const Chip = ({ checked, onChange, children, disabled }: { checked: boolean; onChange: (checked: boolean) => void; children: ReactNode; disabled?: boolean }) =>
  <button type="button" className="ui-chip" aria-pressed={checked} disabled={disabled} onClick={() => onChange(!checked)}>{children}</button>;

/** 运行、后台、等待、空闲的圆点；label 供读屏 */
export const StateDot = ({ state, label, size = 8 }: { state: "running" | "background" | "waiting" | "idle"; label: string; size?: number }) =>
  <i className="ui-dot" role="img" aria-label={label} style={{ width: size, height: size, background: `var(--${state})` }} />;

/** 浮在窗口下方的一句话。显示多久由使用者决定，见 useToast */
export const Toast = ({ children }: { children: ReactNode }) => (
  <div className="ui-toast" role="status"><div className="ui-float" data-glass-host="" data-glass-skip=""><Glass kind="pane" /><span>{children}</span></div></div>
);

/** 返回要放入界面的提示与显示它的函数，数秒后自行消失 */
export function useToast(): [ReactNode, (text: string | null) => void] {
  const [text, setText] = useState<string | null>(null);
  useEffect(() => { if (!text) return; const timer = setTimeout(() => setText(null), 2600 + text.length * 90); return () => clearTimeout(timer); }, [text]);
  return [text ? <Toast key={text}>{text}</Toast> : null, setText];
}

// ───────────── 工具图标 ─────────────

/** 单色图标的内容，以当前的文字颜色重画；含遮罩等不便改色的为 null */
const inks = new Map<string, { box: string; paths: { d: string; rule: "evenodd" | "nonzero"; opacity?: string }[] } | null>();
function ink(src: string) {
  if (!inks.has(src)) inks.set(src, read(src));
  return inks.get(src)!;
}
function read(src: string) {
  const head = "data:image/svg+xml;base64,";
  if (!src.startsWith(head)) return null;
  const root = new DOMParser().parseFromString(atob(src.slice(head.length)), "image/svg+xml").documentElement, box = root.getAttribute("viewBox");
  const all = [...root.querySelectorAll("*")].filter((node) => !["g", "title", "defs", "clipPath", "mask"].includes(node.localName) && !node.closest("defs, mask, clipPath"));
  if (!box || !all.length || all.some((node) => node.localName !== "path" || node.closest("[transform]"))) return null;
  return { box, paths: all.map((node) => ({ d: node.getAttribute("d") ?? "", rule: node.closest("[fill-rule]")?.getAttribute("fill-rule") === "evenodd" ? "evenodd" as const : "nonzero" as const, opacity: node.getAttribute("fill-opacity") ?? undefined })) };
}

const iconOf = (app: string) => (app === "claude-desktop" ? "claude" : app === "antigravity" ? "agy" : app);

// 画成 SVG 而不用图片元素：分段滑过时，玻璃只能照出 SVG 与文字
/** app 为会话的 tool，或用量中的应用标识 */
export function ToolIcon({ app, size = 16 }: { app: string; size?: number }) {
  const icon = useIcons().find((icon) => icon.key === iconOf(app));
  if (!icon) return <i className="ui-tool" style={{ width: size, height: size }} />;
  const plain = icon.look === "mono" ? ink(icon.src) : null;
  return plain
    ? <svg className="ui-tool" viewBox={plain.box} width={size} height={size} fill="currentColor" aria-hidden>{plain.paths.map((path, index) => <path key={index} d={path.d} fillRule={path.rule} fillOpacity={path.opacity} />)}</svg>
    : <svg className="ui-tool" viewBox="0 0 24 24" width={size} height={size} aria-hidden data-look={icon.look}><image href={icon.src} width={24} height={24} /></svg>;
}

/** 该工具的图标是桌面应用自身的图标（自带底色），还是单独的图形 */
export const useIconLook = (app: string) => useIcons().find((icon) => icon.key === iconOf(app))?.look ?? "color";

// ───────────── 设置的一节与一行 ─────────────

/** 一节：标题与一张卡片，其中各行以细线分隔。有标题的，说明收进标题旁的问号；没有标题的写在卡片之下，用于须让人看到的后果 */
export const Group = ({ title, note, children }: { title?: ReactNode; note?: ReactNode; children: ReactNode }) => (
  <section className="ui-group">
    {title && <h2>{title}{note && <HelpTip>{note}</HelpTip>}</h2>}
    <div className="ui-card ui-rows">{children}</div>
    {!title && note && <p className="ui-note">{note}</p>}
  </section>
);

/** 一行：名称在左，控件在右。note 收进问号；pinned 的常驻显示在名称之下。wide 的控件另占一行 */
export const Row = ({ title, icon, note, pinned, disabled, wide, children }: { title?: ReactNode; icon?: ReactNode; note?: ReactNode; pinned?: boolean; disabled?: boolean; wide?: boolean; children?: ReactNode }) => (
  <div className={join("ui-row", wide && "ui-wide")} data-disabled={disabled || undefined}>
    {title !== undefined && (
      <div className="ui-row-title">
        {icon}
        <div><div className="ui-row-name">{title}{note && !pinned && <HelpTip title={typeof title === "string" ? title : undefined}>{note}</HelpTip>}</div>{note && pinned && <small>{note}</small>}</div>
      </div>
    )}
    {children !== undefined && <div className="ui-row-control">{children}</div>}
  </div>
);

/** 没有内容时的一句说明 */
export const Empty = ({ children }: { children: ReactNode }) => <p className="ui-empty">{children}</p>;

/** 操作的结果，显示在对应的设置旁边 */
export const Notice = ({ tone, children }: { tone: "done" | "warning" | "error"; children: ReactNode }) =>
  <p className="ui-notice" data-tone={tone} role={tone === "done" ? "status" : "alert"}><Icon name={tone} /><span>{children}</span></p>;

// ───────────── 页面 ─────────────

/** 主窗口的一页：标题与顶栏固定，内容在其下滚动，经过顶栏时渐隐。放不下时顶栏的控件（bar）另起一行，tools 中的仍与标题同在一行 */
export function Page({ title, bar, tools, children }: { title: string; bar?: ReactNode; tools?: ReactNode; children: ReactNode }) {
  const root = useRef<HTMLElement>(null), head = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const [page, header] = [root.current, head.current];
    if (!page || !header) return;
    let known = -1, timer: ReturnType<typeof setTimeout> | undefined;
    const parts = [...header.children] as HTMLElement[];
    const write = () => {
      // 同在一行时 tools 排在最后；放不下时改为紧随标题，使 bar 独占其下
      delete header.dataset.wraps;
      if (parts.some((part) => part.offsetTop >= parts[0]!.offsetTop + parts[0]!.offsetHeight)) header.dataset.wraps = "";
      const next = header.offsetHeight;
      if (next === known) return;
      known = next;
      page.style.setProperty("--bar", `${next}px`);
      // 渐隐的位置写成算好的像素：玻璃取图时认不出 calc()，便会照下没有渐隐的文字
      for (const [name, by] of [["--fade-from", -30], ["--fade-by", -14], ["--fade-to", 2]] as const) page.style.setProperty(name, `${next + by}px`);
      // 其下的内容随之移动，而顶栏的玻璃可能已照下移动之前的样子，此后不会自行更新；玻璃在 120 毫秒之内也不重复取图，因此稍后以窗口大小改变告知
      clearTimeout(timer);
      timer = setTimeout(() => dispatchEvent(new Event("resize")), 160);
    };
    write();
    if (typeof ResizeObserver === "undefined") return () => clearTimeout(timer);
    const observer = new ResizeObserver(write);
    for (const node of [header, ...parts]) observer.observe(node);
    return () => { observer.disconnect(); clearTimeout(timer); };
  }, []);
  return (
    <main className="ui-page" ref={root}>
      <div className="ui-scroll" tabIndex={-1}><div className="ui-content">{children}</div></div>
      <header className="ui-bar" ref={head}><h1>{title}</h1><InBar value>{bar && <div className="ui-bar-items">{bar}</div>}{tools && <div className="ui-bar-items ui-bar-tools">{tools}</div>}</InBar></header>
    </main>
  );
}

/** 在顶栏中默认为玻璃 */
export const useFloating = (given?: boolean) => { const inside = use(InBar); return given ?? inside; };

/** 加载中的一句话 */
export const Loading = () => <Empty>{t("正在读取…")}</Empty>;
