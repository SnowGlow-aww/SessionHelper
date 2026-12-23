// 通知是否获准，与试发。用户在系统设置中更改后回到窗口时重新查询。
import { useEffect, useState } from "react";
import { call, type NotifyState } from "@/api";
import { t } from "@/i18n";
import { Button } from "@/ui";
import { done, Notice, Row, Shown, useTask } from "../parts";

export function useNotifySlot(page: "alerts" | "watch") {
  const [state, setState] = useState<NotifyState | null>(null);
  useEffect(() => {
    let live = true;
    const read = () => { call("notify_get").then((next) => live && setState(next), () => undefined); };
    read();
    window.addEventListener("focus", read);
    return () => { live = false; window.removeEventListener("focus", read); };
  }, []);
  if (!state || (page === "watch" && state.permission !== "denied")) return { notifyStatus: null };
  return { notifyStatus: state.permission === "denied" ? <Denied page={page} canOpen={state.canOpenSettings} /> : <Test /> };
}

function Denied({ page, canOpen }: { page: "alerts" | "watch"; canOpen: boolean }) {
  const task = useTask();
  return (
    <Row note={page === "watch" || task.result ? <>{page === "watch" && t("自动干预仍会进行，但不会通知；托盘图标会标明已暂停的进程。")}<Shown result={task.result} /></> : undefined} title={<Notice tone="warning">{t("系统未允许 Sessions Helper 发送通知")}</Notice>}>
      {canOpen && <Button busy={task.busy} onClick={() => void task.run(() => call("notify_settings").then(() => null))}>{t("打开系统设置")}</Button>}
    </Row>
  );
}

function Test() {
  const task = useTask();
  return <Row title={t("通知")} note={task.result && <Shown result={task.result} />}><Button busy={task.busy} onClick={() => void task.run(() => call("notify_test").then(() => done(t("已发出一条测试通知。没有看到时，请检查系统的通知设置与免打扰。"))))}>{t("发送测试通知")}</Button></Row>;
}
