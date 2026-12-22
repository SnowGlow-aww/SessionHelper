// 立即备份，与已有备份的恢复。
import { useEffect, useState } from "react";
import { call, type BackupItem } from "@/api";
import { useBackup, useSettings } from "@/app";
import { t } from "@/i18n";
import { dated, memory } from "@/lib/format";
import { Badge, Button } from "@/ui";
import { Confirm } from "../modal";
import { Notice, Row, Shown, useTask } from "../parts";

export function useBackupSlots() {
  const { backups } = useSettings().app;
  // 文件夹可能在应用之外改变
  useEffect(() => { void call("backup_refresh").catch(() => undefined); }, [backups.folder]);
  return { backupActions: <Actions />, backupItems: <Items /> };
}

function Actions() {
  const { backups } = useSettings().app, state = useBackup(), task = useTask(), reveal = useTask(), nothing = !backups.settings && !backups.usage && !backups.history;
  const note = !state.ready ? <Notice tone="warning">{t("请先选择备份的位置。")}</Notice> : nothing ? <Notice tone="warning">{t("请至少选择一项备份的内容。")}</Notice>
    : task.result ?? reveal.result ? <Shown result={task.result ?? reveal.result} /> : state.message && <Notice tone={state.failed ? "warning" : "done"}>{state.message}</Notice>;
  return (
    <Row note={note}>
      <span className="m-start"><Button busy={state.working || task.busy} disabled={!state.ready || nothing} onClick={() => void task.run(() => call("backup_create").then(() => null))}>{t("立即备份")}</Button></span>
      {state.last !== null && <span className="m-quiet m-cut">{t("上次备份：{0}", dated(state.last))}</span>}
      <Button disabled={!state.ready} onClick={() => void reveal.run(() => call("backup_reveal").then(() => null))}>{t("打开文件夹")}</Button>
    </Row>
  );
}

function Items() {
  const { items, unreadable, working, ready } = useBackup(), [chosen, setChosen] = useState<BackupItem | null>(null), [open, setOpen] = useState(false), task = useTask(), date = chosen ? dated(chosen.at) : "";
  return (
    <>
      {!items.length && <Row><span className="m-start m-quiet">{unreadable ? t("无法读取备份文件夹") : ready ? t("暂无备份") : t("尚未选择位置")}</span></Row>}
      {items.map((item) => (
        <Row key={item.id} title={<span className="m-number">{dated(item.at)}</span>}>
          <span className="m-start m-quiet m-tags">{item.machine && <Badge>{item.machine}</Badge>}{memory(item.size)}</span>
          <Button busy={task.busy && chosen?.id === item.id} disabled={working || task.busy} onClick={() => { setChosen(item); setOpen(true); }}>{t("恢复…")}</Button>
        </Row>
      ))}
      {task.result && <Row note={<Shown result={task.result} />} />}
      <Confirm open={open} onClose={() => setOpen(false)} title={t("恢复此备份？")} action={t("恢复并重新启动")} danger onConfirm={() => { if (chosen) void task.run(() => call("backup_restore", { id: chosen.id }).then(() => null), (reason) => t("恢复失败：{0}", reason)); }}>
        {chosen?.machine ? t("将以“{0}”于 {1} 的备份替换现有的设置、用量数据与干预记录，并重新启动 Sessions Helper。现有的数据与设置会保留在数据文件夹的“恢复前”文件夹中。", chosen.machine, date)
          : t("将以 {0} 的备份替换现有的设置、用量数据与干预记录，并重新启动 Sessions Helper。现有的数据与设置会保留在数据文件夹的“恢复前”文件夹中。", date)}
      </Confirm>
    </>
  );
}
