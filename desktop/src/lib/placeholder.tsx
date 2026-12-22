// 契约阶段的占位：用上各状态、部件与命令，确认数据、权限与事件都通。两个窗口的界面完成后删除。
import { useEffect, useState, type CSSProperties } from "react";
import { call, here, type Commands } from "@/api";
import { FormView, useApp, useIcons, useNow, usePerformance, usePhone, useReport, useSessions, useSettings, useTheme, useUsageStatus } from "@/app";
import { t } from "@/i18n";
import { ago, elapsed, metric, percent, rate, tokens, money } from "@/lib/format";
import { DataTable, StateDot, ToolIcon } from "@/ui";
import { PanelUsage } from "@/usage/PanelUsage";

export function Placeholder() {
  const info = useApp(), { app: settings } = useSettings(), theme = useTheme(), icons = useIcons(), { sessions } = useSessions(), status = useUsageStatus(), now = useNow(), [refused, setRefused] = useState<boolean | null>(null);
  const { report } = useReport({ range: { kind: "week" }, app: null, session: null, metric: "tokens", compact: false }), dark = settings.appearance.mode === "dark";
  const colors = Object.fromEntries(Object.entries(dark ? theme.dark : theme.light).map(([name, color]) => [`--${name}`, color]));
  useEffect(() => {
    // 属于另一窗口的命令应被拒绝；在浏览器中没有权限可言
    const other: keyof Commands = here === "panel" ? "phone_get" : "performance_get";
    void call(other).then(() => setRefused(false), () => setRefused(true));
  }, []);
  return (
    <main data-refused={refused} style={{ ...(colors as CSSProperties), font: "15px system-ui, sans-serif", padding: 24, minHeight: "100vh", boxSizing: "border-box", background: "var(--ground)", color: "var(--text)" }}>
      <h1 style={{ font: "600 20px system-ui, sans-serif", margin: "0 0 14px" }}>Sessions Helper</h1>
      <p>{t("版本 {0}", info.version)} · {info.device} · {icons.length} · {t("上次同步")} {status.lastSync ? ago(status.lastSync, now) : "—"}</p>
      <DataTable order={null} rows={sessions} rowKey={(session) => session.id} columns={[
        { id: "name", title: t("会话"), width: 200, cell: (session) => <><StateDot state={session.state === "busy" || session.state === "other" ? "running" : session.state} label={session.label} /> <ToolIcon app={session.tool} /> {session.name}</> },
        { id: "model", title: t("模型"), width: 200, cell: (session) => `${session.usage.modelName} ${session.usage.effortName}` }, { id: "time", title: t("时间"), width: 100, cell: (session) => elapsed(session.stateSince, now) },
      ]} />
      {report && <p>Tokens {tokens(report.totals.tokens)} · {money.full(report.totals.cost, 2, status.money)} · {rate(report.totals.hitRate ?? 0)} · {metric("speed", report.totals.timing.speed ?? 0, status.money)} · {report.comparison}</p>}
      {here === "panel" ? <PanelExtra /> : <MainExtra />}
    </main>
  );
}

function PanelExtra() {
  const load = usePerformance();
  return <><p>CPU {percent(load.total.cpu)} · {load.pressure.text}</p><PanelUsage /></>;
}

function MainExtra() {
  const phone = usePhone();
  return <><p>{phone.address}</p><FormView section="alerts" slots={{ notifyStatus: <em>{t("通知")}</em> }} /></>;
}
