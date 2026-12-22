import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { expect, it } from "vitest";
import list from "./kit/files.json";
import { judge } from "./level";

it("复制来的玻璃源文件没有改动", () => {
  for (const [name, digest] of Object.entries(list.files)) expect([name, createHash("sha256").update(readFileSync(new URL(`./kit/${name}`, `file://${__dirname}/`))).digest("hex")]).toEqual([name, digest]);
});

it("连续两次过慢才降档；屏幕本身刷新率较低时不误判", () => {
  const run = (rest: number, gaps: number[]) => { const check = judge(rest); return gaps.flatMap((gap) => Array(40).fill(gap) as number[]).map(check).filter(Boolean).length; };
  expect(run(16.7, [33, 33])).toBe(1);
  expect(run(16.7, [33, 17, 33])).toBe(0);
  expect(run(16.7, [21, 21, 21])).toBe(0);
  expect(run(33.3, [34, 34, 34])).toBe(0);
  expect(run(33.3, [50, 50])).toBe(1);
  // 降档之后重新计数：须再有两次过慢才降到下一档
  expect(run(8.3, [30, 30, 30])).toBe(1);
  expect(run(8.3, [30, 30, 30, 30])).toBe(2);
});
