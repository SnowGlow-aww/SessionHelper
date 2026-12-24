import { expect, it } from "vitest";
import { band, beside, columns, curve, labelled, runs } from "./axis";

it("标出文字的时段：自最后一个往前，相隔不小于 12，且不超出两侧", () => {
  expect(labelled(7, 100, 40, 34)).toEqual([0, 1, 2, 3, 4, 5, 6]);
  // 每段 20、文字宽 34：每三段标一个；最后一段的文字会越出右侧，因此自其前一段起
  expect(labelled(30, 20, 40, 34)).toEqual([1, 4, 7, 10, 13, 16, 19, 22, 25, 28]);
  // 左侧没有刻度可借用时，第一段同样让开
  expect(labelled(30, 20, 0, 34)[0]).toBeGreaterThanOrEqual(1);
  expect(labelled(1000, 1, 40, 34).length).toBeLessThan(23);
  expect([labelled(0, 10, 40, 34), labelled(1, 500, 40, 34), labelled(2, 5, 0, 200)]).toEqual([[], [0], [1]]);
});

it("柱：每层一条路径，没有数值的不画，柱顶两角为圆角", () => {
  const [a, b, c] = columns([[10, 0, 5], [0, 0, 0], [4, 6, 0]], 3, 0, 60, 0, (value) => 100 - value * 5);
  expect([a, b, c].map((path) => (path!.match(/z/g) ?? []).length)).toEqual([2, 1, 1]);
  // 宽 42，居于该段正中；第一根下层自 100 到 50，其上留 1 的细缝
  expect(a).toContain("M9 100V51H51V100z");
  expect(c).toBe("M9 50V29Q9 25 13 25H47Q51 25 51 29V50z");
  expect(b).toBe("M129 80V54Q129 50 133 50H167Q171 50 171 54V80z");
  // 一千段仍只有三条路径
  expect(columns(Array.from({ length: 1000 }, () => [1, 2, 3]), 3, 0, 0.6, 0, (value) => 10 - value)).toHaveLength(3);
  // 不自零起算的，自下限画起
  expect(columns([[0.02]], 1, 0.95, 60, 0, (value) => (1 - value) * 1000)[0]).toMatch(/^M9 50V34Q9 30 13 30/);
});

it("圆角按整根柱子算：最上面一层很薄时，弧线延续到下一层", () => {
  // 柱顶在 50，上层只到 52；弧线自 54 起，下层在细缝之下的 53 处接着画
  const [below, above] = columns([[48, 2]], 2, 0, 60, 0, (value) => 100 - value);
  expect(above).toBe("M9.34 52V52Q10.17 50 13 50H47Q49.83 50 50.66 52V52z");
  expect(below).toBe("M9 100V54Q9 53.46 9.07 53H50.93Q51 53.46 51 54V100z");
  // 整根不足 4 高时，圆角随之缩小
  expect(columns([[2]], 1, 0, 60, 0, (value) => 100 - value)[0]).toBe("M9 100V100Q9 98 11 98H49Q51 98 51 100V100z");
});

it("曲线不越过各点的数值，两点为直线", () => {
  expect([curve([]), curve([[1, 2]])]).toEqual(["", "1 2"]);
  expect(curve([[0, 0], [30, 30]])).toBe("0 0C10 10 20 20 30 30");
  const points = [[0, 50], [10, 0], [20, 0], [30, 80], [40, 80]] as const, numbers = curve([...points]).split(/[C ]/).map(Number);
  const ys = numbers.filter((_, index) => index % 2);
  expect([Math.min(...ys), Math.max(...ys)]).toEqual([0, 80]);
  const { area, line } = band([{ x: 0, from: 100, to: 40 }, { x: 10, from: 100, to: 20 }]);
  expect(area.startsWith(line) && area.endsWith("Z")).toBe(true);
});

it("没有数据处断开；提示放在一侧，放不下时换到左侧", () => {
  expect(runs([1, 2, null, 3, null, null, 0])).toEqual([[0, 1], [3], [6]]);
  expect(runs([null, null])).toEqual([]);
  expect(beside(100, 60, 200, 600)).toBe(126);
  expect(beside(500, 60, 200, 600)).toBe(274);
  expect(beside(100, 60, 200, 250)).toBe(0);
});
