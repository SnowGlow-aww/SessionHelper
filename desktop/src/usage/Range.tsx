// 自定义起止时间：一个日历供两端共用，时刻另行填写；默认截至当前时间。
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { DayPicker, type DayPickerProps } from "react-day-picker";
import type { UsageRange } from "@/api";
import { language, t } from "@/i18n";
import { day as dayText, month as monthText } from "@/lib/format";
import { Glyph } from "@/main/glyphs";
import { Check, composing } from "@/main/parts";
import { Button, PrimaryButton } from "@/ui";

const two = (value: number) => String(value).padStart(2, "0");
export const clock = (at: number) => { const date = new Date(at); return `${two(date.getHours())}:${two(date.getMinutes())}`; };
/** 9:05、0905、9；认不出的为 null */
export function readClock(text: string): [number, number] | null {
  const found = /^\s*(\d{1,2})(?:[:：.\s]?(\d{2}))?\s*$/.exec(text), hours = Number(found?.[1]), minutes = Number(found?.[2] ?? 0);
  return found && hours < 24 && minutes < 60 ? [hours, minutes] : null;
}
const dayStart = (at: number) => new Date(at).setHours(0, 0, 0, 0);
const monthsOn = (at: number, months: number) => { const date = new Date(at), day = date.getDate(); date.setDate(1); date.setMonth(date.getMonth() + months); date.setDate(Math.min(day, new Date(date.getFullYear(), date.getMonth() + 1, 0).getDate())); return date.getTime(); };

/** 起点为正在显示的范围；“全部”没有起点，取三个月前 */
export function initial(range: UsageRange, shown: { start: number } | null, now: number): { from: number; to: number; live: boolean } {
  if (range.kind === "custom") return { from: range.from, to: range.to ?? now, live: range.to === null };
  return { from: range.kind === "all" || !shown ? dayStart(monthsOn(now, -3)) : shown.start, to: now, live: true };
}

