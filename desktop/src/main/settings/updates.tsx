// 更新：检查的结果与安装，以及可用版本或现有版本的更新内容。自动更新的方式在清单中选取。
import { useState } from "react";
import { call, type UpdateState } from "@/api";
import { useSettings, useUpdates } from "@/app";
import { t } from "@/i18n";
import { dated } from "@/lib/format";
import { Button, PrimaryButton } from "@/ui";
import { Confirm } from "../modal";
import { Notice, Row, Shown, useTask } from "../parts";

function status({ phase, progress, available, last }: UpdateState): string {
  switch (phase) {
    case "checking": return t("正在检查…");
    case "downloading": return t("正在下载…") + ` ${progress}%`;
    case "installing": return t("正在安装…");
    case "idle": return available ? t("{0} 可用", available.version) : last === null ? t("尚未检查更新") : t("已是最新版本");
  }
}

/** 不能自动安装的原因 */
function obstacle(way: UpdateState["way"]): string | null {
  switch (way) {
    case "quiet": return null;
    case "asks": return t("安装时系统会请求管理员权限，因此只提醒，不自动安装。");
    case "locked": return t("没有权限更改应用所在的文件夹，只提醒，不自动安装。");
    case "unknown": return t("无法得知应用的安装方式，只提醒，不自动安装。");
  }
}

export function Updates() {
  const state = useUpdates(), { app, language } = useSettings(), { mode } = app.updates, task = useTask(), [paused, setPaused] = useState(0);
  const { way, phase, last, problem, available } = state, idle = phase === "idle", manual = way === "locked" || way === "unknown";
  const notes = available ?? state.installed, changes = notes ? notes.changes[language] ?? notes.changes["zh-Hans"] ?? [] : [];
  // 开始安装后应用随即退出，因此不等待；有已暂停的进程时先确认
  const install = (force: boolean) => void task.run(async () => { setPaused(await call("updates_install", { force })); });
  const reason = mode === "install" ? obstacle(way) : null;
  return (
    <>
      <Row title={<span className="m-number">{status(state)}</span>} note={(last !== null || reason || available) && (
        <>
          {last !== null && <span>{t("上次检查：{0}", dated(last))}</span>}
          {reason ? <span>{reason}</span> : idle && available && mode === "install" && !problem && <span>{t("将在空闲时自动安装。")}</span>}
          {problem && idle && <Notice tone="warning">{t("未能更新：{0}", problem)}</Notice>}
          {task.result && <Shown result={task.result} />}
        </>
      )}>
        <Button busy={phase === "checking"} disabled={!idle} onClick={() => void task.run(() => call("updates_check").then(() => null))}>{t("检查更新")}</Button>
        {available && (manual || problem) && <Button onClick={() => void call("link_open", { target: "download" })}>{t("打开下载页")}</Button>}
        {available && !manual && <PrimaryButton disabled={!idle || task.busy} onClick={() => install(false)}>{t("立即更新")}</PrimaryButton>}
      </Row>
      {changes.length > 0 && <Row title={t("更新内容")} note={<ul className="m-changes">{changes.map((line, index) => <li key={index}>{line}</li>)}</ul>} />}
      <Confirm open={paused > 0} onClose={() => setPaused(0)} title={t("更新并恢复已暂停的进程？")} action={t("立即更新")} onConfirm={() => install(true)}>
        {t("更新须重新启动 Sessions Helper，由它暂停的进程将随之继续运行，之后重新开始监测。")}
      </Confirm>
    </>
  );
}
