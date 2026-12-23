// 价格目录：来源、自动同步、同步范围与本地定价文件。原出 cc-switch（MIT）的 ModelsDevAutoSyncPanel.tsx。
import { useState } from "react";
import { call, failure, type CatalogConfig, type CatalogSource } from "@/api";
import { useCatalog, useUsageStatus } from "@/app";
import { t } from "@/i18n";
import { dated } from "@/lib/format";
import { Button, Card, HelpTip, Menu, Select, Switch } from "@/ui";
import { Glyph } from "../glyphs";
import { Confirm } from "../modal";
import { Ago, done, Notice, problem, useTask, type Result } from "../parts";
import { SelectionDialog } from "./Picker";

export function CatalogPanel({ file, onNotice, onReload }: { file: string; onNotice: (result: Result | null) => void; onReload: () => Promise<void> }) {
  const { config, lastSync, problem: failed, syncing } = useCatalog(), { available } = useUsageStatus(), { source } = config, [asking, setAsking] = useState(false), [choosing, setChoosing] = useState(false), saving = useTask(), sync = useTask(), busy = saving.busy || syncing || sync.busy || !available;
  // 更换来源或开启自动同步后，由 Rust 随即同步一次
  const save = (change: Partial<CatalogConfig>) => { onNotice(null); void saving.run(() => call("catalog_configure", { config: { ...config, ...change } }).then(() => null, (error: unknown) => onNotice(problem(t("保存失败：{0}", failure(error).message))))); };
  const run = () => { onNotice(null); void sync.run(async () => {
    try {
      const { checked, changed } = await call("catalog_sync");
      // 其间已更换目录而没有写入时两者均为 0，不作提示
      if (checked || changed) onNotice(done(t("定价同步完成：检查 {0} 个模型，更新 {1} 个。", checked, changed)));
    } catch (error) { onNotice(problem(t("定价同步失败：{0}", failure(error).message))); }
  }); };
  const reload = async () => {
    onNotice(null);
    try { await call("pricing_reload"); await onReload(); onNotice(done(t("本地定价文件已重新加载。"))); } catch (error) { onNotice(problem(t("重新加载本地定价文件失败：{0}", failure(error).message))); }
  };
  const reveal = () => { call("pricing_reveal").catch((error: unknown) => onNotice(problem(failure(error).message))); };
  return (
    <Card>
      <div className="p-catalog">
        <div className="p-state">
          <div><strong>{config.autoSync ? t("{0} 同步 · 已开启", source) : t("{0} 同步 · 已关闭", source)}</strong><HelpTip title={t("{0} 同步如何工作", source)}>{t("开启后，在后台获取所选模型的最新价格，最多每 6 小时一次；可以自动包含常用模型。")}</HelpTip></div>
          <span title={lastSync === null ? undefined : dated(lastSync)}><LastSync at={lastSync} common={config.includeCommon} /></span>
        </div>
        <div className="p-actions">
          <Select label={t("定价数据源")} value={source} options={[{ value: "models.dev", title: "models.dev" }, { value: "modelinfo.dev", title: "modelinfo.dev" }]} disabled={busy} onChange={(next) => { if (next !== source) save({ source: next as CatalogSource }); }} />
          <Switch label={t("自动同步 {0} 定价", source)} checked={config.autoSync} disabled={busy} onChange={(on) => (on ? setAsking(true) : save({ autoSync: false }))} />
          <Button disabled={busy} onClick={() => setChoosing(true)}>{t("选择模型…")}</Button>
          <Button busy={syncing || sync.busy} disabled={busy} onClick={run}>{t("立即同步")}</Button>
          <Menu trigger={<Glyph name="more" size={1.5} />} label={t("更多定价操作")} items={[...(file ? [{ title: t("本地定价文件：{0}", file), disabled: true, onSelect: () => undefined }] : []), { title: t("在文件管理器中显示"), onSelect: reveal }, { title: t("重新加载文件"), onSelect: () => void reload() }]} />
        </div>
        {failed && <Notice tone="error">{t("上次自动同步失败：{0}", failed)}</Notice>}
        {source === "modelinfo.dev" && <Credit />}
      </div>
      <Confirm open={asking} onClose={() => setAsking(false)} title={t("是否开启自动同步定价？")} action={t("开启自动同步")} onConfirm={() => save({ autoSync: true })}>
        {t("开启后，将在后台定期从 {0} 更新所选模型的价格（最多每 6 小时一次）。同一模型 ID 的内置价格与手动设置的价格都会被覆盖。", source)}
      </Confirm>
      <SelectionDialog open={choosing} config={config} onClose={() => setChoosing(false)} onSaved={() => onNotice(done(t("自动定价同步选择已保存。")))} />
    </Card>
  );
}

const LastSync = ({ at, common }: { at: number | null; common: boolean }) => {
  const [before, after] = t("上次同步：{0}").split("{0}"), [start, end] = common ? t("{0} · 含常用模型").split("{0}") : ["", ""];
  return <>{start}{at === null ? t("从未同步") : <>{before}<Ago at={at} missing="" />{after}</>}{end}</>;
};

/** 目录的来源与许可，按其要求署名 */
function Credit() {
  const link = (target: "modelInfoDev" | "ccBy", text: string) => <button type="button" className="m-link" onClick={() => void call("link_open", { target })}>{text}</button>;
  const [before, middle, after] = t("数据来自 {0}，以 {1} 许可发布。").split(/\{[01]\}/);
  return <p className="p-credit">{before}{link("modelInfoDev", "modelinfo.dev")}{middle}{link("ccBy", "CC BY 4.0")}{after}</p>;
}
