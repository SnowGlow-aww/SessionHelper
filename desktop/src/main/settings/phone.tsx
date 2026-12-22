// 手机访问：地址与防火墙、已添加的手机，以及添加手机的步骤。
import { useEffect, useState } from "react";
import { call, type PhoneDevice } from "@/api";
import { useApp, usePhone, useSettings } from "@/app";
import { t } from "@/i18n";
import { dated } from "@/lib/format";
import { Button, HelpTip, TextField } from "@/ui";
import { AddPhone } from "../AddPhone";
import { Glyph } from "../glyphs";
import { Confirm } from "../modal";
import { Notice, Row, Shown, useSettled, useTask } from "../parts";

export function usePhoneSlots() {
  const state = usePhone(), enabled = useSettings().app.phone.enabled || state.status !== "off";
  return { phoneStatus: enabled || state.damaged || state.unsaved ? <Status enabled={enabled} /> : null, phoneDevices: enabled ? <Devices /> : null };
}

const copy = async (text: string) => { await navigator.clipboard.writeText(text); return null; };
/** 复制后短暂写明结果 */
function Copy({ text }: { text: string }) {
  const [copied, setCopied] = useState(false), task = useTask();
  useEffect(() => { if (!copied) return; const timer = setTimeout(() => setCopied(false), 2000); return () => clearTimeout(timer); }, [copied]);
  return <Button small onClick={() => void task.run(() => copy(text)).then((ok) => ok && setCopied(true))}>{copied ? t("已复制") : t("复制")}</Button>;
}

function Status({ enabled }: { enabled: boolean }) {
  const state = usePhone(), { platform } = useApp(), task = useTask();
  return (
    <>
      {enabled && (
        <Row title={t("地址")} note={state.status === "failed" ? <Notice tone="warning">{state.problem ?? t("手机访问未能开启")}</Notice> : undefined}>
          {state.status === "running" && <i className="m-live" role="img" aria-label={t("已开启")} />}
          {state.status === "starting" && <i className="m-spin m-tiny" role="status" aria-label={t("正在开启")} />}
          {state.address ? <><span className="m-text m-cut m-number" title={state.address}>{state.address}</span><Copy text={state.address} /></> : <span className="m-quiet">{t("正在生成名称…")}</span>}
        </Row>
      )}
      {enabled && state.firewall === "blocked" && (
        <Row title={t("防火墙")} note={(
          <>
            <Notice tone="warning">{platform === "windows" ? t("Windows 防火墙阻止了本应用，手机无法连接。点按“修复”后，系统会请求管理员权限，只为本应用放行专用网络。") : t("防火墙可能阻止了手机的连接。请在终端中自行执行以下命令；能否连通，以手机成功访问为准。")}</Notice>
            {state.firewallHint && <span className="m-command"><code>{state.firewallHint}</code><Copy text={state.firewallHint} /></span>}
            <Shown result={task.result} />
          </>
        )}>
          {platform === "windows" && <Button busy={task.busy} onClick={() => void task.run(() => call("phone_firewall").then(() => null))}>{t("修复")}</Button>}
        </Row>
      )}
      {state.damaged && <Row note={<Notice tone="warning">{t("原有的记录已损坏，手机须重新添加并重新信任证书。原文件保留为 phone.json.damaged。")}</Notice>} />}
      {state.unsaved && <Row note={<Notice tone="warning">{t("更改未能保存：{0}。移除的手机在重新启动后可能恢复访问。", state.unsaved)}</Notice>} />}
    </>
  );
}

function Devices() {
  const { devices, status, host } = usePhone(), [adding, setAdding] = useState(false), [removing, setRemoving] = useState<PhoneDevice | null>(null), [open, setOpen] = useState(false), task = useTask();
  return (
    <>
      {devices.map((device) => <Device key={device.id} device={device} host={host} onRemove={() => { setRemoving(device); setOpen(true); }} />)}
      <Row note={task.result && <Shown result={task.result} />}>
        <span className="m-start">{devices.length ? <><Button busy={task.busy} onClick={() => void task.run(() => call("phone_sign_out").then(() => null))}>{t("退出所有手机的登录")}</Button><HelpTip title={t("退出所有手机的登录")}>{t("退出后不再发送通知，重新登录后恢复。")}</HelpTip></> : <span className="m-quiet">{t("尚未添加手机")}</span>}</span>
        <Button disabled={status !== "running"} onClick={() => setAdding(true)}>{t("添加手机…")}</Button>
      </Row>
      <AddPhone open={adding} onClose={() => setAdding(false)} />
      <Confirm open={open} onClose={() => setOpen(false)} title={t("移除“{0}”？", removing?.name ?? "")} action={t("移除")} danger onConfirm={() => { if (removing) void task.run(() => call("phone_remove", { id: removing.id }).then(() => null)); }}>{t("移除后，该手机须重新添加才能访问")}</Confirm>
    </>
  );
}

function Device({ device, host, onRemove }: { device: PhoneDevice; host: string; onRemove: () => void }) {
  const task = useTask(), field = useSettled(device.name, (name) => { if (name.trim()) void task.run(() => call("phone_rename", { id: device.id, name: name.trim() }).then(() => null)); });
  const known = !host || device.host === host, kind = /iPad|平板/.test(device.name) ? "tablet" : /Mac|PC|电脑|笔记本/.test(device.name) ? "laptop" : "phone"; // 不译
  return (
    <Row icon={<Glyph name={kind} size={1.7} />} note={task.result && <Shown result={task.result} />}>
      <div className="m-device">
        <span onBlur={field.blur} onKeyDown={field.enter}><TextField label={t("手机名称")} value={field.value} onChange={(name) => field.change(name.slice(0, 60))} /></span>
        <small data-warns={!known || undefined}>{known ? <><span>{device.lastUsed === null ? t("从未登录") : t("上次登录：{0}", dated(device.lastUsed))}</span><span>{device.receives ? t("接收通知") : t("未开启通知")}</span></> : t("登记时本机名为 {0}，改回后可继续使用，否则需重新添加", device.host)}</small>
      </div>
      <Button small onClick={onRemove}>{t("移除")}</Button>
    </Row>
  );
}
