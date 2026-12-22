// 状态与设置清单的绘制，见 DESIGN.md 第 2.4、2.5、6.4 节。FormView 现为朴素的实现，由“界面基础与面板”部分替换。
import { useEffect, useState, type ReactNode } from "react";
import { call, failure, type Form, type FormItem, type FormSlot, type FormValue } from "@/api";
import { t } from "@/i18n";
import { Card, NumberField, Select, Switch } from "@/ui";
import { useSettings } from "./store";

export * from "./store";

/** 桌面的一节设置。section 为节的 id；slots 为各专用部件，由使用者给出 */
export function FormView({ section, slots = {} }: { section: string; slots?: Partial<Record<FormSlot, ReactNode>> }) {
  const { revision } = useSettings(), [form, setForm] = useState<Form | null>(null), [problem, setProblem] = useState("");
  useEffect(() => { let live = true; call("settings_form", { section }).then((next) => live && setForm(next), (error: unknown) => live && setProblem(failure(error).message)); return () => { live = false; }; }, [section, revision]);
  const change = (item: FormItem) => (value: FormValue) => { setProblem(""); call("settings_change", { path: item.path, value }).catch((error: unknown) => setProblem(failure(error).message)); };
  return (
    <>
      {problem && <p role="alert">{problem}</p>}
      {form?.sections[0]?.groups.map((group, index) => (
        <section key={index}>
          {group.title && <h2>{group.title}</h2>}
          <Card>{group.items.map((item, row) => item.kind === "slot" ? <div key={item.slot}>{slots[item.slot] ?? null}</div> : <Row key={item.path || row} item={item} change={change(item)} />)}</Card>
          {group.note && <p>{group.note}</p>}
        </section>
      ))}
    </>
  );
}

function Row({ item, change }: { item: FormItem; change: (value: FormValue) => void }) {
  const common = { label: item.title, disabled: !item.enabled };
  return (
    <div style={{ display: "flex", justifyContent: "space-between", gap: 16, padding: "9px 16px" }}>
      <span>{item.title}</span>
      {item.kind === "toggle" ? <Switch {...common} checked={item.value === true} onChange={change} />
        : item.kind === "number" ? <NumberField {...common} value={Number(item.value)} min={item.min} max={item.max} step={item.step} unit={item.unit} zero={item.zero} onChange={change} />
        : item.kind === "choice" ? <Select {...common} value={String(item.value)} options={item.options} onChange={change} />
        : <span>{Array.isArray(item.value) ? item.value.join(t("、")) : String(item.value ?? "—")}</span>}
    </div>
  );
}
