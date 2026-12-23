// 页面与 Rust 之间唯一的出入口：其他文件不直接使用 @tauri-apps/api。
// 在普通浏览器中打开时（开发与截图）改用 demo.ts 的演示数据；正式构建不含演示数据，除非设置环境变量 VITE_DEMO。
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { Commands } from "./commands";
import type { Events } from "./events";
import type { ErrorInfo } from "./types";

export type * from "./types";
export type { Commands, Events };

type Window = "main" | "panel";
export const inApp = isTauri();
const demo = !inApp && (import.meta.env.DEV || import.meta.env.VITE_DEMO) ? import("./demo") : null;

/** 本窗口。在浏览器中以 ?window=panel 指定 */
export const here: Window = (inApp ? getCurrentWebviewWindow().label : new URLSearchParams(location.search).get("window")) === "panel" ? "panel" : "main";

const missing = (): never => { throw { code: "unsupported", message: "请在 Sessions Helper 中打开此页" } satisfies ErrorInfo; }; // 不译

/** 失败时抛出 ErrorInfo，其 message 可直接显示 */
export async function call<K extends keyof Commands>(name: K, ...args: Commands[K]["args"] extends Record<string, never> ? [] : [Commands[K]["args"]]): Promise<Commands[K]["result"]> {
  if (inApp) return invoke(name, args[0] as Record<string, unknown> | undefined);
  return demo ? (await demo).call(name, (args[0] ?? {}) as Commands[K]["args"]) : missing();
}

/** 返回取消监听的函数。先监听、再取初值，凡有 revision 的，较小的丢弃（见 app/store.ts） */
export async function listen<K extends keyof Events>(name: K, handler: (value: Events[K]) => void): Promise<() => void> {
  if (inApp) return getCurrentWebviewWindow().listen<Events[K]>(name, (event) => handler(event.payload));
  return demo ? (await demo).listen(name, handler) : missing();
}

export const failure = (error: unknown): ErrorInfo =>
  typeof error === "object" && error !== null && "message" in error ? { code: "code" in error ? (error.code as ErrorInfo["code"]) : "internal", message: String(error.message) } : { code: "internal", message: String(error) };
