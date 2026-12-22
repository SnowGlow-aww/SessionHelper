// 对话框：在部件之外另计有几个正在显示——其间不因别处的要求换页，以免丢失未保存的内容——并使回车执行主要操作。
import { useEffect, type KeyboardEvent, type ReactNode } from "react";
import { t } from "@/i18n";
import { Button, Dialog, PrimaryButton } from "@/ui";
import { composing, more } from "./parts";

let shown = 0;
export const dialogOpen = () => shown > 0;

function Counted() { useEffect(() => { shown += 1; return () => { shown -= 1; }; }, []); return null; }

/** width 为默认字号下的宽度，tall 为内容自行滚动的高窗口。onEnter 为默认的操作；焦点在按钮、多行文字与下拉上时回车仍归其自身 */
export function Modal({ onEnter, width, tall, ...props }: { open: boolean; onClose: () => void; title: string; children?: ReactNode; actions: ReactNode; alert?: boolean; onEnter?: () => void; width?: number; tall?: boolean }) {
  const enter = (event: KeyboardEvent) => {
    if (event.key !== "Enter" || event.defaultPrevented || composing(event) || !onEnter) return;
    if ((event.target as HTMLElement).closest("button, textarea, select, a[href], [role=menu], [role=listbox], [aria-expanded=true]")) return;
    event.preventDefault(); event.stopPropagation(); onEnter();
  };
  return <div className="m-modal" onKeyDown={enter}><Dialog {...props} {...more({ width, tall })} />{props.open && <Counted />}</div>;
}

/** 确认一项不可撤销或影响较大的操作 */
export function Confirm({ open, title, action, danger, onConfirm, onClose, children, cancel }: { open: boolean; title: string; action: string; danger?: boolean; onConfirm: () => void; onClose: () => void; children: ReactNode; cancel?: string }) {
  const go = () => { onClose(); onConfirm(); };
  // 不可撤销的，回车不执行，须点按
  return (
    <Modal open={open} onClose={onClose} title={title} alert onEnter={danger ? undefined : go} actions={<><Button onClick={onClose}>{cancel ?? t("取消")}</Button>{danger ? <Button danger onClick={go}>{action}</Button> : <PrimaryButton onClick={go}>{action}</PrimaryButton>}</>}>
      <div className="m-message">{children}</div>
    </Modal>
  );
}
