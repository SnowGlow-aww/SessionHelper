// 导航：上为用量与定价，下为各组设置。选中的底色随选择滑动。
import { useEffect, type CSSProperties } from "react";
import type { MainPage } from "@/api";
import { useApp, useSettings } from "@/app";
import { language, t } from "@/i18n";
import icon from "../../src-tauri/icons/128x128.png";
import { Glyph } from "./glyphs";
import { Pane } from "./pane";
import { useSlide } from "./slide";

const tools: MainPage[] = ["usage", "pricing"];
const settings: MainPage[] = ["theme", "menuBar", "panel", "sessions", "alerts", "performance", "usageSettings", "phone", "backup", "general"];

export const title = (page: MainPage): string => ({
  usage: t("用量统计"), pricing: t("模型定价"), theme: t("主题"), menuBar: t("托盘"), panel: t("面板"), sessions: t("会话"), alerts: t("提醒"),
  performance: t("性能与干预"), usageSettings: t("用量"), phone: t("手机访问"), backup: t("备份"), general: t("通用"),
})[page];

export function Sidebar({ page, onOpen }: { page: MainPage; onOpen: (page: MainPage) => void }) {
  const { version } = useApp(), { fonts } = useSettings().app.panel, { box, mark } = useSlide<HTMLDivElement, HTMLElement>(page, fonts.body);
  // 窗口较矮时导航可滚动，由别处换页后选中项仍须看得见
  // 新的浏览器中 scrollIntoView 返回 Promise，不可作为 effect 的返回值
  useEffect(() => { void box.current?.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" }); }, [page]);
  const item = (name: MainPage) => (
    <button key={name} type="button" data-slide={name} aria-current={name === page ? "page" : undefined} onClick={() => onOpen(name)}><Glyph name={name} /><span>{title(name)}</span></button>
  );
  // 英文以“Performance & Actions”为准，其中的边距不随字号变化
  const width = { "--side": language() === "en" ? "calc(66px + 154px * var(--scale))" : "calc(160px * var(--scale))" };
  return (
    <Pane className="m-side" label={t("导航")} style={width as CSSProperties}>
      <div className="m-brand"><img src={icon} alt="" />Sessions Helper</div>
      <div className="m-items" ref={box}>
        <i ref={mark} className="m-chosen" aria-hidden="true" />
        {tools.map(item)}
        <h2>{t("设置")}</h2>
        {settings.map(item)}
      </div>
      <div className="m-version">{t("版本 {0}", version)}</div>
    </Pane>
  );
}
