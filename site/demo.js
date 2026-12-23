// 介绍页的演示。判定泄漏的规则与应用相同（Sources/Live/Watchdog.swift 的 leak）。

/** 持续增长：增幅达到设定值，全程几乎没有回落，后段没有放缓。points 为 [分钟, GB]，返回增长前后的数值与预计用尽的分钟数 */
function leak(points, available = Infinity) {
  const last = points.at(-1);
  if (!last) return null;
  for (const span of [5, 10, 20, 30]) {
    const window = points.filter(([at]) => last[0] - at <= span), first = window[0];
    if (window.length < 8 || last[0] - first[0] < span * 0.9) continue;
    const from = first[1], growth = last[1] - from;
    if (growth < 1 || growth < from * 0.5) continue;
    let peak = 0, fall = 0;
    for (const [, memory] of window) { peak = Math.max(peak, memory); fall = Math.max(fall, peak - memory); }
    if (fall > growth * 0.1) continue;
    const third = (last[0] - first[0]) / 3, level = (part) => window.findLast(([at]) => at - first[0] <= third * part + 1e-3)[1];
    const steps = [level(1) - from, level(2) - level(1), last[1] - level(2)];
    if (steps.some((step) => step < growth * 0.15)) continue;
    return { from, to: last[1], left: available / (steps[2] / third) };
  }
  return null;
}

/** 四种走势，横轴为五分钟 */
const curves = {
  compile: (t) => 0.4 + 2.9 * Math.min(1, t / 2.4) ** 0.8 + 0.05 * Math.sin(t * 9),
  gc: (t) => 0.7 + t * 0.12 + 1.5 * ((t * 0.9) % 1),
  load: (t) => 0.4 + 3 * (1 - Math.exp(-t * 0.8)),
  leak: (t) => 0.4 + 0.62 * t + 0.03 * Math.sin(t * 7),
};
const trace = (curve) => Array.from({ length: 31 }, (_, at) => [at / 6, curve(at / 6)]);

/** 一台 24 GB 内存的电脑：node 自第一分钟起泄漏。每个采样为 [分钟, 系统, 其余会话, node] */
const TOTAL = 24, STEP = 1 / 6;
const wave = (t, a, b) => (Math.sin(t * a) + Math.sin(t * a * 2.3 + 1) * 0.5) * b;
const base = (t) => [9 + wave(t, 0.8, 0.05), 3.6 + wave(t, 1.7, 0.05)];
/** 推进一个采样。act 为 grow、pause 或 end */
function next(row, act) {
  const t = row[0] + STEP, rest = base(t);
  const node = act === "grow" ? (row[3] || 0.4) + 1.12 * STEP + Math.sin(t * 11) * 0.02 : act === "end" ? Math.max(0, row[3] * 0.72 - 0.03) : row[3];
  return [t, ...rest, Math.min(node, TOTAL - rest[0] - rest[1])];
}
/** 自动暂停的全过程；found 为判定为泄漏的时刻 */
function run() {
  const rows = [[0, ...base(0), 0]];
  let found = null;
  while (rows.at(-1)[0] < 10) {
    const row = rows.at(-1);
    if (!found && row[0] >= 1) {
      const result = leak(rows.filter((each) => each[3] > 0).map((each) => [each[0], each[3]]), TOTAL - row[1] - row[2] - row[3]);
      // 预计 15 分钟内用尽时才暂停
      if (result && result.left <= 15) found = { at: row[0], ...result };
    }
    rows.push(row[0] < 1 ? [row[0] + STEP, ...base(row[0] + STEP), 0] : next(row, found ? "pause" : "grow"));
  }
  return { rows, found };
}

