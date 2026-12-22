// 价格目录的两个对话框：导入一个模型的价格，与选择自动同步哪些模型。目录近万条，筛选在 Rust 中进行，此处只列出其给出的若干条。
// 原出 cc-switch（MIT）的 ModelsDevPickerDialog.tsx。
import { useEffect, useRef, useState, type ReactNode } from "react";
import { call, failure, type CatalogConfig, type CatalogEntry, type CatalogPage, type CatalogPick, type CatalogPurpose, type CatalogQuery, type CatalogSource } from "@/api";
import { t } from "@/i18n";
import { integer } from "@/lib/format";
import { Badge, Button, PrimaryButton, SearchField, Select } from "@/ui";
import { Confirm, Modal } from "../modal";
import { Check, Notice, Reading } from "../parts";

/** 载入目录后按条件筛选。条件改变时先保留原有的结果；较早的结果丢弃 */
function useCatalogPage(open: boolean, source: CatalogSource, purpose: CatalogPurpose, draft: CatalogConfig | null) {
  const [text, setText] = useState(""), [provider, setProvider] = useState(""), [ready, setReady] = useState(false), [page, setPage] = useState<CatalogPage | null>(null), [problem, setProblem] = useState(""), turn = useRef(0), visit = useRef(0);
  const query: CatalogQuery = { text, provider: provider || null, purpose, draft };
  const load = () => {
    const own = ++visit.current;
    setProblem(""); setReady(false); setPage(null);
    call("catalog_load", { force: false }).then(() => { if (own === visit.current) setReady(true); }, (error: unknown) => { if (own === visit.current) setProblem(failure(error).message); });
  };
  useEffect(() => {
    if (!open) return;
    setText(""); setProvider(""); load();
    return () => { visit.current++; turn.current++; };
  }, [open, source]);
  useEffect(() => {
    if (!open || !ready) return;
    const own = ++turn.current, timer = setTimeout(() => {
      call("catalog_search", { query }).then((next) => { if (own === turn.current) setPage(next); }, (error: unknown) => { if (own === turn.current) setProblem(failure(error).message); });
    }, page ? 120 : 0);
    return () => clearTimeout(timer);
  }, [open, ready, JSON.stringify(query)]);
  return { query, text, setText, provider, setProvider, page, setPage, problem, load, active: !!text.trim() || !!provider };
}
type Search = ReturnType<typeof useCatalogPage>;

function Filled({ search, source, children }: { search: Search; source: CatalogSource; children: (page: CatalogPage) => ReactNode }) {
  if (search.problem) return <div className="p-blank p-fill"><Notice tone="error">{search.problem}</Notice><Button onClick={search.load}>{t("重试")}</Button></div>;
  return search.page ? children(search.page) : <div className="p-fill"><Reading>{t("正在从 {0} 获取…", source)}</Reading></div>;
}

const Filter = ({ search, page }: { search: Search; page: CatalogPage }) => (
  <div className="p-filter">
    <Select label={t("供应商")} width={190} value={search.provider} options={[{ value: "", title: t("全部供应商") }, ...page.providers]} onChange={search.setProvider} />
    <SearchField prompt={t("搜索模型或供应商")} value={search.text} onChange={search.setText} />
  </div>
);

function Entries({ page, active, kind, chosen, onChoose }: { page: CatalogPage; active: boolean; kind: "radio" | "checkbox"; chosen: (entry: CatalogEntry) => boolean; onChoose: (entry: CatalogEntry) => void }) {
  const price = (text: string | null) => (text === null ? <td className="u-faint" title={t("目录未公布此项价格")}>—</td> : <td>${text}</td>);
  return (
    <>
      <div className="p-entries">
        <table>
          <thead><tr><th>{t("模型")}</th><th>{t("输入")}</th><th>{t("输出")}</th><th>{t("缓存命中")}</th><th>{t("缓存写入")}</th></tr></thead>
          <tbody>{page.entries.map((entry) => (
            <tr key={entry.key} data-on={chosen(entry) || undefined} onClick={(event) => { if (!(event.target as HTMLElement).closest("label")) onChoose(entry); }}>
              <td><label title={entry.model}><input type={kind} name="catalog" checked={chosen(entry)} onChange={() => onChoose(entry)} />
                <span><span><b>{entry.name}</b><em>{entry.provider}</em>{kind === "checkbox" && entry.common && <Badge>{t("常用")}</Badge>}<small>{entry.released}</small></span><code>{entry.id}</code></span></label></td>
              {price(entry.input)}{price(entry.output)}{price(entry.cacheRead)}{price(entry.cacheWrite)}
            </tr>
          ))}</tbody>
        </table>
        {!page.entries.length && <p className="u-empty">{t("没有匹配的模型")}</p>}
      </div>
      {page.total > page.entries.length && <p className="p-count">{active ? t("仅显示前 {0} 条，共 {1} 条结果，请缩小搜索范围。", integer(page.entries.length), integer(page.total)) : t("默认显示最新发布的 {0} 个模型（共 {1} 个），输入关键字可搜索全部。", integer(page.entries.length), integer(page.total))}</p>}
    </>
  );
}

