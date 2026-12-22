// 新增或编辑一条价格。有未保存的修改时，关闭前先确认。原出 cc-switch（MIT）的 PricingEditModal.tsx。
import { useEffect, useState } from "react";
import { call, failure, type CatalogSource, type PricingRow } from "@/api";
import { t } from "@/i18n";
import { Button, Card, PrimaryButton, TextField } from "@/ui";
import { Confirm, Modal } from "../modal";
import { Notice, Row } from "../parts";
import { ImportDialog } from "./Picker";

export interface Draft { row: PricingRow; isNew: boolean }

/** 只接受普通写法的非负十进制数，不接受正负号与科学计数法 */
export const isPrice = (text: string) => /^\d+(\.\d+)?$/.test(text.trim());
/** 保存前的检查；没有问题时为空 */
export const flaw = (row: PricingRow): string => (!row.id.trim() ? t("请填写模型 ID") : !row.name.trim() ? t("请填写显示名称") : [row.input, row.output, row.cacheRead, row.cacheWrite].every(isPrice) ? "" : t("价格必须为非负数"));
const trimmed = (row: PricingRow) => Object.fromEntries(Object.entries(row).map(([key, value]) => [key, value.trim()])) as unknown as PricingRow;

export function Editor({ draft, rows, source, onClose, onSaved }: { draft: Draft | null; rows: PricingRow[]; source: CatalogSource; onClose: () => void; onSaved: (text: string) => void }) {
  // 关闭时内容保留到淡出为止
  const [shown, setShown] = useState<Draft | null>(draft), [value, setValue] = useState<PricingRow | null>(draft?.row ?? null), [problem, setProblem] = useState(""), [saving, setSaving] = useState(false), [leaving, setLeaving] = useState(false), [importing, setImporting] = useState(false);
  useEffect(() => { if (draft) { setShown(draft); setValue(draft.row); setProblem(""); setSaving(false); } }, [draft]);
  if (!shown || !value) return null;
  const { isNew, row } = shown, dirty = (Object.keys(row) as (keyof PricingRow)[]).some((key) => row[key] !== value[key]), set = (change: Partial<PricingRow>) => { setProblem(""); setValue({ ...value, ...change }); };
  const close = () => { if (saving) return; if (dirty) setLeaving(true); else onClose(); };
  const save = () => {
    if (saving) return;
    const found = flaw(value);
    if (found) { setProblem(found); return; }
    setSaving(true);
    call("pricing_save", { row: trimmed(value) }).then(() => { onSaved(isNew ? t("定价已添加。") : t("定价已更新。")); onClose(); }, (error: unknown) => setProblem(failure(error).message)).finally(() => setSaving(false));
  };
  const price = (key: "input" | "output" | "cacheRead" | "cacheWrite", title: string) => <Row title={title}><span className="p-price"><TextField label={title} value={value[key]} onChange={(text) => set({ [key]: text })} /></span></Row>;
  return (
    <>
      <Modal width={460} open={draft !== null} onClose={close} title={isNew ? t("新增定价") : t("编辑定价")} onEnter={save} actions={<><Button onClick={close}>{t("取消")}</Button><PrimaryButton busy={saving} onClick={save}>{isNew ? t("添加") : t("保存")}</PrimaryButton></>}>
        <div className="p-editor">
          <Card>
            <Row title={t("模型 ID")}>{isNew ? <span className="p-text"><TextField label={t("模型 ID")} value={value.id} prompt={t("例如：claude-opus-5-6")} onChange={(id) => set({ id })} /></span> : <span className="p-id m-text" title={value.id}>{value.id}</span>}</Row>
            <Row title={t("显示名称")}><span className="p-text"><TextField label={t("显示名称")} value={value.name} prompt={t("例如：Claude Opus 5.6")} onChange={(name) => set({ name })} /></span></Row>
          </Card>
          {isNew && (
            <div className="p-aside">
              <span>{rows.some((other) => other.id === value.id.trim()) && t("该模型 ID 已有定价，保存后将覆盖原有价格。")}</span>
              <Button small onClick={() => setImporting(true)}>{t("从 {0} 导入…", source)}</Button>
            </div>
          )}
          <h3>{t("单价（美元 / 每百万 Token）")}</h3>
          <Card>{price("input", t("输入成本"))}{price("output", t("输出成本"))}{price("cacheRead", t("缓存读取成本"))}{price("cacheWrite", t("缓存写入成本"))}</Card>
          {problem && <Notice tone="error">{problem}</Notice>}
        </div>
      </Modal>
      <Confirm open={leaving} onClose={() => setLeaving(false)} title={t("有未保存的修改")} action={t("放弃修改")} cancel={t("继续编辑")} danger onConfirm={onClose}>{t("关闭后，当前的修改不会保存。")}</Confirm>
      <ImportDialog open={importing} source={source} onClose={() => setImporting(false)} onDone={(text) => { onSaved(text); onClose(); }} />
    </>
  );
}
