// 数字、金额与时间的写法，与 Rust 的 usage/format.rs 相同（两者用同一组测试 fixtures/format.json）。
import type { Money, Timing, UsageMetric } from "@/api/types";
import { language, t, tc } from "@/i18n";

/** 与 C 的 printf 相同：恰为一半时取偶数，JavaScript 的 toFixed 则一律进位 */
export function fixed(value: number, digits: number): string {
  const text = value.toFixed(digits);
  // 写出全部有效的小数：恰为一半的，其后只有一个 5
  const [, rest = ""] = value.toFixed(Math.min(100, digits + 40)).split(".");
  if (!/^50*$/.test(rest.slice(digits)) || !/[13579]$/.test(text)) return text;
  const step = 10 ** -digits;
  return (value - Math.sign(value) * step * 0.25).toFixed(digits);
}

/** 整数部分每三位加一个逗号 */
export const grouped = (text: string) => text.replace(/^(-?)(\d+)/, (_, sign: string, whole: string) => sign + whole.replace(/\B(?=(\d{3})+$)/g, ","));

/** 至多 digits 位小数，去掉末尾的 0 */
export function trimmed(value: number, digits: number): string {
  const text = fixed(value, digits);
  const short = text.includes(".") ? text.replace(/\.?0+$/, "") : text;
  return short === "-0" ? "0" : short;
}

const magnitude = (value: number) => Math.floor(Math.log10(Math.abs(value)));

/** 金额。usd 为美元；分段图中的数值已换算为显示币种，用 shown */
export const money = {
  /** 固定小数位：$1.23、¥8.36。换算后至多两位小数；过小的改写两位有效数字，避免显示为 0 */
  full: (usd: number, digits: number, m: Money) => money.shown(usd * m.rate, digits, m),
  shown(value: number, digits: number, m: Money): string {
    if (!Number.isFinite(value)) return "--";
    const places = m.currency === "USD" ? digits : Math.max(0, Math.min(digits - m.fewerDigits, 2)), text = fixed(value, places);
    if (places < digits && value !== 0 && Number(text) === 0) return m.symbol + trimmed(value, Math.min(12, Math.max(0, 1 - magnitude(value))));
    return m.symbol + grouped(text);
  },
  /** 按大小取位数并去掉末尾的 0：$0.0081、$0.012、$1.25 */
  compact(usd: number, m: Money): string {
    const value = usd * m.rate;
    return m.symbol + (value < 0.01 ? trimmed(value, 4) : value < 1 ? trimmed(value, 3) : grouped(fixed(value, 2)));
  },
  /** 用于狭窄处：100 以上不带小数 */
  short: (usd: number, m: Money) => money.shownShort(usd * m.rate, m),
  shownShort: (value: number, m: Money) => money.shown(value, Math.abs(value) >= 100 ? 0 : 2, m),
};

export const integer = (value: number) => grouped(String(value));

/** 1 万以下写全，以上最多 3 位有效数字：48.2K、189K、18.2M */
export function tokens(value: number): string {
  if (value < 10_000) return integer(value);
  const units = [[1e9, "B"], [1e6, "M"], [1e3, "K"]] as const, index = units.findIndex(([size]) => value >= size);
  const three = (x: number) => { const factor = 10 ** (2 - magnitude(x)); return Math.round(x * factor) / factor; };
  const scaled = three(value / units[index]![0]);
  // 999.95K 进位为 1000K 时改用上一级单位
  if (scaled >= 1000 && index > 0) return trimmed(three(value / units[index - 1]![0]), 3) + units[index - 1]![1];
  return trimmed(scaled, 3) + units[index]![1];
}

/** 比率，0–1；四舍五入到 100.0 时写作 100% */
export function rate(value: number): string {
  const percent = Math.min(100, Math.max(0, value * 100));
  return fixed(percent, percent >= 99.95 ? 0 : 1) + "%";
}

