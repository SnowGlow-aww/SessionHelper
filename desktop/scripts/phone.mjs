// 以无头浏览器走完手机访问的全程：扫码登记（虚拟认证器）、四个页面、修改设置、通知、退出、登录与移除，另有下载证书的网页。
//
//   PLAYWRIGHT_CORE=<playwright-core 所在的文件夹> node desktop/scripts/phone.mjs [存放截图的文件夹]
//
// 服务是真正的实现（phone::tests::serve），只在 127.0.0.1 监听；浏览器以本机的名称访问，证书按其公钥认可。推送服务与浏览器的订阅为替身，密文由此处另行解开。
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash, webcrypto as crypto, X509Certificate } from "node:crypto";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const { chromium } = await import(process.env.PLAYWRIGHT_CORE ? pathToFileURL(join(process.env.PLAYWRIGHT_CORE, "index.mjs")).href : "playwright-core");
const folder = mkdtempSync(join(tmpdir(), "sessions-helper-phone-")), shots = process.argv[2];
if (shots) mkdirSync(shots, { recursive: true });
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

const service = spawn("cargo", ["test", "--locked", "--lib", "phone::tests::serve", "--", "--ignored", "--nocapture"], { cwd: join(dirname(fileURLToPath(import.meta.url)), "../src-tauri"), env: { ...process.env, SESSIONS_HELPER_PHONE: folder }, stdio: ["ignore", "ignore", "pipe"] });
let said = "", ended = false;
service.stderr.on("data", (data) => (said += data)); service.on("exit", () => (ended = true));

const read = () => { try { return JSON.parse(readFileSync(join(folder, "state.json"), "utf8")); } catch { return null; } };
async function until(test, what) {
  for (let i = 0; i < 100; i++) { const now = read(); if (now && (await test(now))) return now; await wait(50); }
  assert.fail(`没有等到：${what}`);
}
let sent = 0;
async function order(command) { appendFileSync(join(folder, "commands"), command + "\n"); sent++; return until((now) => now.done >= sent, command); }

