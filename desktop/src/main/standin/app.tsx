// 替身，见 vite.config.ts。设置清单的绘制与主题的样式变量，外观按 macOS 版关闭玻璃时的样子。
import { Fragment, useEffect, useState, type ReactNode } from "react";
import { call, failure, listen, type Form, type FormItem, type FormSlot, type FormValue, type ThemeState } from "@/api";
import { compare, t, tc } from "@/i18n";
import { useIcons, useSettings } from "../../app/store";
import { Button, Card, Chip, HelpTip, NumberField, QuietButton, Segments, Select, Switch, TextField } from "./ui";

export * from "../../app/store";

function paint(theme: ThemeState) {
  const root = document.documentElement, dark = theme.mode === "dark" || (theme.mode === "system" && matchMedia("(prefers-color-scheme: dark)").matches), { body, note, figure } = theme.fonts;
  root.dataset.theme = dark ? "dark" : "light";
  const set = (name: string, value: string) => root.style.setProperty(`--${name}`, value);
  for (const [name, color] of Object.entries(dark ? theme.dark : theme.light)) set(name, color);
  (dark ? theme.series.dark : theme.series.light).forEach((color, index) => set(`series-${index}`, color));
  set("corner", `${theme.corner}px`); set("card", "var(--corner)"); set("inner", "calc(var(--corner) * .55)"); set("pill", theme.corner >= 10 ? "999px" : `${theme.corner * 0.7}px`);
  set("scale", String(body / 13)); set("body", `${body}px`); set("note", `${note}px`); set("figure", `${figure}px`);
  for (let n = 8; n <= 20; n++) set(`f${n}`, `${n <= 11 ? note + n - 11 : n < 13 ? Math.max(note, body - 1) : body + n - 13}px`);
}
void listen("state/theme", paint).then(() => call("theme_get")).then(paint);
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => void call("theme_get").then(paint));

export function FormView({ section, slots = {}, tail }: { section: string; slots?: Partial<Record<FormSlot, ReactNode>>; tail?: ReactNode }) {
  const { revision } = useSettings(), [form, setForm] = useState<Form | null>(null), [problem, setProblem] = useState("");
  useEffect(() => { let live = true; call("settings_form", { section }).then((next) => live && setForm(next), (error: unknown) => live && setProblem(failure(error).message)); return () => { live = false; }; }, [section, revision]);
  const change = (item: FormItem) => (value: FormValue) => { setProblem(""); call("settings_change", { path: item.path, value }).catch((error: unknown) => setProblem(failure(error).message)); };
  // 没有内容的专用部件不占位置；一组之内都没有内容时整组略去
  const groups = (form?.sections[0]?.groups ?? []).map((group) => ({ ...group, items: group.items.filter((item) => item.kind !== "slot" || slots[item.slot]) })).filter((group) => group.items.length);
  return (
    <div className="s-form">
      {problem && <p role="alert">{problem}</p>}
      {groups.map((group, index) => (
        <section key={index}>
          {group.title && <h2>{group.title}{group.note && <HelpTip title={group.title}>{group.note}</HelpTip>}</h2>}
          <Card>{group.items.map((item, row) => item.kind === "slot" ? <Fragment key={item.slot}>{slots[item.slot]}</Fragment> : <Row key={item.path || row} item={item} change={change(item)} />)}</Card>
          {!group.title && group.note && <p className="s-note">{group.note}</p>}
        </section>
      ))}
      {tail}
    </div>
  );
}

function Row({ item, change }: { item: FormItem; change: (value: FormValue) => void }) {
  const common = { label: item.title, disabled: !item.enabled }, icons = useIcons();
  const title = <span className="s-title">{item.title}{item.note && <HelpTip title={item.title}>{item.note}</HelpTip>}</span>;
  if (item.kind === "theme") return (
    <div className="s-row s-themes" role="radiogroup" aria-label={item.title}>{item.options.map((option) => (
      <button key={option.value} type="button" role="radio" aria-checked={option.value === item.value} onClick={() => change(option.value)}>
        <span className="s-swatch">{[option.light, option.dark].map((side, index) => <i key={index} style={{ background: side.ground }}><b style={{ background: side.surface }}><u style={{ background: side.text }} /><u style={{ background: side.secondary }} /><u style={{ background: side.accent }} /></b></i>)}</span>{option.title}
      </button>))}</div>);
  if (item.kind === "names") return <div className="s-row s-names">{title}<textarea aria-label={item.title} rows={2} defaultValue={(item.value as string[]).join("\n")} onBlur={(event) => change(event.target.value.split("\n").filter(Boolean))} /></div>;
  if (item.kind === "order" && item.path !== "usage.todayItems") {
    const chosen = item.value as string[], rest = item.options.filter((option) => !chosen.includes(option.value)).sort((a, b) => compare(a.title, b.title)), name = (value: string) => item.options.find((option) => option.value === value)?.title ?? value;
    const swap = (at: number, to: number) => { const next = [...chosen]; [next[at], next[to]] = [next[to]!, next[at]!]; change(next); };
    return <>{chosen.map((value, at) => <div key={value} className="s-row"><span className="s-title">{name(value)}</span><span className="s-end"><QuietButton label={t("上移")} disabled={!at} onClick={() => swap(at, at - 1)}>⌃</QuietButton><QuietButton label={t("下移")} disabled={at === chosen.length - 1} onClick={() => swap(at, at + 1)}>⌄</QuietButton><Switch label={name(value)} checked disabled={chosen.length <= item.minimum} onChange={() => change(chosen.filter((other) => other !== value))} /></span></div>)}
      {rest.map((option) => <div key={option.value} className="s-row"><span>{option.title}</span><Switch label={option.title} checked={false} onChange={() => change([...chosen, option.value])} /></div>)}</>;
  }
  return (
    <div className="s-row" data-off={!item.enabled || undefined}>
      {item.kind === "icon" ? <span className="s-title"><img src={icons.find((icon) => icon.key === item.tool)?.src} width={22} height={22} alt="" data-look={item.look} />{item.title}</span> : title}
      {item.kind === "toggle" ? <Switch {...common} checked={item.value === true} onChange={change} />
        : item.kind === "number" ? <NumberField {...common} value={Number(item.value)} min={item.min} max={item.max} step={item.step} unit={item.unit} zero={item.zero} onChange={change} />
        : item.path === "appearance.mode" && item.kind === "choice" ? <Segments label={item.title} items={item.options} value={String(item.value)} onChange={change} />
        : item.kind === "choice" || item.kind === "icon" ? <Select {...common} width={150} value={String(item.value ?? "")} options={item.options} onChange={change} />
        : item.kind === "order" ? <span className="s-end">{item.options.map((option) => { const all = item.value as string[], on = all.includes(option.value); return <Chip key={option.value} checked={on} disabled={!on && all.length >= (item.maximum ?? 99)} onChange={() => change(on ? all.filter((value) => value !== option.value) : [...all, option.value])}>{option.title}</Chip>; })}</span>
        : item.kind === "folder" ? <span className="s-end"><span>{String(item.value || item.placeholder)}</span><Button onClick={() => void call("settings_choose", { path: item.path })}>{t("选择…")}</Button></span>
        : item.kind === "color" ? <span className="s-end"><TextField label={item.title} value={String(item.value ?? item.fallback)} onChange={change} /><input type="color" aria-label={item.title} value={String(item.value ?? item.fallback).slice(0, 7)} onChange={(event) => change(event.target.value)} /></span>
        : <span>{Array.isArray(item.value) ? item.value.join(t("、")) : String(item.value ?? tc("无", "值"))}</span>}
    </div>
  );
}