if (typeof document !== "undefined") {
  const text = JSON.parse(document.getElementById("text").textContent), fill = (line, values) => line.replace(/\{(\w+)\}/g, (_, key) => values[key]);
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches, byId = (id) => document.getElementById(id);
  const svg = (name, attributes = {}, inner) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", name);
    for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
    if (inner !== undefined) node.textContent = inner;
    return node;
  };

  // 下载按钮指向当前所用的系统
  const agent = navigator.userAgent, touch = /iPhone|iPad|Android/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);
  const system = touch ? "" : /Windows/.test(agent) ? "windows" : /Mac/.test(agent) ? "mac" : /Linux/.test(agent) ? "linux" : "";
  const mine = system && document.querySelector(`[data-system="${system}"]`);
  if (mine) {
    mine.classList.add("mine");
    const button = byId("hero-get");
    button.href = mine.querySelector(".pill").href;
    button.setAttribute("download", "");
    button.textContent = fill(text.heroGet, { system: text.systems[system][0] });
  }

  for (const node of document.querySelectorAll("[data-curve]")) {
    const points = trace(curves[node.dataset.curve]), line = points.map(([t, memory], at) => `${at ? "L" : "M"}${(t * 40).toFixed(1)} ${(104 - (memory / 3.8) * 96).toFixed(1)}`).join("");
    const picture = svg("svg", { viewBox: "0 0 200 104", preserveAspectRatio: "none", "aria-hidden": "true" });
    picture.append(svg("path", { d: `${line}L200 104L0 104Z`, class: "area" }), svg("path", { d: line, class: "line" }));
    node.append(picture);
  }

  // 演示：滚动的位置对应时间，末尾可以亲自选择
  const story = byId("performance"), chart = story.querySelector("svg"), captions = [...story.querySelectorAll(".captions > div")], toast = byId("toast"), choice = story.querySelector(".choice"), after = byId("after");
  const { rows, found } = run(), START = 1 + STEP;
  toast.querySelector("p").textContent = fill(text.toast, { to: `${found.to.toFixed(1)} GB` });
  /** 滚动的比例 → 分钟 */
  const stops = [[0, 0.6], [0.04, START], [0.27, 1 + (found.at - 1) * 0.55], [0.5, found.at], [0.74, found.at + 1.6], [1, found.at + 2.4]];
  const minute = (p) => { const at = Math.max(1, stops.findIndex(([edge]) => p <= edge)), [a, b] = [stops[at - 1], stops[at]]; return a[1] + ((p - a[0]) / (b[0] - a[0])) * (b[1] - a[1]); };
  let live = null, shown = "", size = { width: 0, height: 0 };

  function draw(list, t) {
    const { width, height } = size;
    if (!width) return;
    // 当前时刻总在画面的三分之二处，过去的向左延伸
    const span = Math.max(found.at + 2.4, t), right = width * (width < 700 ? 0.6 : 0.64), x = (at) => (at / span) * right, y = (memory) => height - (memory / 27) * (height - 10);
    let end = list.findIndex((row) => row[0] > t);
    if (end < 0) end = list.length;
    const past = list.slice(0, Math.max(1, end)), later = list[end], last = past.at(-1);
    // 两个采样之间按比例补一个，滚动时连续
    if (later) { const part = (t - last[0]) / (later[0] - last[0]); past.push(last.map((value, at) => value + (later[at] - value) * part)); }
    const tip = past.at(-1), edgeOf = (count) => past.map((row) => `${x(row[0]).toFixed(1)} ${y(row.slice(1, count + 1).reduce((sum, value) => sum + value, 0)).toFixed(1)}`);
    const levels = [past.map((row) => `${x(row[0]).toFixed(1)} ${height}`), edgeOf(1), edgeOf(2), edgeOf(3)];
    const layer = (name, at) => svg("path", { class: `layer ${name}`, d: `M${levels[at].join("L")}L${[...levels[at - 1]].reverse().join("L")}Z` });
    const gradient = svg("linearGradient", { id: "hot", x1: 0, y1: 0, x2: 0, y2: 1 });
    gradient.append(svg("stop", { offset: 0, "stop-color": "#ff5fae", "stop-opacity": 0.85 }), svg("stop", { offset: 1, "stop-color": "#a32a6b", "stop-opacity": 0.55 }));
    const parts = [gradient, layer("system", 1), layer("others", 2), layer("node", 3), svg("path", { class: "limit", d: `M0 ${y(TOTAL)}H${width}` }), svg("text", { class: "limit-text", x: width - 20, y: y(TOTAL) - 10, "text-anchor": "end" }, text.limit)];
    const hot = levels[3].filter((_, at) => past[at][3] > 0.02), margin = Math.max(20, width * 0.03);
    if (hot.length > 1) parts.push(svg("path", { class: "edge", d: `M${hot.join("L")}` }));
    parts.push(svg("text", { x: margin, y: y(4.5) }, text.system), svg("text", { x: margin, y: y(tip[1] + tip[2] / 2) + 5 }, text.others));
    if (tip[3] > 0.02) {
      const [left, top] = [x(tip[0]), y(tip[1] + tip[2] + tip[3])], letters = Math.min(84, Math.max(44, width * 0.06));
      parts.push(svg("circle", { class: "tip", cx: left, cy: top, r: 7 }), svg("text", { class: "size", x: left + 24, y: top + letters * 0.5 }, tip[3].toFixed(1)), svg("text", { class: "unit", x: left + 27, y: top + letters * 0.5 + Math.max(26, letters * 0.42) }, "GB"), svg("text", { class: "whose", x: left + 27, y: top - letters * 0.42 }, text.leaking));
    }
    chart.replaceChildren(...parts);
  }
  function show(step) {
    const key = `${step}${live ? "x" : ""}`;
    if (key === shown) return;
    shown = key;
    captions.forEach((node, at) => { node.classList.toggle("on", at === step); node.classList.toggle("past", at < step); });
    toast.classList.toggle("on", step === 2);
    choice.classList.toggle("on", step === 3);
  }
  function place() {
    const box = story.getBoundingClientRect(), p = still ? 1 : Math.min(1, Math.max(0, -box.top / Math.max(1, box.height - innerHeight)));
    if (live && p < 0.7) reset();
    show(p < 0.26 ? 0 : p < 0.5 ? 1 : p < 0.76 ? 2 : 3);
    if (!live) draw(rows, minute(p));
  }

  /** 选择之后按时间继续，每秒两分钟 */
  function choose(act) {
    const from = minute(1), list = rows.filter((row) => row[0] <= from);
    live = { act, t: list.at(-1)[0], list, before: performance.now() };
    after.textContent = act === "end" ? text.afterEnd : text.afterResume;
    for (const id of ["resume", "end"]) byId(id).hidden = true;
    byId("replay").hidden = false;
    if (still) { while (!done()) push(); draw(live.list, live.t); } else requestAnimationFrame(tick);
  }
  const full = (row) => row[1] + row[2] + row[3] >= TOTAL - 0.01, done = () => (live.act === "end" ? live.list.at(-1)[3] < 0.02 : full(live.list.at(-1)));
  function push() { live.list.push(next(live.list.at(-1), live.act === "end" ? "end" : "grow")); live.t = live.list.at(-1)[0]; if (live.act === "grow" && full(live.list.at(-1))) after.textContent = text.afterFull; }
  function tick(now) {
    if (!live) return;
    const wanted = live.t + ((now - live.before) / 1000) * (live.act === "end" ? 1.2 : 2);
    live.before = now;
    while (live.list.at(-1)[0] < wanted && !done()) { live.list.push(next(live.list.at(-1), live.act)); }
    live.t = Math.min(wanted, live.list.at(-1)[0]);
    draw(live.list, live.t);
    if (done() && live.t >= live.list.at(-1)[0]) { if (live.act === "grow") after.textContent = text.afterFull; return; }
    requestAnimationFrame(tick);
  }
  function reset() { live = null; after.textContent = ""; for (const id of ["resume", "end"]) byId(id).hidden = false; byId("replay").hidden = true; shown = ""; }
  byId("resume").onclick = () => choose("grow");
  byId("end").onclick = () => choose("end");
  byId("replay").onclick = () => { reset(); place(); };

  let waiting = false;
  const request = () => { if (!waiting) { waiting = true; requestAnimationFrame(() => { waiting = false; place(); }); } };
  new ResizeObserver(([entry]) => { size = entry.contentRect; chart.setAttribute("viewBox", `0 0 ${size.width} ${size.height}`); shown = ""; request(); }).observe(chart);
  // 只在演示进入画面时随滚动更新
  new IntersectionObserver(([entry]) => { (entry.isIntersecting ? addEventListener : removeEventListener)("scroll", request, { passive: true }); request(); }).observe(story);

  // 外观：默认随系统，按钮切换；与系统相同时不再记住，此后仍随系统
  const root = document.documentElement, preferred = matchMedia("(prefers-color-scheme: dark)"), look = byId("look"), dark = () => root.dataset.theme === "dark";
  const paint = (theme) => {
    root.dataset.theme = theme;
    // 图片平时由浏览器依系统选取，与系统不同时改为由此处指定
    for (const source of document.querySelectorAll("source[data-dark]")) source.media = dark() === preferred.matches ? "(prefers-color-scheme: dark)" : dark() ? "all" : "not all";
    look.setAttribute("aria-label", dark() ? text.toLight : text.toDark);
    look.title = look.getAttribute("aria-label");
  };
  look.hidden = false;
  look.onclick = () => {
    const theme = dark() ? "light" : "dark";
    try { if ((theme === "dark") === preferred.matches) localStorage.removeItem("theme"); else localStorage.setItem("theme", theme); } catch { /* 不允许存储的，只在本页有效 */ }
    paint(theme);
    dress();
  };
  preferred.addEventListener("change", () => { let chosen; try { chosen = localStorage.getItem("theme"); } catch { /* 同上 */ } paint(chosen || (preferred.matches ? "dark" : "light")); dress(); });

  // 导航栏的玻璃
  const bar = document.querySelector(".bar"), looks = { day: { tint: "#ffffff", cover: 0.55, saturation: 1.6, shine: 0.95, sheen: 0.35, line: 0.08, shadow: 0.12 }, night: { tint: "#1c1c1e", cover: 0.45, saturation: 1.3, shine: 0.5, sheen: 0.1, line: 0.25, shadow: 0.4 } };
  let glass, night = false;
  // 深色外观，或位于黑色的演示之上时，换成深色
  const dress = () => { const box = story.getBoundingClientRect(), over = dark() || box.top < 38 && box.bottom > 38; if (over === night) return; night = over; bar.classList.toggle("night", night); glass?.update(looks[night ? "night" : "day"]); };
  addEventListener("scroll", dress, { passive: true });
  addEventListener("DOMContentLoaded", () => { if (globalThis.Glass?.supported) glass = Glass.attach(bar, looks[night ? "night" : "day"]); dress(); });
  paint(root.dataset.theme);
  dress();
} else {
  // 由 node site/demo.js 核对：只有最后一种判定为泄漏；演示中确实判定为泄漏并暂停
  const found = Object.fromEntries(Object.entries(curves).map(([name, curve]) => [name, Boolean(leak(trace(curve)))])), demo = run();
  console.log(found, demo.found);
  if (found.compile || found.gc || found.load || !found.leak || !demo.found || demo.rows.at(-1)[3] !== demo.rows.find((row) => row[0] > demo.found.at)[3]) process.exit(1);
}