/** 每秒的 Token，不含单位 */
export const speed = (value: number) => (value >= 1 ? String(Math.round(value)) : fixed(value, 1));

/** 1.9 秒、2 分 5 秒 */
export const seconds = (value: number) => (value < 60 ? tc("{0} 秒", "用时", fixed(value, value < 10 ? 1 : 0)) : t("{0} 分 {1} 秒", Math.floor(value / 60), Math.floor(value) % 60));

/** 首字延迟，参数为秒：1.9s */
export const firstToken = (value: number) => t("{0}s", fixed(value, 1));

/** 占用的百分比，以一个核心为 100：<1%、12% */
export const percent = (value: number) => (value > 0 && value < 0.5 ? "<1%" : `${Math.round(value)}%`);

/** 不足 1000 MB 时以 MB 计 */
export function memory(bytes: number): string {
  const mb = bytes / 1_048_576;
  return mb >= 1000 ? `${fixed(mb / 1024, 1)} GB` : `${Math.round(mb)} MB`;
}

/** 自 start 起的时长；未知为“—” */
export function elapsed(start: number | null, now: number): string {
  if (start === null) return "—";
  const s = Math.floor(Math.max(0, now - start) / 1000), minutes = Math.floor((s % 3600) / 60);
  if (s < 60) return t("{0} 秒", s);
  if (s < 3600) return t("{0} 分", Math.floor(s / 60));
  if (s < 86_400) return minutes ? t("{0} 时 {1} 分", Math.floor(s / 3600), minutes) : t("{0} 时", Math.floor(s / 3600));
  return t("{0} 天", Math.floor(s / 86_400));
}

/** 刚刚、3 分钟前、2 小时前、5 天前 */
export function ago(at: number, now: number): string {
  const minutes = Math.floor(Math.max(0, now - at) / 60_000);
  if (minutes < 1) return t("刚刚");
  if (minutes < 60) return t("{0} 分钟前", minutes);
  return minutes < 1440 ? t("{0} 小时前", Math.floor(minutes / 60)) : t("{0} 天前", Math.floor(minutes / 1440));
}

const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/** 中文为数字，英文为缩写；number 从 1 起 */
export const month = (number: number) => (language() === "en" ? months[number - 1]! : String(number));

/** 12 月 23 日 */
export function day(at: number): string {
  const date = new Date(at);
  return t("{0} 月 {1} 日", month(date.getMonth() + 1), date.getDate());
}

const two = (value: number) => String(value).padStart(2, "0");

/** 当天只写时刻，其他另写日期：21:04:05、12/22 21:04:05 */
export function moment(at: number, now: number): string {
  const date = new Date(at), clock = [date.getHours(), date.getMinutes(), date.getSeconds()].map(two).join(":");
  return date.toDateString() === new Date(now).toDateString() ? clock : `${date.getMonth() + 1}/${date.getDate()} ${clock}`;
}

/** 日期与时刻，用于备份、登录等处；十二或二十四小时制依系统 */
export const dated = (at: number) => new Date(at).toLocaleString(language() === "en" ? "en-US" : "zh-Hans", { year: "numeric", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });

/** 不能相加的指标：走势图只画一条线，排序与占比以 Tokens 代替 */
export const additive = (metric: UsageMetric) => metric === "tokens" || metric === "cost" || metric === "requests";

/** 某一指标的数值。费用为美元，速度为每秒 Token，等待时间为秒 */
export function metric(name: UsageMetric, value: number, m: Money): string {
  switch (name) {
    case "cost": return money.full(value, 2, m);
    case "tokens": return tokens(value);
    case "requests": return integer(value);
    case "hitRate": return rate(value);
    case "speed": return `${speed(value)} tok/s`;
    default: return seconds(value);
  }
}

/** 由日志时间推算的标以约等号；没有数据为“—” */
export const timed = (timing: Timing, value: number | null, write: (value: number) => string) => (value === null ? "—" : (timing.estimated ? "≈" : "") + write(value));
