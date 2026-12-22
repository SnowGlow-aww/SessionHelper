// 页面与 Rust 之间唯一的出入口：其他文件不直接使用 @tauri-apps/api。
// 在普通浏览器中打开时（开发与截图）改用 demo.ts 的演示数据，由“契约”部分实现。
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { Commands } from "./commands";
import type { Events } from "./events";

export type * from "./types";
export type { Commands, Events };

export const inApp = isTauri();

export const call = <K extends keyof Commands>(name: K, args: Commands[K]["args"]): Promise<Commands[K]["result"]> => invoke(name, args);

/** 返回取消监听的函数 */
export const listen = <K extends keyof Events>(name: K, handler: (value: Events[K]) => void): Promise<() => void> =>
  getCurrentWebviewWindow().listen<Events[K]>(name, (event) => handler(event.payload));
