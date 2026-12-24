// 走势图的几何：各段的位置、标出文字的时段、柱与曲线的路径、提示的位置。规则与 macOS 版的 UsageTrend 相同，不涉及绘制，便于测试。

export interface Frame { left: number; top: number; width: number; height: number }

/** 标出文字的时段：自最后一个往前，相邻文字至少相隔 12，且不超出两侧。axis 为左侧刻度所占的宽度 */
export function labelled(count: number, step: number, axis: number, widest: number): number[] {
  if (!count) return [];
  const stride = Math.max(1, Math.ceil((widest + 12) / step)), overhang = Math.max(0, (widest - step) / 2);
  const last = count - 1 - Math.ceil(overhang / step), first = Math.ceil(Math.max(0, overhang - axis) / step), found: number[] = [];
  if (first > last) return [Math.floor(count / 2)];
  for (let at = last; at >= first; at -= stride) found.unshift(at);
  return found;
}

const round = (value: number) => Math.round(value * 100) / 100;

/** 柱中的一段：整根柱子以 crown 为顶，顶端两角的半径为 radius，取其 high 到 low 的部分。弧线为二次曲线，按这一段的高度截取 */
function slice(x: number, width: number, radius: number, crown: number, high: number, low: number): string {
  // 在弧线上的位置：0 为下端，1 为柱顶
  const turn = (y: number) => 1 - Math.sqrt(Math.min(1, Math.max(0, y - crown) / radius)), a = turn(low), b = turn(high);
  if (!(b > 0)) return `M${round(x)} ${round(low)}V${round(high)}H${round(x + width)}V${round(low)}z`;
  const left = (s: number, t: number) => round(x + radius * s * t), right = (s: number, t: number) => round(x + width - radius * s * t), at = (s: number, t: number) => round(crown + radius * (1 - s) * (1 - t));
  return `M${left(a, a)} ${round(low)}V${at(a, a)}Q${left(a, b)} ${at(a, b)} ${left(b, b)} ${at(b, b)}H${right(b, b)}Q${right(a, b)} ${at(a, b)} ${right(a, a)} ${at(a, a)}V${round(low)}z`;
}

/** 每一层一条路径，段数再多也只有几个元素。圆角按整根柱子算，最上面一层很薄时弧线延续到下一层；层与层之间留出细缝。y 把数值换算为位置 */
export function columns(values: number[][], layers: number, floor: number, step: number, left: number, y: (value: number) => number): string[] {
  const width = Math.max(1, Math.min(42, step * 0.7)), gap = width > 8 ? 1 : 0, paths = Array.from({ length: layers }, () => "");
  values.forEach((bar, index) => {
    const x = left + (index + 0.5) * step - width / 2, top = bar.reduce((found, value, layer) => (value > 0 ? layer : found), -1);
    const crown = y(bar.reduce((sum, value) => sum + value, floor)), radius = Math.min(4, width / 4, y(floor) - crown);
    let from = floor;
    for (let layer = 0; layer <= top; layer++) {
      if (!(bar[layer]! > 0)) continue;
      const to = from + bar[layer]!, high = y(to), low = y(from), slit = layer < top && low - high > 3 ? gap : 0;
      paths[layer] += slice(x, width, radius, crown, high + slit, low);
      from = to;
    }
  });
  return paths;
}

type Point = readonly [x: number, y: number];

/** 单调的三次曲线，不越过各点的数值（Fritsch–Carlson，与 Swift Charts 的 monotone 相同） */
export function curve(points: Point[]): string {
  if (!points.length) return "";
  const [x0, y0] = points[0]!, start = `${round(x0)} ${round(y0)}`;
  if (points.length === 1) return start;
  const slope = (i: number) => (points[i + 1]![1] - points[i]![1]) / (points[i + 1]![0] - points[i]![0]), last = points.length - 1;
  const inner = (i: number) => { const a = slope(i - 1), b = slope(i), p = (a + b) / 2; return a * b <= 0 ? 0 : Math.sign(a) * Math.min(Math.abs(a), Math.abs(b), 0.5 * Math.abs(p)) * 2; };
  const tangent = points.map((_, i) => (i > 0 && i < last ? inner(i) : 0));
  tangent[0] = last === 1 ? slope(0) : (3 * slope(0) - tangent[1]!) / 2;
  tangent[last] = last === 1 ? slope(0) : (3 * slope(last - 1) - tangent[last - 1]!) / 2;
  let path = start;
  for (let i = 0; i < last; i++) {
    const [x, y] = points[i]!, [to, end] = points[i + 1]!, third = (to - x) / 3;
    path += `C${round(x + third)} ${round(y + third * tangent[i]!)} ${round(to - third)} ${round(end - third * tangent[i + 1]!)} ${round(to)} ${round(end)}`;
  }
  return path;
}

/** 一层的面积与其上沿的曲线 */
export function band(points: { x: number; from: number; to: number }[]): { area: string; line: string } {
  const line = "M" + curve(points.map(({ x, to }) => [x, to])), back = curve([...points].reverse().map(({ x, from }) => [x, from]));
  return { line, area: `${line}L${back}Z` };
}

/** 没有数据处断开，得出各个连续的区段，每段为序号的列表 */
export function runs(values: (number | null)[]): number[][] {
  const found: number[][] = [];
  values.forEach((value, index) => { if (value === null) return; const last = found.at(-1); if (last?.at(-1) === index - 1) last.push(index); else found.push([index]); });
  return found;
}

/** 提示置于指针一侧，不遮住当前的时段；右侧空间不足时改放左侧 */
export function beside(x: number, step: number, tip: number, width: number): number {
  const gap = Math.min(step / 2, 18) + 8;
  return x + gap + tip <= width ? x + gap : Math.max(0, x - gap - tip);
}
