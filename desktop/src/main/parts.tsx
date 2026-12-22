// 主窗口各页共用的部件：一行设置、一节、操作结果、时间。尺寸与设置清单（FormView）的各行相同。
import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { failure } from "@/api";
import { useNow } from "@/app";
import { t } from "@/i18n";
import { ago } from "@/lib/format";
import { Card, HelpTip } from "@/ui";
import { Glyph } from "./glyphs";

/** 部件在 6.4 之外另有的属性（如对话框的宽度），以此传入；部件不认识时即略去 */
export const more = (props: Record<string, unknown>) => props as object;

/** 左为名称，右为控件。help 收进问号；note 写在其下，用于必须让人看到的后果与状态 */
export const Row = ({ title, help, note, icon, children }: { title?: ReactNode; help?: ReactNode; note?: ReactNode; icon?: ReactNode; children?: ReactNode }) => (
  <div className="m-row">
    <div className="m-line">
      {icon}
      {title !== undefined && <div className="m-title">{title}{help && <HelpTip title={typeof title === "string" ? title : undefined}>{help}</HelpTip>}</div>}
      {children && <div className="m-end">{children}</div>}
    </div>
    {note && <div className="m-notes">{note}</div>}
  </div>
);

/** 设置清单之外的一节 */
export const Section = ({ title, children }: { title?: string; children: ReactNode }) => (
  <section className="m-section">{title && <h2>{title}</h2>}<Card>{children}</Card></section>
);

/** 勾选框，用于对话框与浮层之中。玻璃的开关放在玻璃的浮层里时，两者会不断相互重新取图 */
export const Check = ({ checked, onChange, disabled, children }: { checked: boolean; onChange: (checked: boolean) => void; disabled?: boolean; children: ReactNode }) => (
  <label className="m-check"><input type="checkbox" checked={checked} disabled={disabled} onChange={(event) => onChange(event.target.checked)} /><span>{children}</span></label>
);

export type Tone = "done" | "warning" | "error";
export interface Result { tone: Tone; text: string }
export const done = (text: string): Result => ({ tone: "done", text });
export const warning = (text: string): Result => ({ tone: "warning", text });
export const problem = (text: string): Result => ({ tone: "error", text });

/** 操作结果或须留意的情形，显示在对应的设置旁边 */
export const Notice = ({ tone, children }: { tone: Tone; children: ReactNode }) => (
  <div className="m-notice" data-tone={tone} role={tone === "error" ? "alert" : "status"}><Glyph name={tone} /><span>{children}</span></div>
);
export const Shown = ({ result }: { result: Result | null }) => result && <Notice tone={result.tone}>{result.text}</Notice>;

/** 刚刚、3 分钟前。单独成件：每秒更新的只有这几个字 */
export const Ago = ({ at, missing }: { at: number | null; missing: string }) => { const now = useNow(); return <>{at === null ? missing : ago(at, now)}</>; };

export const Reading = ({ children }: { children?: ReactNode }) => <div className="m-reading" role="status"><i className="m-spin" />{children ?? t("正在读取…")}</div>;

/** 进行中的操作：其间不可再次执行，结果或失败的原因写在旁边；离开页面后仍会执行完，结果不再显示 */
export function useTask(): { busy: boolean; result: Result | null; run: (work: () => Promise<Result | null | void>, failed?: (reason: string) => string) => Promise<boolean>; clear: () => void } {
  const [busy, setBusy] = useState(false), [result, setResult] = useState<Result | null>(null), live = useRef(true), going = useRef(false);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);
  return {
    busy, result, clear: () => setResult(null),
    run: async (work, failed = (reason) => reason) => {
      if (going.current) return false;
      going.current = true; setBusy(true); setResult(null);
      let next: Result | null = null, succeeded = true;
      try { next = (await work()) ?? null; } catch (error) { next = problem(failed(failure(error).message)); succeeded = false; }
      going.current = false;
      if (live.current) { setBusy(false); setResult(next); }
      return succeeded;
    },
  };
}

/** 停止输入一秒、移开焦点或离开页面后才提交。逐字提交会使列表在输入途中不断变动。current 为已提交的值 */
export function useSettled(current: string, commit: (text: string) => void) {
  const [draft, setDraft] = useState<string | null>(null), latest = useRef({ draft, commit });
  latest.current = { draft, commit };
  const settle = () => { const { draft, commit } = latest.current; if (draft === null) return; latest.current.draft = null; setDraft(null); if (draft !== current) commit(draft); };
  useEffect(() => { if (draft === null) return; const timer = setTimeout(settle, 1000); return () => clearTimeout(timer); }, [draft]);
  useEffect(() => () => { const { draft, commit } = latest.current; if (draft !== null) commit(draft); }, []);
  return { value: draft ?? current, change: setDraft, blur: settle, enter: (event: KeyboardEvent) => { if (event.key === "Enter" && !composing(event)) settle(); }, drop: () => setDraft(null) };
}

/** 正在以输入法组字，此时的回车与 Esc 属于输入法 */
export const composing = (event: KeyboardEvent) => event.nativeEvent.isComposing || event.keyCode === 229;
