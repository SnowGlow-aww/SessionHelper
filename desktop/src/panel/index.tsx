/** 托盘面板：标题与今日用量，其下为会话、性能、用量三页之一。高度随内容，由 Rust 据此调整窗口。 */
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { call, type PanelPage } from "@/api";
import { useApp, usePanel, useSettings, useUi, useUsageStatus } from "@/app";
import { t } from "@/i18n";
import { Ambient, GlassButton, Icon, Segments, type IconName } from "@/ui";
import { PanelUsage } from "@/usage/PanelUsage";
import { PerformancePage } from "./performance";
import { SessionsPage } from "./sessions";
import "./panel.css";

const pages: Record<PanelPage, { icon: IconName; body: () => ReactNode }> = {
  sessions: { icon: "chats", body: () => <SessionsPage /> }, performance: { icon: "gauge", body: () => <PerformancePage /> }, usage: { icon: "bars", body: () => <PanelUsage /> },
};
const title = (page: PanelPage) => ({ sessions: t("会话"), performance: t("性能"), usage: t("用量") })[page];

export default function Panel() {
  const { app: settings } = useSettings(), panel = usePanel(), [ui, setUi] = useUi(), root = useRef<HTMLDivElement>(null), own = settings.panel;
  // 每次打开时：先看是否指定了页，其次设置中的“打开时显示”，否则为上次所在的页
  const [shown, setShown] = useState({ visible: false, page: null as PanelPage | null });
  if (shown.visible !== panel.visible || shown.page !== panel.page) {
    setShown({ visible: panel.visible, page: panel.page });
    const opening = panel.page ?? (panel.visible && !shown.visible ? own.openingPage : undefined);
    if (opening && own.pages.includes(opening) && opening !== ui.panelPage) setUi({ panelPage: opening });
  }
  const page = own.pages.includes(ui.panelPage) ? ui.panelPage : own.pages[0] ?? "sessions";

  useHeight(root, panel.visible);
  useEffect(() => {
    const keys = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      if (event.key === "Escape") void call("panel_hide");
      else if ((event.ctrlKey || event.metaKey) && event.key === ",") { event.preventDefault(); void call("main_open", { page: null, session: null }); }
      else if ((event.ctrlKey || event.metaKey) && /^[1-9]$/.test(event.key) && own.pages[Number(event.key) - 1]) { event.preventDefault(); setUi({ panelPage: own.pages[Number(event.key) - 1]! }); }
    };
    addEventListener("keydown", keys);
    return () => removeEventListener("keydown", keys);
  });

  return (
    <>
      <Ambient />
      <div className="panel" ref={root} style={{ maxHeight: panel.limit, "--list": `${own.maximumHeight}px` } as React.CSSProperties}>
        <header>
          <h1>Sessions Helper</h1>
          {settings.sessions.showToday && <Today />}
          <nav aria-label={t("操作")}>
            <GlassButton icon={<Icon name="window" size={15} />} label={t("打开主窗口")} onClick={() => void call("main_open", { page: "usage", session: null })} />
            <GlassButton icon={<Icon name="gear" size={14} />} label={t("设置")} onClick={() => void call("main_open", { page: null, session: null })} />
            <GlassButton icon={<Icon name="power" size={14} />} label={t("退出")} onClick={() => void call("app_quit")} />
          </nav>
        </header>
        {own.pages.length > 1 && <Segments fills label={t("页面")} value={page} onChange={(panelPage) => setUi({ panelPage })} items={own.pages.map((page) => ({ value: page, title: title(page), icon: <Icon name={pages[page].icon} /> }))} />}
        <div className="panel-page" key={page}>{pages[page].body()}</div>
      </div>
    </>
  );
}

/** 标题旁的今日用量，显示设置中选定的项目 */
function Today() {
  const { today } = useUsageStatus(), { usage } = useSettings();
  if (!usage.todayItems.length || !today?.length) return null;
  return <span className="panel-today">{t("今日")}{today.map((text, index) => <span key={index}>{text}</span>)}</span>;
}

/** 告知内容的高度。窗口隐藏时不会重新排版，因此每次打开都量一次并告知，Rust 收到后才显示窗口 */
function useHeight(root: React.RefObject<HTMLElement | null>, visible: boolean) {
  const last = useRef(0);
  const { platform } = useApp();
  useLayoutEffect(() => {
    const node = root.current;
    if (!node || !visible) return;
    const report = (always: boolean) => {
      const height = Math.ceil(node.getBoundingClientRect().height);
      if (!height || (!always && height === last.current)) return;
      last.current = height;
      void call("panel_resize", { height }).catch(() => undefined);
    };
    report(true);
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => report(false));
    observer.observe(node);
    return () => observer.disconnect();
  }, [root, visible, platform]);
}