export function RangeForm({ range, start, onApply, onClose }: { range: UsageRange; start: number | null; onApply: (range: UsageRange) => void; onClose: () => void }) {
  const [now] = useState(Date.now), [value, setValue] = useState(() => initial(range, start === null ? null : { start }, now)), [side, setSide] = useState<"from" | "to">("from"), [month, setMonth] = useState(value.from);
  const { from, to, live } = value, end = live ? now : to, wrong = from >= end, last = dayStart(now), chosen = dayStart(value[side]), [asked, ask] = useState(0);
  // 结束不晚于现在；开始晚于结束的另行提示
  const put = (name: "from" | "to", at: number) => setValue({ ...value, [name]: name === "to" ? Math.min(at, now) : at });
  const pick = (day: number) => { const time = new Date(value[side]), date = new Date(day); date.setHours(time.getHours(), time.getMinutes(), side === "to" ? 59 : 0, 0); put(side, date.getTime()); setMonth(day); };
  const apply = () => { if (!wrong) { onApply({ kind: "custom", from, to: live ? null : to }); onClose(); } };
  // 回车时正在填写的时刻先写入，再执行
  useEffect(() => { if (asked) apply(); }, [asked]);
  // 窗口较矮时日历可以滚动：下方还有内容的在边缘渐隐，本月中选中的一天总在可见处
  const calendar = useRef<HTMLDivElement>(null), fade = () => { const box = calendar.current; if (box) box.toggleAttribute("data-more", box.scrollTop + box.clientHeight < box.scrollHeight - 1); };
  useLayoutEffect(() => {
    const picked = calendar.current?.querySelector(".u-chosen:not(.u-out)");
    if (picked) picked.scrollIntoView({ block: "nearest" }); else calendar.current?.scrollTo?.(0, 0);
    fade();
    if (typeof ResizeObserver === "undefined" || !calendar.current) return;
    const observer = new ResizeObserver(fade);
    observer.observe(calendar.current);
    return () => observer.disconnect();
  }, [month, side]);
  const field = (name: "from" | "to", title: string) => {
    const off = name === "to" && live, at = off ? now : value[name];
    return (
      <div className="u-end" role="group" aria-label={title} data-off={off || undefined}>
        <span>{title}</span>
        <button type="button" aria-pressed={side === name && !off} disabled={off} onClick={() => { setSide(name); setMonth(at); }}>{new Date(at).getFullYear() === new Date(now).getFullYear() ? dayText(at) : t("{0} 年 {1}", new Date(at).getFullYear(), dayText(at))}</button>
        <Clock key={off ? "now" : "own"} label={t("{0}时刻", title)} at={at} disabled={off} onChange={(hours, minutes) => { const date = new Date(at); date.setHours(hours, minutes, name === "to" ? 59 : 0, 0); put(name, date.getTime()); }} />
      </div>
    );
  };
  return (
    <div className="u-range" onKeyDown={(event) => { if (event.key === "Enter" && !composing(event) && !(event.target as HTMLElement).closest("button")) { event.preventDefault(); ask(asked + 1); } }}>
      {field("from", t("开始"))}
      {field("to", t("结束"))}
      <div className="u-calendar" ref={calendar} onScroll={fade} role="group" aria-label={side === "from" ? t("开始") : t("结束")}>
        <DayPicker {...looks()} mode="single" required month={new Date(month)} onMonthChange={(date) => setMonth(date.getTime())} endMonth={new Date(now)} today={new Date(now)} disabled={{ after: new Date(last) }}
          selected={new Date(chosen)} onSelect={(date) => pick(date.getTime())} modifiers={{ within: wrong ? [] : { from: new Date(dayStart(from)), to: new Date(dayStart(end)) }, first: new Date(dayStart(from)), last: new Date(dayStart(end)) }} />
      </div>
      <div className="u-live"><Check checked={live} onChange={(on) => { setValue({ ...value, live: on }); setSide(on ? "from" : "to"); setMonth(on ? from : to); }}>{t("截至当前时间")}</Check></div>
      {wrong && <p role="alert">{t("结束时间须晚于开始时间")}</p>}
      <div className="u-actions"><Button onClick={onClose}>{t("取消")}</Button><PrimaryButton disabled={wrong} onClick={apply}>{t("确定")}</PrimaryButton></div>
    </div>
  );
}

/** 日历的文字与样式。各日期的读法、键盘操作与换月由组件负责；首日中文为周一、英文为周日 */
const looks = (): Partial<DayPickerProps> => {
  const english = language() === "en", names = english ? ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"] : ["日", "一", "二", "三", "四", "五", "六"], title = (date: Date) => t("{0} 年 {1} 月", date.getFullYear(), monthText(date.getMonth() + 1)); // 不译
  return {
    weekStartsOn: english ? 0 : 1, showOutsideDays: true, navLayout: "around",
    formatters: { formatCaption: title, formatWeekdayName: (date) => names[date.getDay()]! },
    labels: { labelDayButton: (date) => dayText(date.getTime()), labelGrid: title, labelPrevious: () => t("上个月"), labelNext: () => t("下个月"), labelWeekday: (date) => names[date.getDay()]! },
    classNames: { month: "u-month", month_caption: "u-caption", button_previous: "ui-quiet", button_next: "ui-quiet", month_grid: "u-days", day_button: "u-day", outside: "u-out", selected: "u-chosen", today: "u-today", disabled: "u-off" },
    modifiersClassNames: { within: "u-within", first: "u-first", last: "u-last" },
    components: { Chevron: ({ orientation }) => <Glyph name={orientation === "left" ? "left" : "right"} /> },
  };
};

function Clock({ label, at, disabled, onChange }: { label: string; at: number; disabled: boolean; onChange: (hours: number, minutes: number) => void }) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => { const found = draft === null ? null : readClock(draft); setDraft(null); if (found) onChange(...found); };
  return <input className="u-clock" inputMode="numeric" aria-label={label} value={draft ?? clock(at)} disabled={disabled} onFocus={(event) => event.target.select()} onChange={(event) => setDraft(event.target.value)} onBlur={commit} onKeyDown={(event) => { if (event.key === "Enter") commit(); }} />;
}
