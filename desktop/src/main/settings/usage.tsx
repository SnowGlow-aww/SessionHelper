// 用量的数据来源：同步、重建、从 CC Switch 导入；以及自动取得的汇率。原出 cc-switch（MIT）的 UsageSettingsSheet.tsx。
import { useState } from "react";
import { call, type CcSwitchResult, type SyncReport } from "@/api";
import { useSettings, useUsageStatus } from "@/app";
import { t } from "@/i18n";
import { integer } from "@/lib/format";
import { Button } from "@/ui";
import { Confirm } from "../modal";
import { Ago, done, Notice, Row, Shown, useTask, warning } from "../parts";

export function useUsageSlots() {
  const { usage } = useSettings();
  return { usageActions: <Actions />, rateStatus: usage.currency !== "USD" && usage.rateSource === "auto" ? <Rate /> : null };
}

const synced = (r: SyncReport) => (r.errors.length ? warning : done)(t("同步完成：新增 {0} 条，扫描 {1} 个文件，错误 {2} 个。", integer(r.imported), integer(r.files), r.errors.length));
const rebuilt = (r: SyncReport) => (r.errors.length || r.deferred ? warning : done)(t("重建完成：导入 {0} 条，错误 {1} 个，疑似重复 {2} 条，暂缓文件 {3} 个。", integer(r.imported), r.errors.length, r.duplicates, r.deferred));

function Actions() {
  const status = useUsageStatus(), sync = useTask(), rebuild = useTask(), bring = useTask(), [asking, setAsking] = useState<"rebuild" | "import" | null>(null), [offer, setOffer] = useState<string[]>([]);
  // 三项都要改动数据库，依次进行；由他处（托盘、另一次打开的窗口）开始的同样计入
  const rebuilding = rebuild.busy || status.job === "rebuild", importing = bring.busy || status.job === "import", busy = status.syncing || rebuilding || importing || !status.available;
  const adopt = () => void bring.run(async () => { await call("usage_adopt_cc_switch"); setOffer([]); return done(t("已沿用 CC Switch 的显示设置。")); });
  const read = async () => {
    setOffer([]);
    const r: CcSwitchResult = await call("usage_import_cc_switch");
    setOffer(r.offer);
    return done(t("导入完成：请求记录 {0} 条，每日汇总 {1} 条，模型价格 {2} 条，已扫描文件的记录 {3} 条。", integer(r.requests), integer(r.days), integer(r.pricing), integer(r.files)));
  };
  return (
    <>
      <Row title={t("上次同步")} note={!status.available && status.problem ? <Notice tone="error">{status.problem}</Notice> : !status.syncing && sync.result && <Shown result={sync.result} />}>
        <span className="m-quiet"><Ago at={status.lastSync} missing={t("尚未同步")} /></span>
        <Button busy={status.syncing || sync.busy} disabled={busy} onClick={() => void sync.run(async () => synced(await call("usage_sync")))}>{t("立即同步")}</Button>
      </Row>
      <Row title={t("Codex 用量维护")} help={t("从本地 rollout 日志重新构建 Codex 会话用量。")} note={<>{t("重建前会自动备份数据库。若源 JSONL 已删除，对应历史将无法重新导入。")}<Shown result={rebuild.result} /></>}>
        <Button busy={rebuilding} disabled={busy} onClick={() => setAsking("rebuild")}>{t("重建 Codex 用量…")}</Button>
      </Row>
      <Row title={t("从 CC Switch 导入")} note={(
        <>
          {status.ccSwitch ? t("复制 CC Switch 已有的用量记录与模型价格。") : t("未找到 CC Switch 的数据库（~/.cc-switch/cc-switch.db）。")}
          <Shown result={bring.result} />
          {offer.length > 0 && (
            <div className="m-offer">
              <strong>{t("是否沿用 CC Switch 的以下设置？")}</strong>
              <ul>{offer.map((line) => <li key={line}>{line}</li>)}</ul>
              <div><Button small onClick={adopt}>{t("沿用")}</Button><Button small onClick={() => setOffer([])}>{t("保留当前设置")}</Button></div>
            </div>
          )}
        </>
      )}>
        <Button busy={importing} disabled={busy || !status.ccSwitch} onClick={() => setAsking("import")}>{t("导入…")}</Button>
      </Row>
      <Confirm open={asking === "rebuild"} onClose={() => setAsking(null)} title={t("确认重建 Codex 用量")} action={t("备份并重建")} danger onConfirm={() => void rebuild.run(async () => rebuilt(await call("usage_rebuild_codex")), (reason) => t("Codex 用量重建失败：{0}", reason))}>
        {t("此操作会清除现有 Codex 会话明细与汇总，再从本地 Codex 日志重新导入。\n\n已删除日志对应的历史将丢失；缺少父 rollout 的 fork 会暂缓导入。")}
      </Confirm>
      <Confirm open={asking === "import"} onClose={() => setAsking(null)} title={t("从 CC Switch 导入")} action={t("导入")} onConfirm={() => void bring.run(read, (reason) => t("导入失败：{0}", reason))}>
        {t("将从 CC Switch 的数据库复制用量记录与模型价格。\n\n数据库以只读方式打开，CC Switch 的数据不会改变。供应商只复制名称，用于在统计中显示；其配置、账号与密钥不会读取。\n\n若本应用尚未设置过价格目录，将一并沿用 CC Switch 的定价同步设置，包括是否自动联网更新。")}
      </Confirm>
    </>
  );
}

function Rate() {
  const { money, rate, job } = useUsageStatus(), task = useTask(), provider = rate.provider === "floatrates.com" ? "FloatRates" : "ExchangeRate-API";
  return (
    <Row title={t("汇率")} note={(
      <>
        {(task.result ?? rate.problem) && <Notice tone="warning">{task.result?.text ?? rate.problem}</Notice>}
        <span>{rate.fetchedAt === null ? t("尚未获取到汇率。每天自动获取一次，仅用于换算显示；费用仍按美元记录。") : <Fetched at={rate.fetchedAt} />}<button type="button" className="m-link" onClick={() => void call("link_open", { target: "rateProvider" })}>{t("汇率数据由 {0} 提供。", provider)}</button></span>
      </>
    )}>
      <span className="m-text m-quiet">1 USD = {money.rate} {money.currency}</span>
      <Button busy={task.busy || job === "rates"} onClick={() => void task.run(() => call("usage_refresh_rates").then(() => null))}>{t("立即更新")}</Button>
    </Row>
  );
}

/** 整句随时间更新，译文的语序因此不受限制 */
function Fetched({ at }: { at: number }) {
  const [before, after] = t("上次更新：{0}。每天自动获取一次，仅用于换算显示；费用仍按美元记录。").split("{0}");
  return <>{before}<Ago at={at} missing="" />{after}</>;
}
