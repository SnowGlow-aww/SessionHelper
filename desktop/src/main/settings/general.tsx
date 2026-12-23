// 通用页：登录时打开、更新、设置文件、数据文件夹与关于。
import { useEffect, useState, useSyncExternalStore } from "react";
import { call, type ImportResult, type LoginItemState, type Outcome } from "@/api";
import { useApp } from "@/app";
import { t } from "@/i18n";
import { Button, Switch } from "@/ui";
import { Confirm } from "../modal";
import { done, Notice, problem, Row, Shown, useTask, warning, type Result } from "../parts";
import { Updates } from "./updates";

/** 导出、导入与恢复默认之后的说明，离开该页即清除。语言随之改变时整个界面重建，因此记在组件之外；写成函数，按新的语言显示 */
let said: (() => Result) | null = null, leaving: ReturnType<typeof setTimeout> | undefined;
const watchers = new Set<() => void>();
const say = (next: typeof said) => { said = next; watchers.forEach((notify) => notify()); };
const useSaid = () => useSyncExternalStore((notify) => { watchers.add(notify); return () => void watchers.delete(notify); }, () => said);

export function useGeneralSlots() {
  // 重建时先卸下、随即再装上，因此稍后仍未装上才算离开
  useEffect(() => { clearTimeout(leaving); return () => { leaving = setTimeout(() => say(null)); }; }, []);
  return { loginItem: <><Login /><Quit /></>, updates: <Updates />, settingsFile: <File />, dataFolder: <Folder />, about: <About /> };
}

function Login() {
  const [state, setState] = useState<LoginItemState | null>(null), task = useTask();
  useEffect(() => { let live = true; call("login_item_get").then((next) => live && setState(next), () => live && setState({ enabled: false, message: null })); return () => { live = false; }; }, []);
  return (
    <Row title={t("登录时打开")} note={state?.message ? <Notice tone="warning">{state.message}</Notice> : task.result && <Shown result={task.result} />}>
      <Switch label={t("登录时打开")} checked={state?.enabled ?? false} disabled={!state || task.busy} onChange={(enabled) => void task.run(async () => setState(await call("login_item_set", { enabled })))} />
    </Row>
  );
}

/** 没有托盘时别处都不能退出：关闭窗口只是最小化，面板也无从打开 */
function Quit() {
  if (useApp().abilities.tray !== "none") return null;
  return <Row title={t("退出 Sessions Helper")} help={t("桌面没有显示托盘图标，关闭窗口时只是最小化。")}><Button onClick={() => void call("app_quit")}>{t("退出")}</Button></Row>;
}

function File() {
  const notice = useSaid(), [resetting, setResetting] = useState(false), out = useTask(), bring = useTask(), reset = useTask();
  const told = (outcome: Outcome, next: () => Result) => { if (outcome === "done") say(next); };
  const taken = ({ outcome, notes }: ImportResult) => told(outcome, () => (notes.length ? warning([t("已导入"), ...notes].join("\n")) : done(t("已导入"))));
  const act = (task: typeof out, work: () => Promise<unknown>, failed: (reason: string) => string) => void task.run(async () => { say(null); await work(); }, (reason) => { const text = failed(reason); say(() => problem(text)); return text; });
  return (
    <Row note={notice && <Shown result={notice()} />}>
      <Button busy={out.busy} onClick={() => act(out, async () => told(await call("settings_export"), () => done(t("已导出"))), (reason) => t("导出失败：{0}", reason))}>{t("导出…")}</Button>
      <span className="m-start"><Button busy={bring.busy} onClick={() => act(bring, async () => taken(await call("settings_import")), (reason) => reason)}>{t("导入…")}</Button></span>
      <Button busy={reset.busy} onClick={() => setResetting(true)}>{t("恢复默认设置…")}</Button>
      <Confirm open={resetting} onClose={() => setResetting(false)} title={t("恢复默认设置？")} action={t("恢复默认")} danger onConfirm={() => act(reset, async () => { await call("settings_reset"); say(() => done(t("已恢复默认设置"))); }, (reason) => reason)}>
        {t("本应用与用量统计的设置将恢复为初始值，请求明细的保留天数除外。用量数据、定价与备份不受影响。")}
      </Confirm>
    </Row>
  );
}

function Folder() {
  const task = useTask();
  return <Row title={t("数据文件夹")} note={task.result && <Shown result={task.result} />}><Button onClick={() => void task.run(() => call("data_folder_open").then(() => null))}>{t("打开")}</Button></Row>;
}

function About() {
  const { version } = useApp();
  return (
    <>
      <Row title={t("版本")}><span className="m-text">{version}</span></Row>
      <Row title={t("许可")}><span className="m-text">{t("Apache License 2.0。用量统计移植自 cc-switch（MIT）")}</span></Row>
      <Row title={t("源代码")}><Button onClick={() => void call("link_open", { target: "repository" })}>{t("在浏览器中打开")}</Button></Row>
    </>
  );
}
