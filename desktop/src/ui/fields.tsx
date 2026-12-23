// 可填写的各种框。数值与名称在停止输入、移开焦点或回车后才提交：逐字生效会使会话在输入途中时隐时现。
import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { TimeInput, TimeInputSegment } from "@ui-sdk/react/time-input";
import { Glass } from "@/glass";
import { language, t, unit as unitOf } from "@/i18n";
import { join, useFloating } from "./basics";
import { Icon } from "./icons";

// 连续增减时先在框中显示，停下后才提交；此间送来的旧值不采用
/** 可直接填写，也可逐级增减（按住箭头连续增减，或用上下键）；超出范围的取边界。zero 为 0 的说法，width 为默认字号下的宽度 */
export function NumberField({ label, value, min, max, step, unit, zero, onChange, disabled, width = controlWidth() }: { label: string; value: number; min: number; max: number; step: number; unit: string; zero?: string; onChange: (value: number) => void; disabled?: boolean; width?: number }) {
  const [draft, setDraft] = useState<string | null>(null), [shown, setShown] = useState(value);
  const pending = useRef<ReturnType<typeof setTimeout> | null>(null), latest = useRef(value), send = useRef(onChange);
  send.current = onChange;
  useEffect(() => { if (!pending.current) { latest.current = value; setShown(value); } }, [value]);
  const flush = () => { if (!pending.current) return; clearTimeout(pending.current); pending.current = null; send.current(latest.current); };
  useEffect(() => flush, []);

  const put = (next: number, wait: boolean) => {
    const to = Math.min(max, Math.max(min, Math.round(next)));
    if (to === latest.current) return;
    latest.current = to;
    setShown(to);
    if (pending.current) clearTimeout(pending.current);
    pending.current = setTimeout(flush, wait ? 260 : 0);
  };
  // 正在键入而尚未提交的数；不是数的为 null。增减由它算起
  const text = draft?.trim(), typed = text && Number.isFinite(Number(text)) ? Number(text) : null;
  const commit = () => { setDraft(null); if (typed !== null) put(typed, false); };
  const nudge = (by: number) => { setDraft(null); put((typed ?? latest.current) + by * step, true); };
  const keys = (event: KeyboardEvent) => {
    const by = { ArrowUp: 1, ArrowDown: -1, PageUp: 10, PageDown: -10 }[event.key];
    if (by) { event.preventDefault(); nudge(by); } else if (event.key === "Enter") commit(); else if (event.key === "Escape" && draft !== null) { event.stopPropagation(); setDraft(null); }
  };
  const word = shown === 0 && zero ? zero : unitOf(unit, shown);
  return (
    <span className="ui-field ui-number" data-disabled={disabled || undefined} style={{ width: `calc(${width}px * var(--scale))` }}>
      <input type="text" inputMode="numeric" role="spinbutton" aria-label={label} aria-valuenow={shown} aria-valuemin={min} aria-valuemax={max} aria-valuetext={shown === 0 && zero ? zero : `${shown} ${word}`.trim()} disabled={disabled}
        value={draft ?? String(shown)} onChange={(event) => setDraft(event.target.value)} onFocus={(event) => event.target.select()} onBlur={commit} onKeyDown={keys} />
      {word && <span className="ui-unit">{word}</span>}
      <span className="ui-steps"><Arrow up disabled={disabled || (typed ?? shown) >= max} press={() => nudge(1)} /><Arrow disabled={disabled || (typed ?? shown) <= min} press={() => nudge(-1)} /></span>
    </span>
  );
}

/** 按住时先停片刻，再连续增减。键盘在框中用上下键，因此不占一次 Tab */
function Arrow({ up, disabled, press }: { up?: boolean; disabled?: boolean; press: () => void }) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined), act = useRef(press);
  act.current = press;
  const stop = () => clearTimeout(timer.current);
  const again = () => { act.current(); timer.current = setTimeout(again, 70); };
  useEffect(() => stop, []);
  useEffect(() => { if (disabled) stop(); }, [disabled]);
  return <button type="button" tabIndex={-1} aria-hidden disabled={disabled} onPointerDown={(event) => { if (event.button) return; act.current(); timer.current = setTimeout(again, 380); }} onPointerUp={stop} onPointerLeave={stop} onPointerCancel={stop}><Icon name={up ? "collapse" : "expand"} /></button>;
}

