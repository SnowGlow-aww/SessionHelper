// 用量统计：筛选在顶栏，其下为概览（指标与走势图同在一块）与明细。版式参考 cc-switch（MIT）的 UsageDashboard.tsx。
import { useEffect, useState } from "react";
import { call, failure, type MainPage, type UsageListing, type UsageQuery, type UsageRange } from "@/api";
import { useReport, useSessions, useSettings, useUi, useUsageStatus } from "@/app";
import { language, t } from "@/i18n";
import { day } from "@/lib/format";
import { Glyph } from "@/main/glyphs";
import { Ago, Notice, Reading } from "@/main/parts";
import { Card, GlassButton, Page, Popover, QuietButton, SearchField, Segments, StateDot, ToolIcon } from "@/ui";
import { mainMetrics, metricTitle, unitTitle } from "./facts";
import { Metrics } from "./Metrics";
import { RangeForm } from "./Range";
import { ColumnsMenu, Requests } from "./Requests";
import { UsageTable, type Listing } from "./Tables";
import { Trend } from "./Trend";
import "./usage.css";

export interface Filter { app: string | null; session: string | null }
export const rangeItems = (): { value: UsageRange["kind"]; title: string }[] => [{ value: "today", title: t("当天") }, { value: "week", title: t("7 天") }, { value: "month", title: t("30 天") }, { value: "all", title: t("全部") }];

