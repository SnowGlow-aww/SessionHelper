// 玻璃的三档，见 DESIGN.md 第 1.5 节。各部件只读 useGlass()。
//
//   full  折射其下的全部内容
//   calm  只映照窗口的底色，滚动时不必重新取图
//   off   全部为 CSS
//
// 网址中写明 ?glass=full|calm|off 的以其为准，也不再测量：截图与核对各档外观时使用。
import { useSyncExternalStore } from "react";
import { call, type ThemeState } from "@/api";
import { glassTokens } from "./kit/controls/glass/tokens";
import { getGlassEngine } from "./kit/engine";

export type Level = "full" | "calm" | "off";

const given = new URLSearchParams(typeof location === "undefined" ? "" : location.search).get("glass") as Level | null;
const contrast = typeof matchMedia === "function" ? matchMedia("(forced-colors: active)") : null;

/** 本次运行中因过慢而降到的档 */
let slowed: Level = "full";
let theme: ThemeState["glass"] = { wanted: true, tint: 45, blocked: null };
let level: Level = "off", known = false;
const watchers = new Set<() => void>();

function decide() {
  const able = theme.wanted && !theme.blocked && !contrast?.matches, last = level;
  level = given ?? (able ? slowed : "off");
  if (level !== "off" && !getGlassEngine()) {
    level = "off";
    if (!theme.blocked) void call("glass_block", { reason: "webgl2" }).catch(() => undefined);
  }
  document.documentElement.dataset.glass = level;
  if (level !== last) watchers.forEach((notify) => notify());
}
contrast?.addEventListener("change", decide);

/** 两色相混，part 为后者所占的比例。开关的颜色不能写成 CSS 变量 */
function mix(a: string, b: string, part: number): string {
  const parts = (color: string) => [1, 3, 5].map((at) => parseInt(color.slice(at, at + 2), 16)), [from, to] = [parts(a), parts(b)];
  return `#${from.map((value, index) => Math.round(value + (to[index]! - value) * part).toString(16).padStart(2, "0")).join("")}`;
}

/** 由 store 在收到主题时调用。因过慢而停用之后，把设置关闭再打开即可重试 */
export function applyGlass({ glass: next, light, dark }: ThemeState) {
  for (const [name, colors, part] of [["light", light, 0.14], ["dark", dark, 0.2]] as const) {
    const { surface = "#ffffff", text = "#000000" } = colors;
    Object.assign(glassTokens[name], { surface, track: mix(surface, text, part) });
  }
  if (known && next.wanted && !theme.wanted && next.blocked === "slow") {
    slowed = "full";
    void call("glass_block", { reason: null }).catch(() => undefined);
  }
  [theme, known] = [next, true];
  decide();
}

const subscribe = (notify: () => void) => { watchers.add(notify); return () => void watchers.delete(notify); };
export const useGlass = (): Level => useSyncExternalStore(subscribe, () => level);

// ───────────── 测量 ─────────────

/** 相邻帧的间隔每满此数取中位数 */
const BATCH = 40;
const median = (list: number[]) => [...list].sort((a, b) => a - b)[list.length >> 1]!;

/** 连续两次过慢才降一档。rest 为静止时的间隔：屏幕本身的刷新率较低时不误判。返回是否应当降档 */
export function judge(rest: number) {
  let slow = 0, held: number[] = [];
  return (gap: number): boolean => {
    held.push(gap);
    if (held.length < BATCH) return false;
    const middle = median(held);
    held = [];
    slow = middle > 22 && middle > rest * 1.4 ? slow + 1 : 0;
    if (slow < 2) return false;
    slow = 0;
    return true;
  };
}

/** 玻璃运动（滚动、切换分段）时的逐帧测量。只在可见时进行，停止运动半秒后停下 */
function measure() {
  let until = 0, last = 0, running = false, check: ((gap: number) => boolean) | null = null;
  const idle: number[] = [];
  const step = (at: number) => {
    // 隐藏之后再显示，或系统刚唤醒，间隔没有意义
    const gap = last ? at - last : 0;
    last = at;
    if (!check) {
      if (gap) idle.push(gap);
      if (idle.length >= BATCH) check = judge(median(idle));
    } else if (gap && gap < 1000 && at < until && check(gap)) lower();
    if (level !== "off" && !document.hidden && (!check || at < until)) requestAnimationFrame(step);
    else { running = false; last = 0; }
  };
  const run = () => { if (!running && level !== "off" && !document.hidden) { running = true; requestAnimationFrame(step); } };
  const moving = () => { until = performance.now() + 500; if (check) run(); };
  addEventListener("scroll", moving, { capture: true, passive: true });
  addEventListener("click", (event) => { if (event.target instanceof Element && event.target.closest("[data-glass-host]")) moving(); }, { capture: true, passive: true });
  // 静止时的间隔：在没有操作的一刻取得；其间有操作则重新开始
  const rest = () => { if (performance.now() < until) { idle.length = 0; setTimeout(rest, 1000); } else run(); };
  rest();
}

function lower() {
  slowed = slowed === "full" ? "calm" : "off";
  if (slowed === "off") void call("glass_block", { reason: "slow" }).catch(() => undefined);
  decide();
}

if (!given && typeof requestAnimationFrame === "function") setTimeout(measure, 3000);
