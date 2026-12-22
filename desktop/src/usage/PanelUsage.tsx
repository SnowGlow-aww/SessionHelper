/** 面板的用量页，由面板的框架引用。由“主窗口界面”部分实现，见 DESIGN.md 第 6 节；现只列出合计。 */
import { useReport, useUi, useUsageStatus } from "@/app";
import { integer, money, tokens } from "@/lib/format";
import { StatTile } from "@/ui";
import { t } from "@/i18n";

export function PanelUsage() {
  const [ui] = useUi(), { money: currency } = useUsageStatus();
  const { report, problem } = useReport({ range: ui.panelRange, app: null, session: null, metric: ui.panelMetric, compact: true });
  if (!report) return <p>{problem?.message ?? t("正在读取…")}</p>;
  return (
    <div style={{ display: "flex", gap: 20 }}>
      <StatTile title="Tokens" value={tokens(report.totals.tokens)} />
      <StatTile title={t("费用")} value={money.full(report.totals.cost, 2, currency)} />
      <StatTile title={t("请求")} value={integer(report.totals.requests)} />
    </div>
  );
}
