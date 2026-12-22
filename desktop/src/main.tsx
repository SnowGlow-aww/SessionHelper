// 两个窗口共用一个入口，按窗口的标签载入各自的内容，互不下载对方的代码。
import { StrictMode, type ComponentType } from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { inApp } from "./api";
import "./styles/index.css";

// 在浏览器中以 ?window=panel 指定
const label = inApp ? getCurrentWebviewWindow().label : new URLSearchParams(location.search).get("window") ?? "main";
const load: Promise<{ default: ComponentType }> = label === "panel" ? import("./panel") : import("./main/index");

const root = createRoot(document.getElementById("root")!);
void load.then(({ default: Window }) => root.render(<StrictMode><Window /></StrictMode>));
