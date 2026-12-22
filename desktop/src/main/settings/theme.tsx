// 自定义主题：复制当前主题后逐项修改。写回后由 Rust 给出全部颜色与对比度提示，因此显示的总是已生效的值。
import { useEffect, useRef, useState } from "react";
import { call, failure, type Side, type SlotValue, type ThemeChange, type ThemeEditor } from "@/api";
import { useSettings } from "@/app";
import { t, tc } from "@/i18n";
import { Button, NumberField, Segments, TextField } from "@/ui";
import { Confirm } from "../modal";
import { Notice, Row, useSettled } from "../parts";

/** 复制、删除，以及自定义主题的各项；两处共用一份状态，因此一并给出 */
export function useThemeSlots() {
  const { app: { appearance } } = useSettings(), custom = appearance.themes.some((theme) => theme.id === appearance.theme);
  const [editor, setEditor] = useState<ThemeEditor | null>(null), [problem, setProblem] = useState(""), [removing, setRemoving] = useState(false), [side, setSide] = useState<Side>(() => (document.documentElement.dataset.theme === "dark" ? "dark" : "light")), turn = useRef(0);
  const settle = (work: Promise<ThemeEditor | null>) => { const own = ++turn.current; setProblem(""); work.then((next) => own === turn.current && setEditor(next), (error: unknown) => own === turn.current && setProblem(failure(error).message)); };
  // 他处（如手机）的更改同样重新取得；自己写回的已由返回值更新
  const stamp = JSON.stringify(appearance.themes.find((theme) => theme.id === appearance.theme));
  useEffect(() => { settle(custom ? call("theme_edit", { id: appearance.theme }) : Promise.resolve(null)); }, [appearance.theme, stamp]);
  const change = (change: ThemeChange) => editor && settle(call("theme_change", { id: editor.id, change }));
  const remove = () => { if (!editor) return; setProblem(""); call("theme_delete", { id: editor.id }).then(() => { turn.current++; setEditor(null); }, (error: unknown) => setProblem(failure(error).message)); };
  return {
    themeActions: (
      <Row note={problem && <Notice tone="error">{problem}</Notice>}>
        <span className="m-start"><Button onClick={() => settle(call("theme_duplicate"))}>{t("复制并自定义")}</Button></span>
        {editor && <Button danger onClick={() => setRemoving(true)}>{t("删除此主题")}</Button>}
        <Confirm open={removing} onClose={() => setRemoving(false)} title={t("删除此主题？")} action={tc("删除", "确认")} danger onConfirm={remove}>
          {t("将删除“{0}”，并改用默认主题。此操作无法撤销。", editor?.name ?? "")}
        </Confirm>
      </Row>
    ),
    themeEditor: editor && (
      <>
        <Row title={t("名称")}><Name value={editor.name} onChange={(name) => change({ kind: "name", name })} /></Row>
        <Row title={t("圆角")}><NumberField label={t("圆角")} value={editor.corner} min={0} max={28} step={1} unit={t("像素")} zero={t("直角")} onChange={(corner) => change({ kind: "corner", corner })} /></Row>
        <Row title={t("颜色")}><Segments label={t("明暗")} items={[{ value: "light", title: t("浅色") }, { value: "dark", title: t("深色") }]} value={side} onChange={setSide} /></Row>
        {editor[side].map((slot) => <Color key={`${side}/${slot.slot}`} slot={slot} onChange={(value) => change({ kind: "color", side, slot: slot.slot, value })} />)}
      </>
    ),
  };
}

function Name({ value, onChange }: { value: string; onChange: (name: string) => void }) {
  const field = useSettled(value, (text) => { if (text.trim()) onChange(text.trim()); });
  return <span className="m-field" onBlur={field.blur} onKeyDown={field.enter}><TextField label={t("名称")} value={field.value} onChange={field.change} /></span>;
}

const hex = /^#?(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i;
const full = (text: string) => { const body = text.trim().replace(/^#/, "").toLowerCase(); return `#${body.length < 5 ? [...body].map((c) => c + c).join("") : body}`; };

/** 色值与色板。色板不含透明度，取色时保留原有的；透明度在色值的末两位填写 */
function Color({ slot, onChange }: { slot: SlotValue; onChange: (value: string) => void }) {
  const [draft, setDraft] = useState<string | null>(null), timer = useRef<ReturnType<typeof setTimeout>>(undefined), own = useRef<HTMLInputElement>(null);
  const put = (text: string) => { setDraft(null); if (hex.test(text.trim()) && full(text) !== slot.value.toLowerCase()) onChange(full(text)); };
  // 取色器拖动时连续给出颜色，停下片刻才写回
  const drag = (value: string) => { setDraft(value + slot.value.slice(7)); clearTimeout(timer.current); timer.current = setTimeout(() => put(value + slot.value.slice(7)), 200); };
  useEffect(() => () => clearTimeout(timer.current), []);
  const shown = draft && hex.test(draft.trim()) ? full(draft) : slot.value;
  return (
    <Row title={slot.title} note={slot.warning && <Notice tone="warning">{slot.warning}</Notice>}>
      <span className="m-field m-hex" onBlur={() => draft !== null && put(draft)} onKeyDown={(event) => { if (event.key === "Enter" && draft !== null) put(draft); if (event.key === "Escape") setDraft(null); }}><TextField label={t("{0} 色值", slot.title)} value={draft ?? slot.value} onChange={setDraft} /></span>
      <span className="m-swatch" style={{ "--shown": shown } as React.CSSProperties}><input ref={own} type="color" aria-label={slot.title} value={shown.slice(0, 7)} onChange={(event) => drag(event.target.value)} /></span>
    </Row>
  );
}
