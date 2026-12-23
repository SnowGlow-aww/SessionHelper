// 各测试文件共用（由 vite.config.ts 载入）：每项测试之后清理界面，并补上 jsdom 没有而部件会用到的。
import { cleanup } from "@testing-library/react";
import { afterAll, afterEach } from "vitest";

afterEach(cleanup);
// 尚未返回的命令在文件结束之后才返回时，React 会因窗口已不存在而报错，因此稍候片刻
afterAll(() => new Promise((done) => setTimeout(done, 50)));
if (typeof globalThis.matchMedia !== "function") globalThis.matchMedia = (() => ({ matches: false, addEventListener() {}, removeEventListener() {} })) as never;
globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} } as never;
Object.assign(Element.prototype, { getAnimations: () => [], scrollIntoView: () => undefined });
// jsdom 认得 popover 属性而没有打开它的方法，会一直视为隐藏
document.head.append(Object.assign(document.createElement("style"), { textContent: "[popover] { display: block }" }));
