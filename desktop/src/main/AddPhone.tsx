// 添加手机：先信任证书，再登记通行密钥。证书经网页下载时可能被途中调包，因此核对指纹之后才给出第二步的二维码。
import { useEffect, useState, type ReactNode } from "react";
import { call, type PhoneState, type QrCode } from "@/api";
import { useNow, usePhone } from "@/app";
import { t } from "@/i18n";
import { Button, Card, PrimaryButton, Segments } from "@/ui";
import { Glyph } from "./glyphs";
import { Modal } from "./modal";
import { done, Notice, Shown, useTask } from "./parts";

type System = "iphone" | "android";

export function AddPhone({ open, onClose }: { open: boolean; onClose: () => void }) {
  const state = usePhone(), added = state.justAdded, [system, setSystem] = useState<System>("iphone");
  // 关闭或离开此页后，口令与证书下载一并停止
  useEffect(() => { if (open) return () => void call("phone_pair_end").catch(() => undefined); }, [open]);
  return (
    <Modal width={660} open={open} onClose={onClose} title={t("添加手机")} onEnter={added ? onClose : undefined} actions={added ? <PrimaryButton onClick={onClose}>{t("完成")}</PrimaryButton> : <Button onClick={onClose}>{t("关闭")}</Button>}>
      <div className="m-add">
        {added ? (
          <div className="m-added" role="status"><Glyph name="done" size={3.6} /><strong>{t("已添加 {0}", added.name)}</strong><span className="m-text">{t("今后在手机上打开 {0}，用通行密钥登录即可。", state.address)}</span></div>
        ) : (
          <>
            <div className="m-intro"><span>{t("手机须与本机连接同一局域网。")}</span><Segments label={t("手机系统")} items={[{ value: "iphone", title: "iPhone" }, { value: "android", title: "Android" }]} value={system} onChange={setSystem} /></div>
            <div className="m-steps">
              <Step number={1} title={t("信任证书")} note={t("每部手机只需一次")}><Certificate state={state} system={system} /></Step>
              <Step number={2} title={t("登记通行密钥")} note={t("完成第一步后进行")}><Passkey state={state} /></Step>
            </div>
          </>
        )}
      </div>
    </Modal>
  );
}

const Step = ({ number, title, note, children }: { number: number; title: string; note: string; children: ReactNode }) => (
  <Card><section className="m-step"><header><i>{number}</i><div><h3>{title}</h3><small>{note}</small></div></header>{children}</section></Card>
);

/** 始终为白底深色，深色外观下手机也能识别 */
const Code = ({ code, size }: { code: QrCode; size: number }) => (
  <div className="m-code"><svg role="img" aria-label={t("二维码")} width={size} height={size} viewBox={`0 0 ${code.size} ${code.size}`} shapeRendering="crispEdges"><path d={code.path} fill="#000" /></svg></div>
);

function Certificate({ state: { offering, certificate }, system }: { state: PhoneState; system: System }) {
  const offer = useTask(), save = useTask(), downloads = offering.status === "running", name = certificate?.name ?? "";
  const steps = system === "android"
    ? [downloads ? t("用手机相机扫码，下载证书。") : t("点按“扫码下载”，用手机扫码取得证书。"), t("在“设置”中搜索“CA 证书”，选择安装，并选取下载的文件。"), t("在“设置”中搜索“用户凭据”，打开“{0}”，核对手机上显示的 SHA-256 指纹与下方一致；不一致时请勿信任，立即删除。", name)]
    : downloads
      ? [t("用手机相机扫码，下载证书。"), t("前往“设置 › 通用 › VPN 与设备管理”，打开该描述文件，在“更多详细信息”中查看证书。"), t("核对手机上显示的 SHA-256 指纹与下方一致，再安装；不一致时请勿信任，立即删除。"), t("前往“设置 › 通用 › 关于本机 › 证书信任设置”，打开“{0}”的开关。", name)]
      : [t("扫码下载，或把证书文件发送到手机，提示“已下载描述文件”。"), t("前往“设置 › 通用 › VPN 与设备管理”，打开该描述文件并安装。"), t("前往“设置 › 通用 › 关于本机 › 证书信任设置”，打开“{0}”的开关。", name)];
  return (
    <>
      {downloads && offering.code ? <Code code={offering.code} size={132} /> : (
        <div className="m-choices">
          <Button busy={offering.status === "starting" || offer.busy} onClick={() => void offer.run(() => call("phone_offer", { on: true }).then(() => null))}>{t("扫码下载")}</Button>
          <Button busy={save.busy} onClick={() => void save.run(async () => ((await call("phone_save_certificate")) === "done" ? done(t("已保存。请以可信的方式发送到手机，例如数据线。")) : null))}>{t("保存证书文件…")}</Button>
        </div>
      )}
      {offering.status === "failed" ? <Notice tone="warning">{offering.problem ?? t("未能提供下载")}</Notice> : <Shown result={offer.result ?? save.result} />}
      <ol>{steps.map((step) => <li key={step}>{step}</li>)}</ol>
      {(downloads || system === "android") && certificate && <div className="m-print"><strong>{t("SHA-256 指纹")}</strong><code>{certificate.fingerprint}</code></div>}
    </>
  );
}

function Passkey({ state: { pairing, offering } }: { state: PhoneState }) {
  const now = useNow(), task = useTask(), downloads = offering.status === "running", left = pairing ? Math.floor((pairing.expires - now) / 1000) : 0;
  const begin = () => void task.run(() => call("phone_pair").then(() => null));
  if (pairing && left > 0) return (
    <>
      <Code code={pairing.code} size={168} />
      <p>{t("用手机相机扫码，按提示创建通行密钥，以后凭面容或指纹登录。")}</p>
      <small className="m-number">{t("二维码只能使用一次，{0} 后失效", `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}`)}</small>
    </>
  );
  return (
    <>
      <p>{pairing ? t("二维码已失效。") : downloads ? t("请确认手机上显示的指纹与左侧一致，并已信任证书。") : t("请确认已在手机上信任证书。")}</p>
      <span><Button busy={task.busy} onClick={begin}>{pairing ? t("重新生成") : downloads ? t("指纹一致，下一步") : t("已信任，下一步")}</Button></span>
      <Shown result={task.result} />
    </>
  );
}
