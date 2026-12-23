// 玻璃的出入口：其他文件不直接使用 kit/ 中的 GlassLayer。
import type { ReactNode } from "react";
import { GlassLayer } from "./kit/glass-layer";
import { useGlass } from "./level";
import { useLook } from "./look";

export { useGlass, type Level } from "./level";
export { useLook } from "./look";

/** calm 一档取图时略去的：窗口的底及其上级以外的全部 */
const content = ":not([data-ambient], :has([data-ambient]))";

/** 窗口的底：主题的底色与左上角一抹极淡的强调色，使玻璃有所映照。放在窗口内容之前；calm 一档只映照它 */
export const Ambient = () => <div data-ambient="" aria-hidden />;

/**
 * 宿主的第一个子元素，宿主须加 data-glass-host，并以 .glass-off 或自己的样式写明没有玻璃时的外观。
 * painted 取宿主自身的底色；pane 为浮在一切之上的板（弹出说明、对话框）；still 不随指针膨胀
 */
export function Glass({ kind = "clear", still = false, disabled = false }: { kind?: "clear" | "painted" | "pane"; still?: boolean; disabled?: boolean }): ReactNode {
  const level = useGlass(), look = useLook();
  if (level === "off" || disabled) return null;
  if (kind === "painted") return <GlassLayer material="tinted" swell={!still} pull={false} optics={look.painted} />;
  if (kind === "pane") return <><GlassLayer tint={look.pane.tint} blur={look.pane.blur} swell={false} optics={look.pane.optics} /><span className="glass-shadow" aria-hidden /></>;
  return <GlassLayer tint={look.tint} swell={!still} pull={false} optics={look.optics} except={level === "calm" ? content : undefined} />;
}
