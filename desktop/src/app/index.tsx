// 状态与设置清单的绘制，见 DESIGN.md 第 2.4、2.5、6.4 节。
import { Fragment, lazy, Suspense, useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { call, failure, type Form, type FormItem, type FormSlot, type FormValue } from "@/api";
import { t } from "@/i18n";
import { Button, Chip, ColorField, controlWidth, DecimalField, Group, Icon, Loading, NamesField, Notice, NumberField, QuietButton, Row, Segments, Select, Switch, TextField, TimeField, ToolIcon, useSettled } from "@/ui";
import { useSettings } from "./store";

export * from "./store";
export { useSide } from "./theme";

// 拖拽的部件只有设置页用到，单独载入，面板不带上它
const OrderRows = lazy(() => import("./order").then((module) => ({ default: module.OrderRows })));

type Item<K extends FormItem["kind"]> = Extract<FormItem, { kind: K }>;

/**
 * 一节设置。section 为节的 id；slots 为各专用部件，由使用者给出：其中的每一行用 Row，与清单中的各行同在一张卡片之内；没有给出的不占位置。
 * lead 与 tail 为清单之外、排在其前与其后的内容，以 Group 写成。
 * 已改而尚未由清单送回的值（ahead）先行显示，取数之后才改的不因较早的清单送到而撤去；写入失败时撤回，各控件随 attempt 重建，回到原来的值
 */
export function FormView({ section, slots = {}, lead, tail }: { section: string; slots?: Partial<Record<FormSlot, ReactNode>>; lead?: ReactNode; tail?: ReactNode }) {
  // 失败的原因写在出错的那一项之下，读取清单失败的（没有 path）写在最前
  const { revision } = useSettings(), [form, setForm] = useState<Form | null>(null), [problem, setProblem] = useState<{ path?: string; text: string } | null>(null);
  const [ahead, setAhead] = useState<Record<string, { value: FormValue; turn: number }>>({}), [attempt, setAttempt] = useState(0), turn = useRef(0);
  useEffect(() => {
    const own = ++turn.current;
    call("settings_form", { section }).then((next) => { if (own === turn.current) { setForm(next); setAhead((old) => Object.fromEntries(Object.entries(old).filter(([, item]) => item.turn >= own))); } }, (error: unknown) => { if (own === turn.current) setProblem({ text: failure(error).message }); });
  }, [section, revision]);

  const change = useCallback((path: string, value: FormValue) => {
    setProblem(null);
    setAhead((old) => ({ ...old, [path]: { value, turn: turn.current } }));
    call("settings_change", { path, value }).catch((error: unknown) => {
      setProblem({ path, text: failure(error).message });
      setAhead(({ [path]: _, ...rest }) => rest);
      setAttempt((old) => old + 1);
    });
  }, []);
  const choose = useCallback((path: string) => { setProblem(null); call("settings_choose", { path }).catch((error: unknown) => setProblem({ path, text: failure(error).message })); }, []);

  if (!form && !problem) return <Loading />;
  return (
    <div className="ui-form">
      {problem && !problem.path && <Notice tone="error">{problem.text}</Notice>}
      {lead}
      {form?.sections[0]?.groups.map((group, index) => {
        const items = group.items.filter((item) => item.kind !== "slot" || slots[item.slot] != null);
        if (!items.length) return null;
        return (
          <Group key={index} title={group.title} note={group.note}>
            {items.map((item, row) => (item.kind === "slot" ? <Slot key={item.slot}>{slots[item.slot]}</Slot> : (
              <Fragment key={item.path || row}>
                <FormRow key={attempt} item={item.path in ahead ? { ...item, value: ahead[item.path]!.value } : item} change={(value) => change(item.path, value)} choose={() => choose(item.path)} />
                {problem?.path === item.path && <div className="ui-problem"><Notice tone="error">{problem.text}</Notice></div>}
              </Fragment>
            )))}
          </Group>
        );
      })}
      {tail}
    </div>
  );
}

/** 专用部件不另加容器，其中的各行直接成为卡片的行 */
const Slot = ({ children }: { children: ReactNode }) => <>{children}</>;

interface Use<K extends FormItem["kind"]> { item: Item<K>; change: (value: FormValue) => void; choose: () => void }

function FormRow({ item, change, choose }: Use<FormItem["kind"]>) {
  const common = { label: item.title, disabled: !item.enabled }, width = controlWidth();
  const row = (control: ReactNode, wide?: boolean) => <Row title={item.title} note={item.note} pinned={item.pinned} disabled={!item.enabled} wide={wide}>{control}</Row>;
  switch (item.kind) {
    case "toggle": return row(<Switch {...common} checked={item.value === true} onChange={change} />);
    case "number": return row(<NumberField {...common} value={Number(item.value)} min={item.min} max={item.max} step={item.step} unit={item.unit} zero={item.zero} onChange={change} />);
    case "rate": return row(<DecimalField {...common} value={Number(item.value)} unit={item.unit} onChange={change} />);
    case "time": return row(<TimeField {...common} value={Number(item.value)} onChange={change} />);
    case "names": return row(<NamesField {...common} value={Array.isArray(item.value) ? item.value : []} onChange={change} />, true);
    case "choice":
      if (item.path === "appearance.mode") return row(<Segments label={item.title} items={item.options.map((option) => ({ value: option.value, title: option.title }))} value={String(item.value)} onChange={change} />);
      return row(item.path.endsWith("Sound")
        ? <span className="ui-pair"><Listen sound={String(item.value)} /><Select {...common} width={width} value={String(item.value)} options={item.options} onChange={change} /></span>
        : <Select {...common} width={width} value={String(item.value)} options={item.options} onChange={change} />);
    case "order": return item.maximum === undefined ? <Suspense><OrderRows item={item} change={change} /></Suspense> : row(<Chosen item={item} change={change} />);
    case "color": return row(<>{item.value !== null && <Button disabled={!item.enabled} onClick={() => change(null)}>{t("使用主题自带的颜色")}</Button>}<ColorField {...common} value={typeof item.value === "string" ? item.value : item.fallback} onChange={change} /></>);
    case "theme": return <Themes item={item} change={change} />;
    case "icon": return (
      <Row title={item.title} icon={<ToolIcon app={item.tool} size={22} />} note={item.note} pinned={item.pinned} disabled={!item.enabled}>
        {item.value === "custom" && <Button disabled={!item.enabled} onClick={choose}>{t("更换…")}</Button>}
        {/* 自选图片须先在对话框中选取，取消时保持原样 */}
        <Select {...common} width={width} value={String(item.value)} options={item.options} onChange={(value) => (value === "custom" ? choose() : change(value))} />
      </Row>
    );
    case "folder": return <Folder item={item} change={change} choose={choose} />;
    case "slot": return null;
    // 较新的 Rust 端可能给出这里还不认识的种类：只显示其值
    default: { const { title, value } = item as FormItem; return <Row title={title}><span className="ui-warns">{Array.isArray(value) ? value.join(t("、")) : String(value ?? "—")}</span></Row>; }
  }
}

/** 只能选少数几项的，写成一排标签；次序依清单 */
function Chosen({ item, change }: { item: Item<"order">; change: (value: FormValue) => void }) {
  const chosen = Array.isArray(item.value) ? item.value : [], order = item.options.map((option) => option.value);
  return item.options.map(({ value, title }) => {
    const on = chosen.includes(value);
    return <Chip key={value} checked={on} disabled={!item.enabled || (on ? chosen.length <= item.minimum : chosen.length >= (item.maximum ?? Infinity))} onChange={(next) => change(order.filter((other) => (other === value ? next : chosen.includes(other))))}>{title}</Chip>;
  });
}

/** 试听。系统默认与无声没有可播放的声音 */
const Listen = ({ sound }: { sound: string }) => <QuietButton label={t("试听")} disabled={sound === "" || sound === "default"} onClick={() => void call("sound_play", { name: sound }).catch(() => undefined)}><Icon name="play" /></QuietButton>;

function Folder({ item, change, choose }: Use<"folder">) {
  const field = useSettled(String(item.value ?? ""), (text) => change(text.trim()));
  return (
    <Row title={item.title} note={item.note} pinned={item.pinned} disabled={!item.enabled}>
      <TextField label={item.title} width={210} disabled={!item.enabled} prompt={item.placeholder || t("尚未选择")} value={field.value} onChange={field.onChange} onBlur={field.onBlur} />
      <Button disabled={!item.enabled} onClick={choose}>{t("选择…")}</Button>
    </Row>
  );
}

function Themes({ item, change }: { item: Item<"theme">; change: (value: FormValue) => void }) {
  const chosen = String(item.value), all = useRef<HTMLDivElement>(null);
  return (
    <div className="ui-row"><div className="ui-themes" role="radiogroup" aria-label={item.title} ref={all} onKeyDown={(event) => {
      const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
      if (!by) return;
      event.preventDefault();
      const next = (item.options.findIndex((option) => option.value === chosen) + by + item.options.length) % item.options.length;
      change(item.options[next]!.value);
      all.current?.querySelectorAll<HTMLElement>("[role=radio]")[next]?.focus();
    }}>
      {item.options.map((theme) => (
        <button key={theme.value} type="button" role="radio" className="ui-theme" aria-checked={theme.value === chosen} tabIndex={theme.value === chosen ? 0 : -1} disabled={!item.enabled} onClick={() => { if (theme.value !== chosen) change(theme.value); }}>
          <span className="ui-theme-art">{([theme.light, theme.dark] as const).map((colors, side) => (
            <span key={side} className="ui-theme-half" style={{ background: colors.ground }}>
              <i style={{ background: `color-mix(in srgb, ${colors.accent} 34%, ${colors.surface})` }} />
              <div style={{ background: colors.surface }}><b style={{ width: 30, background: colors.text }} /><b style={{ width: 20, background: colors.secondary }} /><b style={{ width: 36, height: 4, background: colors.accent }} /></div>
            </span>
          ))}</span>
          <span>{theme.title}</span>
        </button>
      ))}
    </div></div>
  );
}
