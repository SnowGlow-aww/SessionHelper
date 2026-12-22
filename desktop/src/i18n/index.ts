// 界面文字：以中文原文为键取得译文，规则与 Rust 的 i18n.rs 相同（两者用同一组测试 fixtures/phrases.json）。
//
//   t("{0} 个 workflow", n)     插入处写作 {0}、{1}；译文可调换次序，单复数写作 {0|workflow|workflows}，恰为 1 时取前者
//   tc("关闭", "状态")           同一个词在不同场合译法不同时，另写明场合；词典中的键为“关闭#状态”，没有时按原文查找
//
// 键须为字面量，scripts/locales.py --check 据此核对译文。没有译文的显示原文。
import type { Language } from "@/api/types";

type Table = Record<string, string>;

// 各部分自己的译文优先于由原版生成的 en.json
const files = import.meta.glob<Table>("../../locales/*.en.json", { eager: true, import: "default" });
const base = import.meta.glob<Table>("../../locales/en.json", { eager: true, import: "default" });
const english: Table = Object.assign({}, ...Object.values(base), ...Object.values(files));

let current: Language = "zh-Hans";

export const language = () => current;

/** 由 api 依 state/settings 更新；语言改变时整个界面须重绘，见 useSettings 的用法 */
export function setLanguage(next: Language) {
  current = next;
  if (typeof document !== "undefined") document.documentElement.lang = next;
}

export function fill(source: string, values: readonly (string | number)[]): string {
  if (!values.length) return source;
  return source.replace(/\{([^{}]*)\}/g, (all, body: string) => {
    const parts = body.split("|"), value = /^\d+$/.test(parts[0]!) ? values[Number(parts[0])] : undefined;
    if (value === undefined) return all;
    return parts.length === 1 ? String(value) : parts.length === 3 ? (String(value) === "1" ? parts[1]! : parts[2]!) : all;
  });
}

export const t = (text: string, ...values: (string | number)[]) => fill(current === "en" ? english[text] ?? text : text, values);
export const tc = (text: string, context: string, ...values: (string | number)[]) => fill(current === "en" ? english[`${text}#${context}`] ?? english[text] ?? text : text, values);

/** 名称的次序：数字按大小，中文按读音，且先于拉丁字母 */
export const compare = (a: string, b: string) => new Intl.Collator(current === "en" ? "en" : "zh-Hans-CN", { numeric: true, sensitivity: "base" }).compare(a, b);

/** 单位为一时去掉词尾的 s（英文） */
export const unit = (text: string, count: number) => (current === "en" && count === 1 && text.length > 3 && text.endsWith("s") ? text.slice(0, -1) : text);
