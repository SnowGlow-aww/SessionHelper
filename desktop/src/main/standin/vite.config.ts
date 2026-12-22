// 界面部件完成之前的开发配置：把 @/ui 与 @/app 换成本目录的替身，其余与正式配置相同。
//
//   npx vite --config src/main/standin/vite.config.ts --port 9610
//   BASE=<界面基础部分的 desktop/src> npx vite --config … --port 9641     改用该处尚未合入的部件，核对两边能否配合
//
// 汇总时整个删除 src/main/standin/，页面的源码不必改动。
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url)), base = process.env.BASE, own = here("../../").slice(0, -1);

/** 凡是解析到本处 src/{ui,app,glass,styles,panel} 的，一律改到 BASE */
const borrow: Plugin = {
  name: "borrow", enforce: "pre",
  async resolveId(source, importer, options) {
    if (!base || source.includes("node_modules")) return null;
    const taken = (path: string) => /^(ui|app|glass|styles|panel)(\/|$)/.test(path), again = (path: string) => this.resolve(`${base}/${path}`, importer, { ...options, skipSelf: true });
    // 别名先于插件替换；BASE 中另有而本处没有的文件，须在查找之前改到 BASE
    if (source.startsWith(`${own}/`) && taken(source.slice(own.length + 1))) return again(source.slice(own.length + 1));
    const found = await this.resolve(source, importer, { ...options, skipSelf: true });
    return found?.id.startsWith(`${own}/`) && taken(found.id.slice(own.length + 1)) ? again(found.id.slice(own.length + 1)) : found;
  },
};

export default defineConfig({
  root: here("../../.."),
  cacheDir: here(`../../../node_modules/.vite-standin${base ? "-base" : ""}`),
  plugins: [borrow, react(), tailwindcss()],
  resolve: {
    alias: [...(base ? [] : [{ find: /^@\/ui$/, replacement: here("ui.tsx") }, { find: /^@\/app$/, replacement: here("app.tsx") }]), { find: "@", replacement: own }],
    dedupe: ["react", "react-dom", "@ui-sdk/core", "@ui-sdk/react", "@tauri-apps/api"],
  },
  clearScreen: false,
  server: { strictPort: true, host: "127.0.0.1", fs: { strict: false }, watch: { ignored: ["**/src-tauri/**"] } },
});