/** 设置中各行右侧控件的宽度，使其左右对齐；英文较长 */
export const controlWidth = () => (language() === "en" ? 196 : 150);

/** 可带小数的数值，如汇率。commit 只在有效且有变化时调用 */
export function DecimalField({ label, value, unit, onChange, disabled, width = controlWidth() }: { label: string; value: number; unit: string; onChange: (value: number) => void; disabled?: boolean; width?: number }) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => { const text = draft?.trim(), next = Number(text); setDraft(null); if (text && Number.isFinite(next) && next > 0 && next !== value) onChange(next); };
  return (
    <span className="ui-field ui-number" data-disabled={disabled || undefined} style={{ width: `calc(${width}px * var(--scale))` }}>
      <input type="text" inputMode="decimal" aria-label={label} disabled={disabled} value={draft ?? String(Number(value.toPrecision(7)))} onChange={(event) => setDraft(event.target.value)} onFocus={(event) => event.target.select()} onBlur={commit} onKeyDown={(event) => { if (event.key === "Enter") commit(); }} />
      <span className="ui-unit">{unit}</span>
    </span>
  );
}

/** mono 用于标识与色值；width 为默认字号下的宽度，不写时占满余下的宽度；invalid 标出填写有误 */
export const TextField = ({ label, value, onChange, onBlur, onSubmit, prompt, disabled, width, mono, invalid }: { label: string; value: string; onChange: (value: string) => void; onBlur?: () => void; onSubmit?: () => void; prompt?: string; disabled?: boolean; width?: number; mono?: boolean; invalid?: boolean }) => (
  <span className={join("ui-field", mono && "ui-mono")} data-disabled={disabled || undefined} data-invalid={invalid || undefined} style={width ? { width: `calc(${width}px * var(--scale))`, flex: "none" } : undefined}>
    <input type="text" aria-label={label} aria-invalid={invalid || undefined} spellCheck={false} autoComplete="off" value={value} placeholder={prompt} disabled={disabled} onChange={(event) => onChange(event.target.value)} onBlur={onBlur} onKeyDown={(event) => { if (event.key === "Enter" && onSubmit) { event.preventDefault(); onSubmit(); } }} />
  </span>
);

/** 带放大镜与清除按钮；在顶栏中默认为玻璃 */
export function SearchField({ prompt, value, onChange, onSubmit, floating, width }: { prompt: string; value: string; onChange: (value: string) => void; onSubmit?: () => void; floating?: boolean; width?: number }) {
  const floats = useFloating(floating), input = useRef<HTMLInputElement>(null);
  return (
    <span className={join("ui-search", floats && "ui-float")} data-glass-host={floats ? "" : undefined} style={width ? { width: `calc(${width}px * var(--scale))`, flex: "0 1 auto" } : undefined}>
      {floats && <Glass still />}
      <Icon name="search" />
      <input ref={input} type="text" role="searchbox" aria-label={prompt} placeholder={prompt} spellCheck={false} autoComplete="off" value={value} onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => { if (event.key === "Enter") onSubmit?.(); else if (event.key === "Escape" && value) { event.stopPropagation(); onChange(""); } }} />
      {value && <button type="button" aria-label={t("清除")} title={t("清除")} onClick={() => { onChange(""); input.current?.focus(); }}><Icon name="clear" /></button>}
    </span>
  );
}

