// 模型定价：价格目录的同步，以及价格表的查找与编辑。移植自 macOS 版，原出 cc-switch（MIT）的 PricingConfigPanel.tsx。
import { useEffect, useMemo, useRef, useState } from "react";
import { call, failure, type PricingRow, type PricingTable } from "@/api";
import { useCatalog, useUsageStatus } from "@/app";
import { compare, t } from "@/i18n";
import { tokens } from "@/lib/format";
import { Badge, Button, Card, DataTable, GlassButton, HelpTip, Menu, Page, QuietButton, SearchField, type Column, type Order } from "@/ui";
import { unitPrice } from "@/usage/facts";
import { Glyph } from "../glyphs";
import { Confirm } from "../modal";
import { done, more, Notice, problem as failed, Reading, Shown, type Result } from "../parts";
import { CatalogPanel } from "./CatalogPanel";
import { ImportDialog } from "./Picker";
import { Editor, type Draft } from "./Editor";
import "./pricing.css";

type Price = "input" | "output" | "cacheRead" | "cacheWrite";
export const label = (row: PricingRow) => row.name || row.id;
export const blank = (id = ""): PricingRow => ({ id, name: "", input: "0", output: "0", cacheRead: "0", cacheWrite: "0" });

/** 模型 ID 或显示名称的开头或任意词首与查询内容一致即为匹配；与模型 ID 完全一致的排在最前 */
export function search(rows: PricingRow[], text: string): PricingRow[] {
  const needle = text.trim().toLowerCase();
  if (!needle) return rows;
  const starts = (text: string) => { const low = text.toLowerCase(); for (let at = low.indexOf(needle); at >= 0; at = low.indexOf(needle, at + 1)) if (at === 0 || /[\s\-._/]/.test(low[at - 1]!)) return true; return false; };
  const found = rows.filter((row) => starts(row.id) || starts(row.name)), exact = found.findIndex((row) => row.id.toLowerCase() === needle);
  return exact > 0 ? [found[exact]!, ...found.slice(0, exact), ...found.slice(exact + 1)] : found;
}

/** 未点选表头时保持价格表原有的次序 */
export function sorted(rows: PricingRow[], order: Order | null): PricingRow[] {
  if (!order) return rows;
  const way = order.ascending ? 1 : -1, column = order.column as Price | "name" | "id";
  const by = column === "name" || column === "id" ? (a: PricingRow, b: PricingRow) => compare(column === "id" ? a.id : label(a), column === "id" ? b.id : label(b)) : (a: PricingRow, b: PricingRow) => (Number(a[column]) || 0) - (Number(b[column]) || 0);
  return [...rows].sort((a, b) => by(a, b) * way || (a.id < b.id ? -1 : 1));
}