export function UsagePage({ filter: { app, session }, onFilter, onOpen }: { filter: Filter; onFilter: (filter: Filter) => void; onOpen: (page: MainPage) => void }) {
  const [ui, setUi] = useUi(), status = useUsageStatus(), { usage: settings } = useSettings(), { sessions } = useSessions(), [search, setSearch] = useState(""), [problem, setProblem] = useState("");
  const query: UsageQuery = { range: ui.usageRange, app, session, metric: ui.usageMetric, compact: false };
  const { report, problem: failed } = useReport(query), selected = session ? report?.selected ?? null : null, { range } = query, m = status.money;

  // 页面可见时扫描得更勤
  useEffect(() => { void call("usage_watch", { visible: true }); return () => void call("usage_watch", { visible: false }); }, []);
  // 选中的会话不在所选范围内时取消
  useEffect(() => { if (session && report && report.query.session === null && JSON.stringify([report.query.range, report.query.app]) === JSON.stringify([range, app])) onFilter({ app, session: null }); }, [report]);

  const setRange = (usageRange: UsageRange) => { setUi({ usageRange }); if (session) onFilter({ app, session: null }); };
  const sync = () => { setProblem(""); call("usage_sync").catch((error: unknown) => setProblem(failure(error).message)); };
  // 已选的工具在此范围内没有用量时仍然列出，以便取消
  const apps = report ? [...report.apps, ...(app && !report.apps.some((item) => item.app === app) ? [{ app, name: app }] : [])] : [];
  const bar = (
    <>
      {selected && (
        <div className="u-session">
          {sessions.filter((item) => item.id === selected.id && item.state !== "idle").map((item) => <StateDot key={item.id} state="running" label={item.label} />)}
          <ToolIcon app={selected.app} size={15} /><span title={selected.name}>{selected.name}</span>
          {selected.openable && <QuietButton label={t("打开会话")} onClick={() => { setProblem(""); call("session_open", { id: selected.id }).catch((error: unknown) => setProblem(failure(error).message)); }}><Glyph name="open" size={1.15} /></QuietButton>}
          <QuietButton label={t("查看全部用量")} onClick={() => onFilter({ app, session: null })}><Glyph name="close" size={1.1} /></QuietButton>
        </div>
      )}
      <Segments floating label={t("时间范围")} items={rangeItems()} value={range.kind === "custom" ? null : range.kind} onChange={(kind) => setRange({ kind } as UsageRange)} />
      <Popover trigger={range.kind === "custom" ? <span className="u-custom"><Glyph name="calendar" size={1.3} />{range.to === null ? t("{0} 至今", day(range.from)) : t("{0} 至 {1}", day(range.from), day(range.to))}</span> : <Glyph name="calendar" size={1.3} />} label={t("自定义范围")}>
        {(close) => <RangeForm range={range} start={report?.start ?? null} onApply={setRange} onClose={close} />}
      </Popover>
      {(apps.length > 1 || app) && (
        <Segments floating label={t("工具")} items={[{ value: "", title: t("全部") }, ...apps.map((item) => ({ value: item.app, title: item.name, icon: <ToolIcon app={item.app} />, iconOnly: true }))]} value={app ?? ""} onChange={(next) => onFilter({ app: next || null, session: null })} />
      )}
    </>
  );
  // 与标题同在一行，不随其余控件折行
  const tools = (
    <>
      <GlassButton icon={<Glyph name="refresh" size={1.2} />} label={t("立即同步")} busy={status.syncing} disabled={!status.available} onClick={sync}><span className="u-ago">{status.syncing ? t("正在同步") : <Ago at={status.lastSync} missing={t("同步")} />}</span></GlassButton>
      <GlassButton icon={<Glyph name="usageSettings" size={1.3} />} label={t("用量设置")} onClick={() => onOpen("usageSettings")} />
    </>
  );

  const shown: UsageListing[] = selected ? ["models", "requests"] : ["models", "tools", "sessions", "requests"], listing = shown.includes(ui.listing) ? ui.listing : "models", english = language() === "en";
  const listingTitle: Record<UsageListing, string> = english ? { models: "Models", tools: "Tools", sessions: "Sessions", requests: "Requests" } : { models: t("模型"), tools: t("工具"), sessions: t("会话"), requests: t("请求明细") };
  // 会话较多时才提供搜索
  const searches = listing === "sessions" && (report?.sessions.length ?? 0) > 12;
  return (
    <Page title={t("用量统计")} bar={bar} tools={tools}>
      <div className="u-page">
        {[...new Set([problem, status.problem, failed?.message].filter((text) => !!text))].map((text) => <Notice key={text} tone="warning">{text}</Notice>)}
        {!report ? !failed && <Reading>{status.firstScan ? t("正在首次扫描会话日志，可能需要一两分钟…") : undefined}</Reading> : (
          <>
            <Card><div className="u-card">
              <Metrics report={report} metric={ui.usageMetric} money={m} more={ui.moreMetrics || !(mainMetrics as readonly string[]).includes(ui.usageMetric)} onMetric={(usageMetric) => setUi({ usageMetric })}
                // 收起后其中的指标不再可见，图表随之换回
                onMore={(moreMetrics) => setUi({ moreMetrics, ...(!moreMetrics && ui.usageMetric === "duration" && { usageMetric: "tokens" }) })} />
              {report.totals.requests ? (
                <div className="u-overview">
                  <div className="u-heading"><span>{metricTitle(report.query.metric)}<span className="u-gap" />{unitTitle(report.unit, report.bars.length)}</span>{!selected && report.comparison && <span>{report.comparison}</span>}</div>
                  <Trend report={report} money={m} chart={settings.trendChart} height={206} />
                </div>
              ) : <p className="u-empty u-none">{status.firstScan ? t("正在首次扫描会话日志，可能需要一两分钟…") : t("所选范围内暂无用量")}</p>}
            </div></Card>
            {report.totals.requests > 0 && (
              <Card><div className="u-card">
                <div className="u-tools">
                  <Segments label={t("明细")} items={shown.map((value) => ({ value, title: listingTitle[value], count: { models: report.models.length, tools: report.tools.length, sessions: report.sessions.length, requests: report.logged || undefined }[value] }))} value={listing} onChange={(listing) => setUi({ listing })} />
                  {searches ? <SearchField prompt={t("搜索会话")} value={search} onChange={setSearch} /> : listing === "requests" && <ColumnsMenu />}
                </div>
                {listing === "requests" ? <Requests query={query} money={m} />
                  : <UsageTable report={report} listing={listing as Listing} search={searches ? search : ""} money={m} onSession={(id) => onFilter({ app, session: id })} onPricing={() => onOpen("pricing")} />}
              </div></Card>
            )}
          </>
        )}
      </div>
    </Page>
  );
}
