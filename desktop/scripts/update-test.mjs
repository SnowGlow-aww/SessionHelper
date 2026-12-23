#!/usr/bin/env node
// 自动更新的端到端测试，在 CI 中于打包之后运行：node desktop/scripts/update-test.mjs
//
// 以刚建立的安装包（Windows 为 NSIS，Linux 为 AppImage）为新版本，另以同一构建目录建立一份版本号较低的旧版本，它带有特性 update-test，
// 只接受本机的地址与临时的密钥。安装并在后台运行旧版本，依次给出四份清单：
//   1. proof 由别的密钥签出：不下载，照常运行；
//   2. 文件与清单不符：下载后拒绝，照常运行；
//   3. 签名无误而不能运行的程序：换上之后没有起来，由守护进程退回旧版本；
//   4. 刚建立的安装包：换成新版本，在后台重新启动。
// 会安装与卸载应用，也会读写它的数据文件夹，因此只应在用后即弃的机器上运行。Linux 上须有图形环境与 D-Bus。
import { spawn, spawnSync } from "node:child_process";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, readlinkSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

if (!process.env.CI) throw new Error("会安装与卸载应用，只在 CI 中运行");
const windows = process.platform === "win32", desktop = join(dirname(fileURLToPath(import.meta.url)), ".."), release = join(desktop, "src-tauri/target/release");
const kind = windows ? { bundle: "nsis", key: "windows-x86_64-nsis", end: "-setup.exe", binary: "sessions-helper.exe" } : { bundle: "appimage", key: "linux-x86_64-appimage", end: ".AppImage", binary: "sessions-helper" };
const OLD = "0.0.1", NEW = JSON.parse(readFileSync(join(desktop, "package.json"), "utf8")).version, RIG = "SESSIONS_HELPER_UPDATE_TEST";
const work = mkdtempSync(join(tmpdir(), "update-test-")), say = (text) => console.log(`── ${text} ──`);

function check(met, text) { if (!met) throw new Error(text); console.log(`  ${text}`); }
function run(program, args, options = {}) {
  const done = spawnSync(program, args, { cwd: desktop, encoding: "utf8", timeout: 40 * 60_000, ...options });
  if (done.error || done.status !== 0) throw new Error(`${basename(program)} ${args.slice(0, 3).join(" ")}：${done.error ?? `退出码 ${done.status}`}\n${done.stdout ?? ""}${done.stderr ?? ""}`);
  return done.stdout ?? "";
}
const tauri = (args, options) => run(process.execPath, [join(desktop, "node_modules/@tauri-apps/cli/tauri.js"), ...args], options);
const packages = () => { const folder = join(release, "bundle", kind.bundle); return readdirSync(folder).filter((name) => name.endsWith(kind.end)).map((name) => join(folder, name)); };
const digest = (data) => createHash("sha256").update(data).digest("hex");

// ───────────── 两个版本 ─────────────

say("建立旧版本");
// 打包时会清空所在的文件夹，因此先留一份，随后放回
const kept = [...packages(), join(release, kind.binary)].map((path) => [path, readFileSync(path)]), fresh = kept[0][1];
check(!kept.at(-1)[1].includes(RIG), "发布的构建不含测试用的特性");
let former;
try {
  const config = { version: OLD, build: { beforeBuildCommand: null } };
  // 与发布的构建共用依赖，只重新编译本应用；它不必优化
  const cargo = ["--locked", "--config", "profile.release.package.sessions-helper.opt-level=0"];
  tauri(["build", "--ci", "--bundles", kind.bundle, "--features", "update-test", "--config", JSON.stringify(config), "--", ...cargo], { stdio: "inherit", env: { ...process.env, SESSIONS_HELPER_TEST_VERSION: OLD, APPIMAGE_EXTRACT_AND_RUN: "1" } });
  check(readFileSync(join(release, kind.binary)).includes(RIG), "旧版本带有测试用的特性");
  former = readFileSync(packages().find((path) => basename(path).includes(`_${OLD}_`)));
} finally {
  for (const path of packages()) rmSync(path);
  for (const [path, content] of kept) writeFileSync(path, content, { mode: 0o755 });
}

// ───────────── 清单与服务器 ─────────────