/** 自零点起的分钟数。以分段的数字框填写，不用浏览器自带的时间控件：各系统差别很大 */
export const TimeField = ({ label, value, onChange, disabled }: { label: string; value: number; onChange: (minutes: number) => void; disabled?: boolean }) => (
  <TimeInput className="ui-field ui-time" aria-label={label} locale={language() === "en" ? "en-US" : "zh-Hans-CN"} disabled={disabled} value={`${String(Math.floor(value / 60)).padStart(2, "0")}:${String(value % 60).padStart(2, "0")}`}
    onValueChange={(text) => { if (!text) return; const [hours = 0, minutes = 0] = text.split(":").map(Number); onChange(hours * 60 + minutes); }}>
    {(state) => state.segments.map((segment, index) => <TimeInputSegment key={index} segment={segment} />)}
  </TimeInput>
);

/** 停止输入一秒、移开焦点或离开页面时才提交的文字。返回框中应显示的文字与各处理函数 */
export function useSettled(value: string, commit: (text: string) => void): { value: string; onChange: (text: string) => void; onBlur: () => void } {
  const [draft, setDraft] = useState<string | null>(null), latest = useRef<string | null>(null), send = useRef(commit), known = useRef(value), timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  [send.current, known.current] = [commit, value];
  const settle = () => {
    clearTimeout(timer.current);
    const text = latest.current;
    latest.current = null;
    if (text !== null && text !== known.current) send.current(text);
  };
  // 提交之后，框中的文字保留到新的值送来，以免闪回旧值
  useEffect(() => { if (latest.current === null) setDraft(null); }, [value]);
  useEffect(() => settle, []);
  return {
    value: draft ?? value, onBlur: settle,
    onChange: (text) => { latest.current = text; setDraft(text); clearTimeout(timer.current); timer.current = setTimeout(settle, 1000); },
  };
}

/** 每行一个的名称 */
export function NamesField({ label, value, onChange, disabled }: { label: string; value: string[]; onChange: (names: string[]) => void; disabled?: boolean }) {
  const field = useSettled(value.join("\n"), (text) => onChange(text === "" ? [] : text.split("\n")));
  return <span className="ui-field ui-names" data-disabled={disabled || undefined}><textarea aria-label={label} spellCheck={false} disabled={disabled} rows={3} value={field.value} onChange={(event) => field.onChange(event.target.value)} onBlur={field.onBlur} /></span>;
}

const HEX = /^#?([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i;
/** 色板加十六进制输入。色板不能选透明度，因此原有的透明度保留 */
export function ColorField({ label, value, onChange, disabled }: { label: string; value: string; onChange: (color: string) => void; disabled?: boolean }) {
  const [draft, setDraft] = useState<string | null>(null), shown = draft ?? value, plain = `#${full(value).slice(1, 7)}`, valid = HEX.test(shown.trim());
  const commit = () => { const text = draft?.trim(); setDraft(null); if (text && HEX.test(text) && full(text) !== full(value)) onChange(full(text)); };
  // 色板拖动时会连续送出，停下后才写入
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  useEffect(() => setDraft(null), [value]);
  return (
    <span className="ui-color">
      <TextField mono label={t("{0} 色值", label)} width={96} value={shown} disabled={disabled} invalid={!valid} onChange={setDraft} onBlur={commit} onSubmit={commit} />
      <label className="ui-well" style={{ "--c": valid ? full(shown.trim()) : value } as React.CSSProperties} data-disabled={disabled || undefined}>
        <input type="color" aria-label={label} disabled={disabled} value={plain} onChange={(event) => { const next = event.target.value + full(value).slice(7); setDraft(next); clearTimeout(timer.current); timer.current = setTimeout(() => onChange(next), 200); }} />
      </label>
    </span>
  );
}

function full(color: string): string {
  const body = color.replace("#", "").toLowerCase();
  return `#${body.length === 3 ? [...body].map((digit) => digit + digit).join("") : body}`;
}

/** 名称在上、框在下的一项，用于对话框。error 为填写有误时的说明 */
export const Labeled = ({ title, error, children }: { title: string; error?: string | null; children: ReactNode }) =>
  <div className="ui-labeled"><span className="ui-labeled-title">{title}</span>{children}{error && <small className="ui-warns" role="alert">{error}</small>}</div>;
