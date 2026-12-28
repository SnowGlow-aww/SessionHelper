// 把主题写成 <html> 上的样式变量，见 DESIGN.md 第 7.1 节。由 store 在收到主题时调用，早于界面绘制，因此首次绘制就是正确的颜色。
import { useSyncExternalStore } from "react";
import type { Fonts, Side, ThemeState } from "@/api";

const night = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: dark)") : null;
let current: ThemeState | null = null, side: Side = "light";
const watchers = new Set<() => void>();

/** 以默认的层级表示：11 为说明，13 为正文，更大的为标题。与原版 Layout.points 相同 */
export const points = ({ body, note }: Fonts, size: number) => (size <= 11 ? note + size - 11 : size < 13 ? Math.max(note, body - 1) : body + size - 13);

/** 圆角自外向内递减，内层约为外层的圆角减去其间的距离，弧线因此同心；与原版 Tones 相同。依次为面板中的卡片，按钮、输入框与分段的槽，槽中浮起的一块，短标签。--pill（胶囊形）只用于浮在内容之上的玻璃控件 */
const layers = (corner: number) => Object.fromEntries(Object.entries({ "--panel-card": corner * 2 / 3, "--inner": corner * 0.45, "--thumb-corner": Math.max(0, corner * 0.45 - 2), "--tag": corner * 0.28 }).map(([name, radius]) => [name, `${Math.round(radius)}px`]));

export function variables(theme: ThemeState, side: Side): Record<string, string> {
  const { fonts, corner } = theme, all: Record<string, string> = {};
  for (const [name, color] of Object.entries(theme[side])) all[`--${name}`] = color;
  theme.series[side].forEach((color, index) => { all[`--series-${index}`] = color; });
  for (let size = 8; size <= 20; size++) all[`--f${size}`] = `${points(fonts, size)}px`;
  return {
    ...all, "--corner": `${corner}px`, "--card": `${corner}px`, ...layers(corner), "--pill": `${corner >= 10 ? 999 : corner * 0.7}px`,
    "--scale": String(fonts.body / 13), "--body": `${fonts.body}px`, "--note": `${fonts.note}px`, "--figure": `${fonts.figure}px`,
  };
}

function write() {
  if (!current) return;
  const root = document.documentElement;
  side = current.mode === "system" ? (night?.matches ? "dark" : "light") : current.mode;
  root.dataset.theme = side;
  root.style.colorScheme = side;
  for (const [name, value] of Object.entries(variables(current, side))) if (root.style.getPropertyValue(name) !== value) root.style.setProperty(name, value);
  watchers.forEach((notify) => notify());
}
night?.addEventListener("change", write);

export function applyTheme(theme: ThemeState) {
  current = theme;
  write();
}

const subscribe = (notify: () => void) => { watchers.add(notify); return () => void watchers.delete(notify); };

/** 现在是浅色还是深色；跟随系统时随之改变 */
export const useSide = (): Side => useSyncExternalStore(subscribe, () => side);