export function ImportDialog({ open, source, onClose, onDone }: { open: boolean; source: CatalogSource; onClose: () => void; onDone: (text: string) => void }) {
  const search = useCatalogPage(open, source, "import", null), [chosen, setChosen] = useState<CatalogEntry | null>(null), [busy, setBusy] = useState(false), [problem, setProblem] = useState("");
  useEffect(() => { if (open) { setChosen(null); setProblem(""); } }, [open]);
  // 筛选后不再列出的，不可导入
  const ready = !!chosen && !!search.page?.entries.some((entry) => entry.key === chosen.key) && !busy;
  const run = () => {
    if (!ready) return;
    setBusy(true); setProblem("");
    call("catalog_import", { keys: [chosen.key] }).then(() => { onClose(); onDone(t("已导入 {0} 的定价。", chosen.name)); }, (error: unknown) => setProblem(failure(error).message)).finally(() => setBusy(false));
  };
  return (
    <Modal width={780} open={open} onClose={() => { if (!busy) onClose(); }} title={t("从 {0} 导入定价", source)} onEnter={run} actions={<><Button disabled={busy} onClick={onClose}>{t("取消")}</Button><PrimaryButton busy={busy} disabled={!ready} onClick={run}>{t("导入")}</PrimaryButton></>}>
      <div className="p-picker">
        <p>{t("请选择要导入的模型（价格单位：美元 / 每百万 Token），每次导入一个。")}</p>
        <Filled search={search} source={source}>{(page) => <><Filter search={search} page={page} /><Entries page={page} active={search.active} kind="radio" chosen={(entry) => entry.key === chosen?.key} onChoose={setChosen} /></>}</Filled>
        {problem && <Notice tone="error">{problem}</Notice>}
      </div>
    </Modal>
  );
}

export function SelectionDialog({ open, config, onClose, onSaved }: { open: boolean; config: CatalogConfig; onClose: () => void; onSaved: () => void }) {
  const [draft, setDraft] = useState(config), search = useCatalogPage(open, draft.source, "select", draft), [busy, setBusy] = useState(false), [problem, setProblem] = useState(""), [leaving, setLeaving] = useState(false);
  // 勾选由 Rust 计算；连续点按时依次进行，每次以上一次的结果为准
  const latest = useRef(config), queue = useRef<Promise<unknown>>(Promise.resolve()), opened = useRef(config);
  const adopt = (next: CatalogConfig) => { latest.current = next; setDraft(next); };
  useEffect(() => { if (open) { opened.current = config; adopt(config); setProblem(""); } }, [open]);
  const pick = (pick: CatalogPick) => { queue.current = queue.current.then(() => call("catalog_pick", { draft: latest.current, pick })).then(adopt, (error: unknown) => setProblem(failure(error).message)); };
  const toggle = (entry: CatalogEntry) => { if (search.page) search.setPage({ ...search.page, entries: search.page.entries.map((item) => (item.key === entry.key ? { ...item, synced: !item.synced } : item)) }); pick({ kind: "toggle", key: entry.key }); };
  const shape = (value: CatalogConfig) => JSON.stringify([value.includeCommon, [...value.selected].sort(), [...value.excluded].sort()]), dirty = shape(draft) !== shape(opened.current);
  const close = () => { if (busy) return; if (dirty) setLeaving(true); else onClose(); };
  const save = () => {
    if (busy || !search.page) return;
    setBusy(true); setProblem("");
    // 等最后一次勾选算完
    void queue.current.then(() => call("catalog_configure", { config: latest.current })).then(() => { onClose(); onSaved(); }, (error: unknown) => setProblem(failure(error).message)).finally(() => setBusy(false));
  };
  return (
    <>
      <Modal width={780} open={open} onClose={close} title={t("选择自动同步定价的模型")} onEnter={save} actions={<><Button disabled={busy} onClick={close}>{t("取消")}</Button><PrimaryButton busy={busy} disabled={!search.page} onClick={save}>{t("保存")}</PrimaryButton></>}>
        <div className="p-picker">
          <p>{t("可通过搜索与供应商筛选，选择需要自动更新价格的模型；选择结果保存在本机。")}</p>
          <Filled search={search} source={draft.source}>{(page) => (
            <>
              <div className="p-common"><Check checked={draft.includeCommon} onChange={(includeCommon) => adopt({ ...latest.current, includeCommon })}><b>{t("自动包含常用模型")}</b><small>{t("自动选择 {0} 个近期的 Claude、GPT、Gemini、Grok、DeepSeek、Qwen、MiMo、LongCat、Kimi、MiniMax 与 GLM 模型。", page.common)}</small></Check></div>
              <Filter search={search} page={page} />
              <div className="p-bulk"><span title={t("规范化后模型 ID 相同的选项只会导入一次。")}>{t("已选择 {0} 个模型", integer(page.selected))}</span><Button small disabled={!page.total} onClick={() => pick({ kind: "all", query: { ...search.query, draft: null } })}>{t("全选筛选结果（{0}）", integer(page.total))}</Button><Button small disabled={!page.total} onClick={() => pick({ kind: "none", query: { ...search.query, draft: null } })}>{t("清空筛选结果")}</Button></div>
              <Entries page={page} active={search.active} kind="checkbox" chosen={(entry) => entry.synced} onChoose={toggle} />
            </>
          )}</Filled>
          {problem && <Notice tone="error">{problem}</Notice>}
        </div>
      </Modal>
      <Confirm open={leaving} onClose={() => setLeaving(false)} title={t("有未保存的修改")} action={t("放弃修改")} cancel={t("继续编辑")} danger onConfirm={onClose}>{t("关闭后，当前的修改不会保存。")}</Confirm>
    </>
  );
}