const secret = join(work, "minisign"), pair = generateKeyPairSync("ed25519"), other = generateKeyPairSync("ed25519");
tauri(["signer", "generate", "-w", secret, "-p", "", "--ci", "-f"]);
const seen = [];
let feed = "{}", served = Buffer.alloc(0);
const server = createServer((request, response) => {
  seen.push(request.url);
  if (request.url === "/desktop.json") response.end(feed);
  else if (request.url === `/package${kind.end}`) response.end(served);
  else response.writeHead(302, { location: "/index.html" }).end();
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const address = `http://127.0.0.1:${server.address().port}`, downloads = () => seen.filter((path) => path.startsWith("/package")).length;

/** promised 为清单与签名所写的文件，data 为实际提供的 */
function publish(version, promised, data = promised, signer = pair) {
  const file = join(work, `package${kind.end}`), sha256 = digest(promised);
  writeFileSync(file, promised);
  tauri(["signer", "sign", "-f", secret, "-p", "", "--app-version", version, file]);
  const proof = sign(null, Buffer.from(`sessionshelper-update\n${kind.key}\n${version}\n${sha256}\n${promised.length}\n`), signer.privateKey).toString("base64");
  const entry = { url: `${address}/package${kind.end}`, signature: readFileSync(`${file}.sig`, "utf8").trim(), sha256, size: promised.length, proof };
  served = data;
  feed = JSON.stringify({ version, notes: "", pub_date: new Date().toISOString(), changes: { "zh-Hans": ["测试"], en: ["Test"] }, platforms: { [kind.key]: entry, "darwin-aarch64": null } });
}

// ───────────── 应用 ─────────────

const home = join(work, "home"), local = process.env.LOCALAPPDATA ?? "";
const environment = { ...process.env, [RIG]: JSON.stringify({ manifest: `${address}/desktop.json`, key: Buffer.from(pair.publicKey.export({ format: "jwk" }).x, "base64url").toString("base64"), minisign: readFileSync(`${secret}.pub`, "utf8").trim() }) };
if (!windows) Object.assign(environment, { XDG_DATA_HOME: join(home, "data"), XDG_CONFIG_HOME: join(home, "config"), XDG_CACHE_HOME: join(home, "cache"), APPIMAGE_EXTRACT_AND_RUN: "1" });
const folder = windows ? join(local, "Sessions Helper") : join(home, "Applications"), program = join(folder, windows ? kind.binary : "Sessions Helper.AppImage");
const data = join(windows ? local : join(home, "data"), "org.sessionshelper.desktop", "data");
// 应用以改名的方式写入，因此读到的总是完整的一份
const record = () => { try { return JSON.parse(readFileSync(join(data, "update.json"), "utf8")); } catch { return {}; } };
const log = () => { try { return readFileSync(join(data, "log.txt"), "utf8"); } catch { return ""; } };

function processes() {
  if (windows) {
    const text = run("powershell", ["-NoProfile", "-NonInteractive", "-Command", "Get-CimInstance Win32_Process | Select-Object Name,ProcessId,ParentProcessId,CommandLine | ConvertTo-Json -Compress"], { maxBuffer: 64 << 20 });
    return JSON.parse(text).map((item) => ({ name: item.Name, pid: item.ProcessId, parent: item.ParentProcessId, command: item.CommandLine ?? "" }));
  }
  return readdirSync("/proc").filter((name) => /^\d+$/.test(name)).flatMap((pid) => {
    try { return [{ name: basename(readlinkSync(`/proc/${pid}/exe`)), pid: Number(pid), command: readFileSync(`/proc/${pid}/cmdline`, "utf8").replaceAll("\0", " ") }]; } catch { return []; }
  });
}
/** 正在运行的应用，不含守护进程 */
const running = () => processes().filter((item) => item.name === kind.binary && !item.command.includes("--after-update"));
/** 有窗口才有网页引擎的进程 */
const pages = (pid) => processes().filter((item) => (windows ? item.name === "msedgewebview2.exe" && item.parent === pid : item.name === "WebKitWebProcess"));
// 解开到另一处：AppImage 退出时会删去解开的文件，其中也有正在运行的应用所用的
const aside = mkdtempSync(join(work, "tmp-"));
const version = () => run(program, ["--version"], { env: { ...environment, ...(windows ? {} : { TMPDIR: aside }) } }).trim();
const quit = () => run(program, ["--quit"], { env: { ...environment, ...(windows ? {} : { TMPDIR: aside }) }, timeout: 60_000 });

async function until(met, seconds, text) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(500)) if (await met()) { console.log(`  ${text}`); return; }
  throw new Error(`没有等到：${text}`);
}
async function single(text) {
  let found = [];
  await until(() => (found = running()).length === 1, 60, text);
  return found[0];
}

