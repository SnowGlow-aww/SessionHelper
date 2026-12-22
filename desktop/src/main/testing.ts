// 供测试使用：在演示数据之上记下页面调用的命令，可令其中某一个失败，并可发出事件。
//
//   vi.mock("@/api", async (original) => (await import("@/main/testing")).watched(await original()));
import type { Commands, Events } from "@/api";

export const seen: { name: keyof Commands; args: unknown }[] = [];
/** 命令的名称 → 代替它的函数 */
export const instead = new Map<keyof Commands, (args: never) => unknown>();
const handlers = new Map<keyof Events, Set<(value: never) => void>>();

export const sent = (name: keyof Commands) => seen.filter((call) => call.name === name).map((call) => call.args);
export const emit = <K extends keyof Events>(name: K, value: Events[K]) => handlers.get(name)?.forEach((handler) => handler(value as never));

type Api = typeof import("@/api");
export function watched(api: Api): Api {
  return {
    ...api,
    call: (async (name: keyof Commands, args: never) => { seen.push({ name, args }); const other = instead.get(name); return other ? other(args) : api.call(name as "ui_set", args); }) as Api["call"],
    listen: async (name, handler) => { handlers.set(name, (handlers.get(name) ?? new Set()).add(handler as never)); return api.listen(name, handler); },
  };
}

// jsdom 没有而部件会用到的
if (typeof globalThis.matchMedia !== "function") globalThis.matchMedia = (() => ({ matches: false, addEventListener() {}, removeEventListener() {} })) as never;
globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} } as never;
Object.assign(Element.prototype, { getAnimations: () => [], scrollIntoView: () => undefined });
// jsdom 认得 popover 属性而没有打开它的方法，会一直视为隐藏
document.head.append(Object.assign(document.createElement("style"), { textContent: "[popover] { display: block }" }));