let browser;
try {
  while (!existsSync(join(folder, "state.json"))) { assert(!ended, said); await wait(200); }
  const first = await until((now) => now.state.status === "running", "开始监听"), { host, address } = first.state;
  const spki = createHash("sha256").update(new X509Certificate(Buffer.from(first.leaves[0].certificate, "base64url")).publicKey.export({ type: "spki", format: "der" })).digest("base64");
  browser = await chromium.launch({ channel: process.env.CHROMIUM ? undefined : "chrome", executablePath: process.env.CHROMIUM, headless: true, args: [`--host-resolver-rules=MAP ${host} 127.0.0.1, MAP * ~NOTFOUND`, `--ignore-certificate-errors-spki-list=${spki}`, "--mute-audio"] });
  const device = { viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true, userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1" };
  const problems = [];

  async function phone(locale, colorScheme) {
    const context = await browser.newContext({ ...device, locale, colorScheme, permissions: ["notifications"] });
    // 浏览器的订阅须连接推送服务，以替身代之；密钥是真的，留在页面外解密
    const pair = await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"]), auth = crypto.getRandomValues(new Uint8Array(16));
    const keys = { p256dh: Buffer.from(await crypto.subtle.exportKey("raw", pair.publicKey)).toString("base64url"), auth: Buffer.from(auth).toString("base64url"), endpoint: "https://fcm.googleapis.com/fcm/send/" + crypto.randomUUID() };
    await context.addInitScript((keys) => {
      let current = null;
      PushManager.prototype.getSubscription = async () => current;
      PushManager.prototype.subscribe = async ({ applicationServerKey }) => (current = { endpoint: keys.endpoint, options: { applicationServerKey }, toJSON: () => ({ endpoint: keys.endpoint, keys }), unsubscribe: async () => { current = null; return true; } });
    }, keys);
    const page = await context.newPage();
    page.on("console", (line) => { if (["error", "warning"].includes(line.type()) && !/WebGL|GPU stall|401 \(Unauthorized\)|pubKeyCredParams/.test(line.text())) problems.push(line.text()); });
    page.on("pageerror", (error) => problems.push(error.stack));
    const cdp = await context.newCDPSession(page);
    await cdp.send("WebAuthn.enable");
    await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
    return { context, page, open: (path) => decrypt(JSON.parse(readFileSync(join(folder, path), "utf8")), pair, auth, keys), cdp };
  }
  const shot = async (page, name) => { if (shots) { await wait(700); await page.screenshot({ path: join(shots, name + ".png") }); } };
  const tab = async (page, name) => { await page.locator("nav.tabs button", { hasText: name }).click(); await wait(500); };
  const heading = (page) => page.locator("main.page:not(.leaving) h1").innerText();

  // 尚未添加手机
  const { page, open } = await phone("zh-CN", "light");
  await page.goto(address);
  await page.getByText("尚未添加手机").waitFor();
  assert.equal(await page.evaluate(() => isSecureContext && location.protocol), "https:");

  // 扫码登记：口令在地址的片段中，读取后即去掉
  const pairing = (await order("pair")).state.pairing;
  await page.goto(pairing.code.text);
  await page.reload();
  await page.goto("about:blank"); await page.goto(pairing.code.text);
  await page.getByRole("button", { name: "创建通行密钥" }).click();
  await page.locator("nav.tabs").waitFor();
  assert.equal(await page.evaluate(() => location.hash), "");
  let now = await until((now) => now.state.devices.length === 1 && !now.state.pairing, "添加成功");
  assert.equal(now.state.justAdded.name, "iPhone");

  await page.getByText("修复分页边界").first().waitFor();
  assert.deepEqual([await heading(page), await page.locator("[data-id=waiting] h2 .num").innerText()], ["会话", "1"]);
  await shot(page, "sessions");
  await tab(page, "性能");
  await page.getByText("本机 32.0 GB").waitFor();
  await page.getByText("各会话").waitFor();
  await shot(page, "performance");
  await tab(page, "用量");
  await page.locator("[data-id=trend]").waitFor();
  await page.locator("button.range").click();
  await page.getByRole("menuitemradio", { name: "近 7 天" }).click();
  // 与原版的应答相同：六项指标、Token 的构成与各模型的占比
  const week = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../fixtures/phone/usage-week-tokens.json"), "utf8"));
  await page.locator('[data-key="metric/cost"]').getByText(week.tiles[1].value).waitFor();
  assert.deepEqual(await page.locator("dl.parts dd").allInnerTexts(), week.parts.map(([, value]) => value));
  assert.deepEqual((await page.locator(".models .money").allInnerTexts()).length, week.models.length);
  await shot(page, "usage");

  // 设置：由清单绘制，更改随即写入
  await tab(page, "设置");
  await page.getByText("外观", { exact: true }).waitFor();
  assert.equal(await page.getByText("托盘", { exact: true }).count(), 1);
  await shot(page, "settings");
  const section = (name) => page.locator(`main.page:not(.leaving) [data-key="section/${name}"]`);
  await section("alerts").click();
  const toggle = page.locator('main.page:not(.leaving) [data-key="alerts.question"]');
  await toggle.waitFor();
  const before = (await until(() => true, "设置")).app.alerts.question;
  await toggle.click();
  await until((now) => now.app.alerts.question === !before, "开关写入设置");
  await shot(page, "settings-alerts");
  await page.locator("button.back").click(); await wait(600);
  await section("appearance").click();
  await page.locator('main.page:not(.leaving) [data-key="appearance.theme/paper"]').waitFor();
  const ground = () => page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--ground").trim());
  const old = await ground();
  await page.locator('main.page:not(.leaving) [data-key="appearance.theme/paper"]').click();
  await until((now) => now.app.appearance.theme === "paper", "主题写入设置");
  for (let i = 0; i < 60 && (await ground()) === old; i++) await wait(100);
  assert.notEqual(await ground(), old, "页面随即换用新的颜色");
  await shot(page, "settings-theme");
  // 自选图片：由页面缩小后上传，图标随之改变
  const file = page.locator('main.page:not(.leaving) input[type="file"]').first();
  if (await file.count()) {
    await file.setInputFiles(join(dirname(fileURLToPath(import.meta.url)), "../../phone/icon-512.png"));
    await until((now) => Object.values(now.app.appearance.icons).some((icon) => icon.length > 100), "图片写入设置");
  } else problems.push("设置中没有选取图片的控件");
  await page.locator("button.back").click(); await wait(600);

  // 通知：登录时已授权的随即订阅；关闭后再开启，测试，与由电脑发出的一条。密文以浏览器的私钥解开
  await section("push").click();
  for (const on of [false, true]) {
    await page.locator('[data-key="push"]').click();
    await until((now) => now.state.devices[0].receives === on, on ? "订阅" : "取消订阅");
    await page.locator(`[data-key="push"][aria-checked="${on}"]`).waitFor(); await wait(500);
  }
  await page.getByText("发送测试通知").click();
  await page.getByText("已发送").waitFor();
  assert.equal((await open("push-1.json")).notification.title, "测试通知");
  await order("notify"); await wait(300);
  const notice = await open("push-2.json");
  assert.deepEqual([notice.web_push, notice.notification.title, notice.notification.navigate], [8030, "会话等待处理", `${address}/?open=3`]);
  await shot(page, "settings-push");
  // 点按通知后打开对应的会话
  await page.goto(notice.notification.navigate);
  await page.locator('[data-session="3"].flash').waitFor();

  // 不允许更改时，页面只能查看
  await order("lock");
  await tab(page, "设置");
  await section("alerts").click();
  await page.locator("main.page:not(.leaving)").getByText("仅可查看").first().waitFor(); await wait(600);
  await page.locator("button.back").click(); await wait(600);

  // 退出后再以通行密钥登录
  await page.getByRole("button", { name: "退出登录" }).click();
  await page.getByRole("button", { name: "用通行密钥登录" }).click();
  await page.locator("nav.tabs").waitFor();
  await until((now) => now.state.devices[0].lastUsed > now.state.devices[0].added, "登录");
  // 移除后立即失效
  await order("remove");
  await page.getByText("尚未添加手机").waitFor();
  await page.context().close();

  // 英文与深色
  const english = await phone("en-US", "dark");
  await english.page.goto((await order("pair")).state.pairing.code.text);
  await english.page.getByRole("button", { name: "Create Passkey" }).click();
  await english.page.locator("nav.tabs").waitFor();
  assert.equal(await english.page.evaluate(() => document.documentElement.lang), "en");
  await shot(english.page, "sessions.en");
  await tab(english.page, "Performance"); await shot(english.page, "performance.en");
  await tab(english.page, "Settings"); await shot(english.page, "settings.en");
  const chinese = await english.page.evaluate(() => fetch("/api/settings").then((r) => r.text()).then((text) => text.replaceAll("简体中文", "").match(/[\u3400-\u9fff]/g)));
  assert.equal(chinese, null, "英文的清单中没有中文");
  await english.context.close();

  // 下载证书的网页：不加密，只有说明与证书
  await order("pair"); await order("offer");
  now = await until((now) => now.state.offering.status === "running", "提供证书");
  const plain = await browser.newContext({ ...device, locale: "zh-CN" }), guide = await plain.newPage();
  await guide.goto(now.state.offering.code.text);
  await guide.getByText("iPhone 与 iPad").click();
  await guide.getByText(`“${now.state.certificate.name}”`).first().waitFor();
  await guide.getByText("Demo PC").first().waitFor();
  await shot(guide, "certificate");
  const [download] = await Promise.all([guide.waitForEvent("download"), guide.getByText("下载证书", { exact: true }).click()]);
  assert.deepEqual(readFileSync(await download.path()), Buffer.from(now.root, "base64url"));
  assert.equal(new X509Certificate(Buffer.from(now.root, "base64url")).fingerprint256.replaceAll(":", " "), now.state.certificate.fingerprint);

  assert.deepEqual(problems, [], "页面没有报错");
  console.log("手机访问的全程已走完");
} catch (error) {
  for (const [i, page] of (browser?.contexts() ?? []).flatMap((context) => context.pages()).entries()) if (shots) await page.screenshot({ path: join(shots, `failed-${i}.png`) }).catch(() => {});
  console.error(error, "\n", said.slice(-2000));
  process.exitCode = 1;
} finally {
  await browser?.close();
  if (!ended) { appendFileSync(join(folder, "commands"), "stop\n"); for (let i = 0; i < 20 && !ended; i++) await wait(100); service.kill(); }
  rmSync(folder, { recursive: true, force: true });
}

/// RFC 8291 与 8188，以 WebCrypto 另行实现
async function decrypt({ body }, pair, auth, { p256dh }) {
  const data = Buffer.from(body, "base64url"), salt = data.subarray(0, 16), sender = data.subarray(21, 86), utf8 = (text) => new TextEncoder().encode(text);
  const shared = await crypto.subtle.deriveBits({ name: "ECDH", public: await crypto.subtle.importKey("raw", sender, { name: "ECDH", namedCurve: "P-256" }, false, []) }, pair.privateKey, 256);
  const derive = async (input, salt, info, length) => crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt, info }, await crypto.subtle.importKey("raw", input, "HKDF", false, ["deriveBits"]), length * 8);
  const input = await derive(shared, auth, Buffer.concat([utf8("WebPush: info\0"), Buffer.from(p256dh, "base64url"), sender]), 32);
  const key = await crypto.subtle.importKey("raw", await derive(input, salt, utf8("Content-Encoding: aes128gcm\0"), 16), "AES-GCM", false, ["decrypt"]);
  const plain = Buffer.from(await crypto.subtle.decrypt({ name: "AES-GCM", iv: await derive(input, salt, utf8("Content-Encoding: nonce\0"), 12) }, key, data.subarray(86)));
  assert.equal(plain.at(-1), 2);
  return JSON.parse(plain.subarray(0, -1));
}