let failed = false;
try {
  say("安装并运行旧版本");
  if (windows) {
    const setup = join(work, "old-setup.exe");
    writeFileSync(setup, former);
    run(setup, ["/S"], { timeout: 300_000 });
  } else {
    mkdirSync(folder, { recursive: true });
    writeFileSync(program, former);
    chmodSync(program, 0o755);
  }
  check(version() === `Sessions Helper ${OLD}`, `已安装 ${OLD}`);
  const installed = digest(readFileSync(program)), same = () => digest(readFileSync(program)) === installed;
  publish(NEW, fresh, fresh, other);
  const output = openSync(join(work, "app.log"), "a");
  spawn(program, ["--background"], { cwd: work, env: environment, detached: true, stdio: ["ignore", output, output] }).unref();

  say("proof 不符");
  await until(() => seen.filter((path) => path === "/desktop.json").length >= 3, 90, "已多次取得清单");
  const { pid } = await single("旧版本在运行");
  check(downloads() === 0 && log().includes("Proof"), "没有下载，日志写明原因");

  say("文件与清单不符");
  const altered = Buffer.from(fresh);
  altered[altered.length >> 1] ^= 1;
  publish("0.0.2", fresh, altered);
  await until(() => record().failure?.version === "0.0.2", 90, "已拒绝");
  check(downloads() === 1 && record().failure.problem === "package" && !record().pending, "下载后核对不符，记下原因");
  check((await single("仍为一个进程")).pid === pid && same(), "旧版本照常运行，程序没有改动");

  say("不能运行的新版本");
  // Windows：不是安装程序，随即退出；Linux：带有 AppImage 标记的 true
  const broken = windows ? readFileSync(join(process.env.SYSTEMROOT, "System32", "where.exe")) : Buffer.from(readFileSync("/bin/true"));
  if (!windows) broken.write("AI\x02", 8, "latin1");
  publish("0.0.3", broken);
  // Windows 上等候安装程序的时限为三分钟；它已经结束的，不等到那时
  await until(() => record().failure?.version === "0.0.3", 120, "已换上，又退回");
  check(record().failure.problem === (windows ? "installer" : "launch") && same(), "程序与原来的相同，记下原因");
  const back = await single("旧版本重新运行");
  check(back.pid !== pid && back.command.includes("--background") && version() === `Sessions Helper ${OLD}`, "在后台运行，版本不变");

  say("更新到刚建立的安装包");
  publish(NEW, fresh);
  await until(() => record().installed?.version === NEW && !record().pending && !record().failure, 300, "新版本已确认能够运行");
  const now = await single("只有一个进程");
  check(now.pid !== back.pid && now.command.includes("--background") && pages(now.pid).length === 0, "在后台重新启动，没有打开窗口");
  check(version() === `Sessions Helper ${NEW}` && (windows || digest(readFileSync(program)) === digest(fresh)), `版本为 ${NEW}`);
  await until(() => !processes().some((item) => item.command.includes("--after-update")), 60, "守护进程已离开");
  quit();
  await until(() => running().length === 0, 20, "已退出");
} catch (error) {
  failed = true;
  console.error(`::error::${String(error.message).split("\n")[0]}`);
  console.error(error);
  for (const [name, text] of [["update.json", JSON.stringify(record(), null, 1)], ["log.txt", log().slice(-6000)], ["请求", seen.slice(-20).join(" ")], ["进程", processes().filter((item) => item.command.includes("sessions-helper")).map((item) => `${item.pid} ${item.command}`).join("\n")]]) console.error(`\n${name}\n${text}`);
} finally {
  for (const { pid } of processes().filter((item) => item.name === kind.binary)) try { process.kill(pid, "SIGKILL"); } catch { /* 已退出 */ }
  server.close();
  server.closeAllConnections();
  if (windows && existsSync(join(folder, "uninstall.exe"))) { spawnSync(join(folder, "uninstall.exe"), ["/S"]); await sleep(5000); }
  try { rmSync(work, { recursive: true, force: true }); } catch { /* 仍被占用，机器用后即弃 */ }
}
process.exit(failed ? 1 : 0);
