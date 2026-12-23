// 侧栏所用的整块玻璃。做法见 DESIGN.md 第 1.4、1.5 节：没有玻璃时为带淡影的内容底色，其样式始终写在宿主上，玻璃画出后由组件盖过。
import { useSyncExternalStore, type CSSProperties, type ReactNode } from "react";
import { useTheme } from "@/app";
import { GlassLayer, type GlassOptics } from "@/glass/kit/glass-layer";

// 侧栏比按钮大得多，边缘的光随大小加宽，会成为一圈发白的宽边，因此去掉（rim），只留最外的一线亮边；折射也只在紧贴边缘处
const light: GlassOptics = { bendMode: "bezel", bendDepth: 0.11, refraction: 2, dispersion: 0.3, rimShine: 1, rim: 0, zoom: 1, clearBlur: 0.1, mirror: 0, inner: 0, reflection: 0, shadow: 0.5 };
const dark: GlassOptics = { ...light, rimShine: 0.3, shadow: 0.6 };

/** 由“界面基础”写在 <html> 上的明暗与玻璃的档（full、calm、off）。侧栏之下只有窗口的底色，取图本就很省，前两档相同 */
const read = () => { const { theme, glass } = document.documentElement.dataset; return `${theme === "dark" ? "dark" : "light"} ${glass ?? ""}`; };
const useRoot = () => useSyncExternalStore((notify) => { const watch = new MutationObserver(notify); watch.observe(document.documentElement, { attributeFilter: ["data-theme", "data-glass"] }); return () => watch.disconnect(); }, read).split(" ") as ["light" | "dark", string];

export function Pane({ className, label, style, children }: { className: string; label: string; style?: CSSProperties; children: ReactNode }) {
  const theme = useTheme(), [side, level] = useRoot(), { glass } = theme, on = level ? level !== "off" : glass.wanted && !glass.blocked, tintColor = theme[side].surface;
  return (
    <nav data-glass-host="" className={`glass-off ${className}`} aria-label={label} style={style}>
      {on && <GlassLayer swell={false} pull={false} tint={glass.tint / 100} optics={{ ...(side === "dark" ? dark : light), tintColor, dark: { tint: glass.tint / 100, tintColor } }} />}
      {children}
    </nav>
  );
}