export function Pricing() {
  const { revision, available } = useUsageStatus(), catalog = useCatalog(), source = catalog.config.source;
  const [table, setTable] = useState<PricingTable | null>(null), [problem, setProblem] = useState(""), [notice, setNotice] = useState<Result | null>(null), [text, setText] = useState(""), [order, setOrder] = useState<Order | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null), [removing, setRemoving] = useState<PricingRow | null>(null), [asking, setAsking] = useState(false), [importing, setImporting] = useState(false), turn = useRef(0);
  const load = async () => {
    const own = ++turn.current;
    try { const next = await call("pricing_list"); if (own === turn.current) { setTable(next); setProblem(""); } } catch (error) { if (own === turn.current) setProblem(t("加载定价数据失败：{0}", failure(error).message)); }
  };
  useEffect(() => { void load(); return () => { turn.current++; }; }, [revision]);

  const rows = useMemo(() => sorted(search(table?.rows ?? [], text), order), [table, text, order]), name = text.trim();
  const edit = (row: PricingRow) => setDraft({ row, isNew: false }), add = (id = "") => setDraft({ row: blank(id), isNew: true }), ask = (row: PricingRow) => { setRemoving(row); setAsking(true); };
  const saved = (text: string) => { setNotice(done(text)); void load(); };
  const remove = () => { if (removing) call("pricing_delete", { id: removing.id }).then(() => saved(t("定价已删除。")), (error: unknown) => setNotice(failed(t("删除失败：{0}", failure(error).message)))); };

  const price = (id: Price, title: string): Column<PricingRow> => ({ id, title, width: 72, sorts: true, cell: (row) => unitPrice(row[id]) });
  const columns: Column<PricingRow>[] = [
    { id: "name", title: t("模型"), width: 170, sorts: true, cell: (row) => <span className="p-name" title={label(row)}>{label(row)}</span> },
    { id: "id", title: t("模型 ID"), width: 190, sorts: true, cell: (row) => <span className="p-id" title={row.id}>{row.id}</span> },
    price("input", t("输入")), price("output", t("输出")), price("cacheRead", t("缓存命中")), price("cacheWrite", t("缓存写入")),
    { id: "delete", title: "", width: 28, cell: (row) => <span className="p-delete" onClick={(event) => event.stopPropagation()} onKeyDown={(event) => event.stopPropagation()}><QuietButton label={t("删除 {0} 的定价", label(row))} onClick={() => ask(row)}><Glyph name="trash" size={1.2} /></QuietButton></span> },
  ];
  const bar = (
    <>
      <SearchField floating prompt={t("搜索模型 ID 或名称")} value={text} onChange={setText} onSubmit={() => { if (name && table) { if (rows[0]) edit(rows[0]); else add(name); } }} />
      <GlassButton label={t("从 {0} 导入…", source)} disabled={!available || catalog.syncing} onClick={() => setImporting(true)}>{t("从 {0} 导入…", source)}</GlassButton>
      <GlassButton icon={<Glyph name="plus" size={1.1} />} label={t("新增定价")} disabled={!available} onClick={() => add()}>{t("新增定价")}</GlassButton>
    </>
  );
  return (
    <Page title={t("模型定价")} bar={bar}>
      <div className="p-page">
        <CatalogPanel file={table?.file ?? ""} onNotice={setNotice} onReload={load} />
        <Shown result={notice} />
        {!!table?.unpriced.length && <Unpriced models={table.unpriced} onAdd={add} />}
        {!table ? (problem ? <Card><div className="p-blank"><Notice tone="error">{problem}</Notice><Button onClick={() => void load()}>{t("重试")}</Button></div></Card> : <Reading />) : (
          <section>
            <div className="p-heading"><h2>{t("价格表")}</h2><Badge>{table.rows.length}</Badge><HelpTip title={t("成本如何计算")}>{t("每条请求按模型定价计算成本：新增输入、输出、缓存命中、缓存写入各乘以对应单价，再相加。")}</HelpTip><span>{t("美元 / 每百万 Token")}</span></div>
            {problem && <div className="p-problem"><Notice tone="error">{problem}</Notice></div>}
            <Card>
              {rows.length > 0 && <DataTable columns={columns} rows={rows} rowKey={(row) => row.id} order={order} onOrder={setOrder} onOpen={edit} onDelete={ask} menu={(row) => [{ title: t("编辑…"), onSelect: () => edit(row) }, { title: t("删除…"), danger: true, onSelect: () => ask(row) }]} />}
              {!table.rows.length ? <div className="p-blank">{t("暂无定价数据，请点击“新增定价”添加。")}</div> : !rows.length && <div className="p-blank"><span>{t("没有匹配“{0}”的模型", name)}</span><Button onClick={() => add(name)}>{t("新增 {0} 的定价", name)}</Button></div>}
            </Card>
          </section>
        )}
      </div>
      <Editor draft={draft} rows={table?.rows ?? []} source={source} onClose={() => setDraft(null)} onSaved={saved} />
      <ImportDialog open={importing} source={source} onClose={() => setImporting(false)} onDone={saved} />
      <Confirm open={asking} onClose={() => setAsking(false)} title={t("确认删除")} action={t("删除")} danger onConfirm={remove}>{t("确定要删除 {0} 的定价吗？此操作无法撤销。", removing ? label(removing) : "")}</Confirm>
    </Page>
  );
}

/** 有用量但没有价格的模型，其费用按 0 计入，须提示 */
function Unpriced({ models, onAdd }: { models: PricingTable["unpriced"]; onAdd: (id: string) => void }) {
  const names = models.slice(0, 3).map((model) => model.model).join(t("、"));
  return (
    <div className="p-hint">
      <Notice tone="warning">{models.length > 3 ? t("{0} 个有用量的模型尚无价格，费用未计入：{1} 等", models.length, names) : t("{0} 个有用量的模型尚无价格，费用未计入：{1}", models.length, names)}</Notice>
      <Menu {...more({ look: "plain" })} trigger={<span className="p-add">{t("添加价格")}<Glyph name="down" size={1} /></span>} label={t("添加价格")} items={models.map((model) => ({ title: t("{0}（{1} Token）", model.model, tokens(model.tokens)), onSelect: () => onAdd(model.model) }))} />
    </div>
  );
}
