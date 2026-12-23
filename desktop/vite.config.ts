import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  clearScreen: false,
  // 端口须与 tauri.conf.json 的 devUrl 一致
  server: { port: 1431, strictPort: true, host: "127.0.0.1", watch: { ignored: ["**/src-tauri/**"] } },
  // WebView2 随系统更新；WebKitGTK 以 2.44（相当于 Safari 17.4）为下限
  build: { target: ["chrome120", "safari17"] },
  test: { environment: "jsdom", setupFiles: ["src/ui/testing.ts"], include: ["src/**/*.test.{ts,tsx}"], testTimeout: 20_000 },
});
