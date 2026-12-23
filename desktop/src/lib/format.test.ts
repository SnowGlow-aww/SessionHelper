import { afterEach, describe, expect, it } from "vitest";
import cases from "../../fixtures/format.json";
import type { Currency, Language, Money } from "@/api/types";
import { setLanguage } from "@/i18n";
import * as format from "./format";

type Args = (number | string)[];
const currencies: Record<string, [string, number]> = { USD: ["$", 0], CNY: ["¥", 0], JPY: ["¥", 2], KRW: ["₩", 2], EUR: ["€", 0] };
const coin = (code: Args[number], rate: Args[number]): Money => ({ currency: code as Currency, symbol: currencies[code]![0], rate: Number(rate), fewerDigits: currencies[code]![1] });

const functions: Record<string, (a: Args) => string> = {
  full: (a) => format.money.full(Number(a[0]), Number(a[1]), coin(a[2]!, a[3]!)),
  compact: (a) => format.money.compact(Number(a[0]), coin(a[1]!, a[2]!)),
  short: (a) => format.money.short(Number(a[0]), coin(a[1]!, a[2]!)),
  tokens: (a) => format.tokens(Number(a[0])), integer: (a) => format.integer(Number(a[0])), rate: (a) => format.rate(Number(a[0])), speed: (a) => format.speed(Number(a[0])),
  seconds: (a) => format.seconds(Number(a[0])), firstToken: (a) => format.firstToken(Number(a[0])), percent: (a) => format.percent(Number(a[0])), memory: (a) => format.memory(Number(a[0])),
  elapsed: (a) => format.elapsed(0, Number(a[0])), ago: (a) => format.ago(0, Number(a[0])), month: (a) => format.month(Number(a[0])),
};

afterEach(() => setLanguage("zh-Hans"));

describe("与原版的写法相同", () => {
  for (const [name, work] of Object.entries(functions)) {
    it(name, () => {
      for (const language of ["zh-Hans", "en"] as Language[]) {
        setLanguage(language);
        for (const item of (cases as Record<string, { args: Args; "zh-Hans": string; en: string }[]>)[name]!) expect(`${item.args} ${work(item.args)}`).toBe(`${item.args} ${item[language]}`);
      }
    });
  }
});

it("恰为一半时取偶数", () => {
  expect([0.125, 0.375, 2.5, 3.5, -0.125, 0.5, 1.5].map((x, i) => format.fixed(x, i < 2 || i === 4 ? 2 : 0))).toEqual(["0.12", "0.38", "2", "4", "-0.12", "0", "2"]);
});

it("时刻", () => {
  const at = new Date(2026, 2, 4, 5, 6, 7).getTime();
  expect([format.moment(at, at + 60_000), format.moment(at, at + 86_400_000), format.day(at)]).toEqual(["05:06:07", "3/4 05:06:07", "3 月 4 日"]);
});
