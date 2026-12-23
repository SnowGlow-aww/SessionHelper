// 两个窗口共用一个入口，按窗口的标签载入各自的内容，互不下载对方的代码。
import { StrictMode, useEffect, type ComponentType } from "react";
import { createRoot } from "react-dom/client";
import { call, failure, here } from "./api";
import { start, useSettings } from "./app/store";
import "./styles/index.css";

if (/Windows/.test(navigator.userAgent)) document.documentElement.dataset.system = "windows";
const root = createRoot(document.getElementById("root")!);

/** 语言改变时整个界面重绘 */
function Root({ Window }: { Window: ComponentType }) {
  const { language } = useSettings();
  // 窗口此时尚未显示，requestAnimationFrame 不会执行，因此以首次提交为准
  useEffect(() => { void call("app_ready"); }, []);
  return <Window key={language} />;
}

try {
  const [{ default: Window }] = await Promise.all([here === "panel" ? import("./panel") : import("./main/index"), start()]);
  root.render(<StrictMode><Root Window={Window} /></StrictMode>);
} catch (error) {
  root.render(<p role="alert">{failure(error).message}</p>);
  await call("app_ready").catch(() => undefined);
}
