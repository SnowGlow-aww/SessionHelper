// 供测试使用：每项测试之后清理界面，并补上 jsdom 没有而浮层需要的方法。
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

afterEach(cleanup);
Object.assign(Element.prototype, { getAnimations: () => [], scrollIntoView: () => undefined });
// jsdom 认得 popover 属性而没有打开它的方法，会一直视为隐藏
document.head.append(Object.assign(document.createElement("style"), { textContent: "[popover] { display: block }" }));
