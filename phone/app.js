"use strict";
// Sessions Helper 的手机页面。所有文字都以文本节点写入，不拼接 HTML。
// 工具类页面：各项参数直接列出，以分栏对齐保持整齐；逐个代理、逐个进程的内容在点按后就地展开。

const app = document.getElementById("app");
const state = { tab: "sessions", section: null, range: "today", metric: "tokens", custom: null, open: new Set(), data: {}, picked: null, trouble: "", push: "" };
try { Object.assign(state, JSON.parse(localStorage.getItem("view") || "{}")); } catch { /* 沿用默认 */ }
const remember = () => { try { localStorage.setItem("view", JSON.stringify({ tab: state.tab, range: state.range, metric: state.metric, custom: state.custom })); } catch { /* 记不住也不影响使用 */ } };

// 文字与时间：更换语言时只需改动此处。译文可写作 { one, other }，按 n 选取；{device} 为所连接的电脑，由 /strings.js 给出

function T(text, values) {
  let found = window.STRINGS?.[text] ?? text;
  if (typeof found === "object") found = values?.n === 1 ? found.one : found.other;
  return found?.replace(/\{(\w+)\}/g, (all, name) => values?.[name] ?? (name === "device" ? window.DEVICE : null) ?? all);
}
const language = document.documentElement.lang || "zh-Hans";
let skew = 0;
function elapsed(since) {
  const t = Math.max(0, Math.floor(Date.now() / 1000 + skew - since));
  if (t < 60) return T("不足 1 分");
  if (t < 3600) return T("{n} 分", { n: Math.floor(t / 60) });
  if (t < 86400) { const m = Math.floor((t % 3600) / 60), n = Math.floor(t / 3600); return m ? T("{n} 时 {m} 分", { n, m }) : T("{n} 时", { n }); }
  return T("{n} 天", { n: Math.floor(t / 86400) });
}
const moment = (at) => new Date(at * 1000).toLocaleString(language, { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });
const grouped = (value) => Number(value).toLocaleString(language, { maximumFractionDigits: 6 });

// 元素

const SVG = "http://www.w3.org/2000/svg";
function put(node, props, children) {
  for (const [key, value] of Object.entries(props || {})) {
    if (value == null || value === false) continue;
    if (key === "on") for (const [name, work] of Object.entries(value)) node.addEventListener(name, work);
    else if (key === "vars") for (const [name, v] of Object.entries(value)) v != null && node.style.setProperty(name, v);
    else node.setAttribute(key, value === true ? "" : value);
  }
  node.append(...children.flat(Infinity).filter((c) => c != null && c !== false).map((c) => (c instanceof Node ? c : String(c))));
  return node;
}
const h = (tag, props, ...children) => put(document.createElement(tag), props, children);
const s = (tag, props, ...children) => put(document.createElementNS(SVG, tag), props, children);
const button = (props, ...children) => h("button", { type: "button", ...props }, ...children);

const glyphs = {
  sessions: ["M4 7a3 3 0 0 1 3-3h7a3 3 0 0 1 3 3v3.6a3 3 0 0 1-3 3H9.2L5.6 16.4a.5.5 0 0 1-.8-.4v-3.1A3 3 0 0 1 4 10.600z", "M20 10.200a3 3 0 0 1 .8 2v2.900a3 3 0 0 1-1 2.200v2.500a.5.5 0 0 1-.8.4L15.600 18H12"],
  performance: ["M4.500 17a8.500 8.500 0 1 1 15 0", "M12 14l3.500-4.500"],
  usage: ["M5.200 13.500v5.700", "M12 4.800v14.400", "M18.800 9.200v10"],
  settings: ["M4 8h7.500", "M17.500 8H20", "M4 16h2.500", "M12.500 16H20", "M14.500 5a3 3 0 1 1 0 6 3 3 0 0 1 0-6z", "M9.500 13a3 3 0 1 1 0 6 3 3 0 0 1 0-6z"],
  back: ["M14.500 5.500L8 12l6.500 6.500"],
  leave: ["M14 4.500h3.500a2.500 2.500 0 0 1 2.500 2.500v10a2.500 2.500 0 0 1-2.500 2.500H14", "M9.500 8.200L5.700 12l3.800 3.800", "M6 12h9"],
  phone: ["M8.500 3h7a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M10.800 18.200h2.400"],
  appearance: ["M12 4a8 8 0 1 1 0 16 8 8 0 0 1 0-16z", "M12 4a8 8 0 0 1 0 16z"],
  menuBar: ["M6 5h12a2.500 2.500 0 0 1 2.500 2.500v9A2.500 2.500 0 0 1 18 19H6a2.500 2.500 0 0 1-2.500-2.500v-9A2.500 2.500 0 0 1 6 5z", "M3.500 9h17", "M14.500 7h3"],
  panel: ["M7 4h10a2.500 2.500 0 0 1 2.500 2.500v11A2.500 2.500 0 0 1 17 20H7a2.500 2.500 0 0 1-2.500-2.500v-11A2.500 2.500 0 0 1 7 4z", "M8 8.500h8", "M8 12h8", "M8 15.500h4.500"],
  alerts: ["M12 4a5.500 5.500 0 0 1 5.500 5.500c0 3.800 1.500 5 2 5.800.3.500 0 1.200-.7 1.200H5.200c-.7 0-1-.7-.7-1.200.500-.8 2-2 2-5.800A5.500 5.500 0 0 1 12 4z", "M10 19.500a2.200 2.200 0 0 0 4 0"],
  watch: ["M4.500 17a8.500 8.500 0 1 1 15 0", "M12 14l3.500-4.500"],
  backups: ["M4.500 12a7.500 7.500 0 1 1 2.300 5.400", "M4 18.200l2.600-1 .7 2.700", "M12 8v4.300l2.800 1.700"],
  fold: ["M7 10l5 5 5-5"],
  open: ["M8 10l4-4 4 4", "M8 14l4 4 4-4"],
  next: ["M9.500 6.500L15 12l-5.500 5.500"],
  up: ["M12 18.500v-12", "M6.800 11.200L12 6l5.200 5.200"],
  down: ["M12 5.500v12", "M6.800 12.800L12 18l5.200-5.200"],
  plus: ["M12 6v12", "M6 12h12"],
  minus: ["M6 12h12"],
  check: ["M5.500 12.500l4.300 4.300L18.500 8"],
  close: ["M7 7l10 10M17 7L7 17"],
  cloud: ["M7.500 18a4 4 0 0 1-.6-7.950A5.300 5.300 0 0 1 17.200 9.400 4.300 4.300 0 0 1 17 18z"],
  info: ["M12 4a8 8 0 1 1 0 16 8 8 0 0 1 0-16z", "M12 11.300v4.200", "M12 8.300v.01"],
};
const glyph = (name) => s("svg", { class: `glyph g-${name}`, viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", "stroke-width": 1.7, "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true" }, (glyphs[name] || glyphs.settings).map((d) => s("path", { d })));

/// 图标：picture 自带底色与外形，满幅显示；mono 在深色下反色；color 为彩色线条图标
const mark = (x) => h("span", { class: `mark ${x.look || "color"}` }, h("img", { src: `/icons/${encodeURIComponent(x.tool)}?v=${encodeURIComponent(theme || "")}`, alt: x.toolName || "" }));

/// 设置清单没有给出图标样式时，内置图标按名称判断，其余取自最近的数据
const mono = new Set(["codex", "opencode", "grokbuild", "copilot", "codebuddy", "qoder"]), looks = {};
const lookOf = (x) => x.look || (x.value === "custom" ? "picture" : x.value === "builtin" ? (mono.has(x.tool) ? "mono" : "color") : looks[x.tool] || "picture");
let dark = 0;
const lookUp = () => { dark = getComputedStyle(document.documentElement).getPropertyValue("--dark").trim() === "1" ? 1 : 0; };
const tone = (color) => (Array.isArray(color) && color[dark]) || "var(--accent)";
const dot = (color) => h("i", { class: "dot", vars: { "--c": tone(color) } });
/// 等待处理与空闲的标记，与运行中的转圈形状不同，不只靠颜色区分
const halt = () => s("svg", { class: "halt", viewBox: "0 0 16 16", "aria-hidden": "true" }, s("circle", { cx: 8, cy: 8, r: 7 }), s("path", { d: "M8 4.500v4M8 11.300v.01" }));
const rest = () => h("i", { class: "dot rest" });
const spinner = () => h("span", { class: "spin", "aria-hidden": "true" }, s("svg", { viewBox: "0 0 18 18", fill: "none", "stroke-width": 2.4, "stroke-linecap": "round", "aria-hidden": "true" }, s("circle", { cx: 9, cy: 9, r: 7 }), s("path", { d: "M9 2a7 7 0 0 1 6.060 10.500" })));
const num = (...text) => h("span", { class: "num" }, text);
const track = (level, alarm) => h("span", { class: `track ${alarm ? "alarm" : ""}`, "aria-hidden": "true" }, h("i", { vars: { "--level": Math.min(1, Math.max(0, level || 0)).toFixed(3) } }));
const timed = (since, form) => (form ? T(form, { time: elapsed(since) }) : elapsed(since));
const clock = (since, form) => since && h("span", { class: "num", "data-since": since, "data-form": form }, timed(since, form));
setInterval(() => document.querySelectorAll("[data-since]").forEach((e) => { const text = timed(+e.dataset.since, e.dataset.form); if (e.textContent !== text) e.textContent = text; }), 5000);
/// 小字的参数：各项之间以间隔分开
const facts = (...list) => h("span", { class: "facts num" }, list.flat(Infinity).filter(Boolean).map((x) => h("span", null, x)));

const still = matchMedia("(prefers-reduced-motion: reduce)");
const spring = "cubic-bezier(.3, 1.35, .5, 1)", glide = "cubic-bezier(.32, .72, 0, 1)";
/// 玻璃只跟随样式表的过渡；以脚本进行的动画由此告知，其间才会接连重取背后的内容
const tell = (node, type) => node.dispatchEvent(new Event(type, { bubbles: true }));
function animate(node, frames, options) {
  if (still.matches || !node) return null;
  const run = node.animate(frames, { easing: glide, ...options });
  tell(node, "transitionrun"); run.addEventListener("finish", () => tell(document.body, "transitionend"));
  return run;
}

/// 玻璃：Glass 存在且可用时叠加真正的折射，否则保持样式表中的外观。离开页面的取下，再次出现时重新接上
const lenses = new Map(), glassy = {
  tabs: { cover: 0.58, blur: 12, edgeBlur: 2.2, depth: 0.42, refraction: 1.9, dark: { cover: 0.5 } },
  popover: { cover: 0.8, blur: 22, edgeBlur: 3, depth: 0.12, refraction: 1.4, zoom: 1, line: 0.14, shadow: 0.2, shadowBlur: 30, dark: { cover: 0.76, line: 0.3, shadow: 0.5 } },
  tip: { cover: 0.7, blur: 12, edgeBlur: 2, zoom: 1, dark: { cover: 0.7 } },
};
function glaze() {
  if (!window.Glass) return;
  try {
    for (const [node, held] of lenses) if (!node.isConnected) { held.forEach((x) => x.detach()); lenses.delete(node); }
    for (const node of app.querySelectorAll("[data-glass]")) {
      if (lenses.has(node)) continue;
      const kind = node.dataset.glass, own = glassy[kind] || {}, held = [window.Glass.attach(node, { tint: "var(--surface)", ...own, dark: { tint: "var(--surface)", ...own.dark } })];
      if (kind === "tabs") held.push(window.Glass.lens(node));
      lenses.set(node, held);
    }
  } catch (error) { console.error(error); }
}

/// 只改动有变化的部分，焦点与进行中的动画得以保留。带 data-id 的按标识对应，带 data-whole 的整个替换
function patch(parent, next) {
  next = next.flat(Infinity).filter(Boolean);
  const known = new Map([...parent.children].filter((e) => e.dataset.id).map((e) => [e.dataset.id, e])), kept = new Set();
  let at = parent.firstChild;
  for (let node of next) {
    const id = node.dataset?.id, was = id ? known.get(id) : at && !at.dataset?.id ? at : null;
    if (was && was !== node && !kept.has(was) && was.nodeName === node.nodeName && (node.dataset?.whole == null || was.isEqualNode(node))) { morph(was, node); node = was; }
    if (node === at) at = at.nextSibling; else parent.insertBefore(node, at);
    kept.add(node);
  }
  for (const node of [...parent.childNodes]) if (!kept.has(node)) node.remove();
}
function morph(was, node) {
  if (was.isEqualNode(node)) return;
  if (was.nodeType !== 1) { was.data = node.data; return; }
  for (const { name, value } of node.attributes) if (name !== "style" && was.getAttribute(name) !== value) was.setAttribute(name, value);
  for (const { name } of [...was.attributes]) if (name !== "style" && !node.hasAttribute(name)) was.removeAttribute(name);
  if (was.style.cssText !== node.style.cssText) was.style.cssText = node.style.cssText;
  patch(was, [...node.childNodes]);
}

/// 就地展开与收起
const closing = new Set();
function fold(id) {
  const find = () => [...screen.node.querySelectorAll("[data-fold]")].find((e) => e.dataset.fold === id);
  // 其下的内容随之移动，因此以整页告知玻璃
  const run = (node, frames, options) => { const own = animate(node, frames, options); if (own) animate(screen.body, [{ outlineColor: "transparent" }, { outlineColor: "transparent" }], options); return own; };
  if (closing.has(id)) return;
  if (!state.open.has(id)) {
    state.open.add(id); draw();
    // 设置中的节点收起后仍保留，收起的动画也还停在末尾，须先撤去
    const node = find(); node?.getAnimations().forEach((old) => old.cancel()); if (node) run(node, [{ height: 0, opacity: 0 }, { height: `${node.offsetHeight}px`, opacity: 1 }], { duration: 340 });
    return;
  }
  const node = find(), done = () => { closing.delete(id); state.open.delete(id); draw(); };
  closing.add(id); [...screen.node.querySelectorAll("[data-key]")].find((e) => e.dataset.key === id)?.setAttribute("aria-expanded", "false");
  const own = node && run(node, [{ height: `${node.offsetHeight}px`, opacity: 1 }, { height: 0, opacity: 0 }], { duration: 260, fill: "forwards" });
  if (own) own.onfinish = done; else done();
}
/// 可点开的一行：左为名称与其下的参数，右为数值；没有数值时为箭头
function row(kind, id, lead, name, right, inside, more, under) {
  const open = state.open.has(id);
  return h("div", { class: `${kind} ${open ? "open" : ""}`, "data-id": id, ...more },
    button({ "data-key": id, "aria-expanded": String(open), on: { click: () => fold(id) } }, h("span", { class: "main" }, lead, h("span", { class: "name" }, name), glyph("fold"), right && h("span", { class: "right" }, right)), under),
    open && h("div", { class: "fold", "data-fold": id }, inside()));
}
/// 宽屏（平板与电脑）上分为左右两栏；手机上各组依次排列。wide 与样式表中的宽度一致
const wide = matchMedia("(min-width: 800px)"), columns = (...sides) => sides.map((list, i) => h("div", { class: "column", "data-id": `column/${i}` }, list));
const paper = (id, ...children) => h("section", { class: "paper", "data-id": id }, children);
/// 带标题的一组：标题在卡片之外，右侧为数量或单位
const group = (id, title, count, ...children) => h("section", { class: "part", "data-id": id }, h("h2", null, h("span", null, title), count != null && h("span", { class: "num" }, count)), h("div", { class: `paper ${id}` }, children));
/// 模型、强度与数量；同一模型的颜色处处一致
const crew = (uses) => uses.length > 0 && h("span", { class: "crew num" }, uses.map((u) => h("span", null, dot(u.color), [u.model, u.effort].filter(Boolean).join(" "), h("b", null, `× ${u.count}`))));
function tally(agents) {
  const all = new Map(); for (const a of agents) { const key = `${a.model}/${a.effort}`; if (!all.has(key)) all.set(key, { model: a.model, effort: a.effort, color: a.color, count: 0 }); all.get(key).count += 1; }
  return [...all.values()].sort((a, b) => b.count - a.count);
}

// 会话

/// 已结束的代理：完成为对勾，失败与受限为警示色的叉
const ending = (outcome) => h("span", { class: `end ${outcome}`, role: "img", "aria-label": T(outcome === "done" ? "已完成" : outcome === "failed" ? "失败" : "受限") }, glyph(outcome === "done" ? "check" : "close"));
const agent = (key, a) => h("div", { class: `leaf ${a.outcome ? "over" : ""}`, "data-id": `${key}/${a.id}`, vars: { "--depth": Math.min(a.depth || 0, 4) || null } },
  h("div", { class: "main" }, a.outcome ? ending(a.outcome) : dot(a.color), h("span", { class: "name" }, a.title), h("span", { class: "right num" }, a.outcome ? [a.outcome !== "done" && T(a.outcome === "failed" ? "失败" : "受限"), a.took] : clock(a.since) || T("运行中"))), facts(a.model, a.effort, !a.title.startsWith(a.phase) && a.phase, a.quiet && h("span", { class: "warn" }, T("{time}无输出", { time: a.quiet }))));
/// 代理很多时先列出几个
function crowd(key, agents) {
  const id = `${key}/rest`, open = state.open.has(id), many = agents.length > 7;
  return [(many ? agents.slice(0, 5) : agents).map((a) => agent(key, a)), many && row("leaf", id, null, T("其余 {n} 个", { n: agents.length - 5 }), null, () => agents.slice(5).map((a) => agent(key, a)))];
}
const ended = (w) => w.finished + w.failed + w.limited;
/// 一个 workflow 的进度，常驻于会话之下
const progress = (w) => h("span", { class: "flow" }, h("span", { class: "main" }, h("span", { class: "name" }, w.name), h("span", { class: "right num", "aria-label": T("已结束 {done} 个，共 {total} 个", { done: ended(w), total: ended(w) + w.running }) }, w.failed > 0 && h("span", { class: "warn" }, T("失败 {n}", { n: w.failed })), w.limited > 0 && h("span", { class: "warn" }, T("受限 {n}", { n: w.limited })), clock(w.since), `${ended(w)} / ${ended(w) + w.running}`)), track(ended(w) / Math.max(1, ended(w) + w.running)), crew(w.uses?.length ? w.uses : tally(w.agents.filter((a) => !a.outcome))));
/// 正在运行的在前，已结束的在后，最近结束的在先
const workflow = (w, titled) => [titled && h("p", { class: "caption" }, w.name), crowd(w.id, [...w.agents.filter((a) => !a.outcome), ...w.agents.filter((a) => a.outcome).reverse()])];
const cloud = (c) => h("div", { class: "leaf" }, h("a", { href: c.link || null, rel: "noreferrer", target: "_blank" }, glyph("cloud"), h("span", { class: "name" }, c.title), h("span", { class: "right" }, T(c.label || "云端"))));

/// 只用一种工具时，图标没有区分的作用，不显示
let mixed = false;
function session(x) {
  const id = `s/${x.id}`, waits = x.state === "waiting", busy = !waits && x.state !== "idle", nothing = !x.agents.length && !x.cloud.length && !x.workflows.some((w) => w.agents.length);
  const under = [facts(x.model, x.effort, x.ultracode && "Ultracode", x.state === "background" && !x.commands && T(x.label), x.commands > 0 && T("后台命令 {n} 个", { n: x.commands }), x.cloud.length > 0 && T("云端 {n} 个", { n: x.cloud.length }), waits && clock(x.since, "已等待 {time}")), crew(tally(x.agents)), x.workflows.map(progress)];
  const lead = [busy ? spinner() : waits ? halt() : rest(), mixed && mark(x)], right = waits ? T(x.reason || x.label) : clock(x.since) || T(x.label), look = `item led ${mixed ? "marked" : ""} ${state.flash?.id === x.id ? "flash" : ""}`;
  if (nothing) return h("div", { class: look, "data-id": id, "data-session": x.id }, h("div", { class: "line" }, h("span", { class: "main" }, lead, h("span", { class: "name" }, x.name), h("span", { class: "right" }, right)), under));
  return row(look, id, lead, x.name, right, () => [crowd(id, x.agents), x.workflows.map((w) => workflow(w, x.workflows.length > 1 || x.agents.length > 0)), x.cloud.map(cloud)], { "data-session": x.id }, under);
}

const blank = (text) => h("p", { class: "empty" }, text);
/// 很快便有内容时不必出现
const reading = () => h("p", { class: "empty later" }, T("正在读取…"));

function sessions(d) {
  const waiting = d.sessions.filter((x) => x.state === "waiting"), idle = d.sessions.filter((x) => x.state === "idle"), active = d.sessions.filter((x) => !waiting.includes(x) && !idle.includes(x)), many = idle.length > 12;
  mixed = new Set(d.sessions.map((x) => x.tool)).size > 1;
  return {
    title: T("会话"),
    body: d.sessions.length ? columns([waiting.length > 0 && group("waiting", T("等你处理"), waiting.length, waiting.map(session)), active.length > 0 && group("active", T("运行中"), active.length, active.map(session))],
      [d.uses.length > 0 && group("agents", d.workflows > 0 ? T("代理（{n} 个 workflow）", { n: d.workflows }) : T("代理"), d.agents, d.uses.map((u) => h("div", { class: "item", "data-id": `${u.model}/${u.effort}` }, h("div", { class: "line" }, h("span", { class: "main" }, dot(u.color), h("span", { class: "name" }, u.model, " ", h("small", null, u.effort)), h("span", { class: "right num" }, u.count)))))),
      idle.length > 0 && group("idle", T("空闲"), idle.length, (many ? idle.slice(0, 9) : idle).map(session), many && row("item", "idle", null, T("其余 {n} 个", { n: idle.length - 9 }), null, () => idle.slice(9).map(session)))]) : blank(T("没有打开的会话")),
  };
}

// 性能：整机的四项在前，其下按会话分栏

const cells = (x, paused) => h("span", { class: "cells num" }, paused ? h("span", { class: "warn" }, T("已暂停")) : [h("span", null, x.cpu), h("span", null, x.gpu)], h("span", null, x.memory));
function performance_(d) {
  const rows = [...d.rows].sort((a, b) => (b.share?.memory || 0) - (a.share?.memory || 0)), level = d.pressure.level, alarm = level !== "normal", share = d.share || {};
  const meter = (id, name, more, value, part, warn) => h("div", { class: `meter ${warn ? "alarm" : ""}`, "data-id": id }, h("div", { class: "main" }, h("span", { class: "name" }, name, " ", h("small", { class: "num" }, more)), h("b", { class: "num" }, value)), track(part, warn));
  return {
    title: T("性能"),
    // 手机上干预记录排在各会话之后，见样式表
    body: columns([
      h("h2", { "data-id": "machine/title" }, T("整机")), paper("machine", meter("cpu", "CPU", T("{n} 核", { n: d.cores }), d.total.cpu, share.cpu), meter("pressure", T(level === "critical" ? "内存即将用尽" : alarm ? "内存压力偏高" : "内存压力"), T("交换 {size}", { size: d.swap }), `${d.pressure.percent}%`, d.pressure.percent / 100, alarm),
        meter("gpu", "GPU", null, d.total.gpu, share.gpu), meter("memory", T("会话内存"), T("本机 {size}", { size: d.installed }), d.total.memory, share.memory)),
      d.paused.length > 0 && group("paused", T("已暂停"), d.paused.length, d.paused.map((p) => h("div", { class: "item", "data-id": `paused/${p.at}/${p.name}` }, h("div", { class: "line" }, h("span", { class: "main" }, h("span", { class: "name" }, p.name), h("span", { class: "right num" }, p.memory)), facts(p.session, moment(p.at), p.reason))))),
      d.history.length > 0 && group("history", T("干预记录"), null, d.history.map((e) => { const [what, ...where] = e.title.split(" · "); return h("div", { class: "item", "data-id": `history/${e.at}/${e.title}` }, h("div", { class: "line" }, h("span", { class: "main" }, h("span", { class: "name" }, what), h("span", { class: "right num" }, moment(e.at))), facts(where.join(" "), e.reason))); })),
    ], [
      rows.length ? h("section", { class: "part", "data-id": "rows" }, h("h2", null, h("span", null, T("各会话")), h("span", { class: "cells" }, h("span", null, "CPU"), h("span", null, "GPU"), h("span", null, T("内存")))),
        h("div", { class: "paper rows" }, rows.map((r) => row("item", `p/${r.id}`, null, r.name, cells(r), () => r.processes.map((p) => h("div", { class: "leaf", "data-id": `p/${r.id}/${p.pid}` }, h("div", { class: "main" }, h("span", { class: "name" }, p.name, " ", h("small", { class: "num" }, p.pid)), h("span", { class: "right" }, cells(p, p.paused))))))))) : blank(T("没有会话占用资源")),
    ]),
  };
}

// 用量：六项指标常驻，点按其一即为走势图所示

const ranges = [["today", "今天"], ["day", "近 24 小时"], ["week", "近 7 天"], ["twoWeeks", "近 14 天"], ["month", "近 30 天"], ["all", "全部"], ["custom", "自定义"]];
const metrics = ["tokens", "cost", "requests", "hitRate", "speed", "firstToken"];
if (!ranges.some((r) => r[0] === state.range) || (state.range === "custom" && !(state.custom?.from > 0))) state.range = "today";
if (!metrics.includes(state.metric)) state.metric = "tokens";
/// 所选范围的标识与请求参数
const spanKey = () => (state.range === "custom" ? `${state.custom.from}-${state.custom.to || ""}` : state.range);
const spanQuery = () => (state.range === "custom" ? `custom&from=${state.custom.from}${state.custom.to ? `&to=${state.custom.to}` : ""}` : state.range);
function spanTitle() {
  if (state.range !== "custom") return T(ranges.find((r) => r[0] === state.range)[1]);
  const { from, to } = state.custom, date = (at) => new Date(at * 1000), show = (at, options) => date(at).toLocaleString(language, options), time = (at) => show(at, { hour: "2-digit", minute: "2-digit" });
  // 不全在今年时写明年份
  const year = [from, to || from].every((at) => date(at).getFullYear() === new Date().getFullYear()) ? undefined : "numeric", day = (at) => show(at, { year, month: "numeric", day: "numeric" });
  if (!to) return T("{from} 至今", { from: day(from) });
  return date(from).toDateString() === date(to).toDateString() ? `${day(from)} ${time(from)}–${time(to)}` : `${day(from)} – ${day(to)}`;
}

/// 时间范围：按钮、菜单与自定义的起止时间。只建一次，重画页面时不受影响
function timeline() {
  const label = h("span"), open = button({ class: "range", "aria-haspopup": "menu", "aria-expanded": "false", on: { click: (e) => toggle(!shown, !e.detail) } }, label, glyph("fold"));
  const list = h("div", { class: "options", role: "menu", tabindex: -1, "aria-label": T("时间范围") }, ranges.map(([value, title]) => button({ role: "menuitemradio", "data-value": value, on: { click: () => (value === "custom" ? edit() : (toggle(false), value !== state.range && choose({ range: value }))) } }, h("span", { class: "name" }, T(title)), glyph("check"))));
  const local = (at) => new Date((at - new Date(at * 1000).getTimezoneOffset() * 60) * 1000).toISOString().slice(0, 16), seconds = (value) => Math.floor(new Date(value).getTime() / 1000);
  const from = h("input", { type: "datetime-local", id: "from" }), to = h("input", { type: "datetime-local", id: "to" }), problem = h("p", { class: "warn", role: "alert" });
  const live = button({ class: "switch", role: "switch", "aria-labelledby": "live", on: { click: () => { live.setAttribute("aria-checked", String(live.getAttribute("aria-checked") !== "true")); settle(); } } }, h("i"));
  const until = h("label", { class: "field", for: "to" }, h("span", { class: "name" }, T("结束")), to);
  const form_ = h("form", { hidden: true, novalidate: true, tabindex: -1, on: { submit: (e) => { e.preventDefault(); apply(); } } },
    h("label", { class: "field", for: "from" }, h("span", { class: "name" }, T("开始")), from), h("div", { class: "field" }, h("span", { class: "name", id: "live" }, T("截至当前时间")), live), until, problem, h("button", { type: "submit", class: "primary" }, T("应用")));
  const box = glass(h("div", { class: "popover" }, h("div", { class: "inside" }, list, form_)), "popover"), node = h("div", { class: "timeline" }, open, box);
  // 以触摸打开时不突出某一项，也不把焦点还给按钮
  let shown = false, keyed = false;
  const chosen = () => [...list.children].find((b) => b.dataset.value === state.range);
  const settle = () => { until.hidden = live.getAttribute("aria-checked") === "true"; problem.textContent = ""; };
  function toggle(on, keys = keyed) {
    if (on === shown) return; shown = on; keyed = keys;
    open.setAttribute("aria-expanded", String(on)); box.classList.toggle("on", on);
    if (on) {
      // 按钮因标题较长而换到下一行时，菜单随之靠左
      const at = open.offsetLeft + open.offsetWidth / 2, left = at < node.offsetParent.offsetWidth / 2; box.classList.toggle("left", left);
      list.hidden = false; form_.hidden = true; for (const b of list.children) b.setAttribute("aria-checked", String(b.dataset.value === state.range)); (keyed ? chosen() : list).focus({ preventScroll: true });
    } else if (node.contains(document.activeElement)) { if (keyed) open.focus({ preventScroll: true }); else document.activeElement.blur(); }
  }
  function edit() {
    const now = Date.now() / 1000 + skew, midnight = new Date((now - 6 * 86400) * 1000).setHours(0, 0, 0, 0) / 1000, had = state.custom;
    from.value = local(had?.from || midnight); to.value = local(had?.to || now); live.setAttribute("aria-checked", String(!had?.to));
    const { offsetWidth: w, offsetHeight: t } = box; list.hidden = true; form_.hidden = false; settle();
    animate(box, [{ width: `${w}px`, height: `${t}px` }, { width: `${box.offsetWidth}px`, height: `${box.offsetHeight}px` }], { duration: 300 }); form_.focus({ preventScroll: true });
  }
  function apply() {
    const start = seconds(from.value), end = live.getAttribute("aria-checked") === "true" ? null : seconds(to.value);
    problem.textContent = !(start > 0) || (end !== null && !(end > 0)) ? T("请填写完整的时间") : start >= Date.now() / 1000 + skew ? T("开始时间须早于当前时间") : end !== null && end <= start ? T("结束时间须晚于开始时间") : end > Date.now() / 1000 + skew + 365 * 86400 ? T("结束时间须在一年以内") : "";
    if (!problem.textContent) { toggle(false); choose({ range: "custom", custom: { from: start, to: end } }); }
  }
  node.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && shown) { e.stopPropagation(); toggle(false); }
    const step = { ArrowDown: 1, ArrowUp: -1, Home: -99, End: 99 }[e.key]; if (!step || !shown || list.hidden) return;
    e.preventDefault(); const all = [...list.children]; const i = all.indexOf(document.activeElement); keyed = true; (i < 0 ? chosen() : all[Math.min(all.length - 1, Math.max(0, i + step))]).focus();
  });
  node.addEventListener("focusout", (e) => { if (e.relatedTarget && !node.contains(e.relatedTarget)) toggle(false); });
  // 点按别处只收起菜单；标签栏照常切换
  let dismissed = false;
  addEventListener("pointerdown", (e) => { dismissed = shown && !node.contains(e.target); if (dismissed) toggle(false, false); }, true);
  addEventListener("click", (e) => { if (dismissed && e.detail && !e.target.closest?.("nav")) { e.preventDefault(); e.stopPropagation(); } dismissed = false; }, true);
  return { node, open, close: () => toggle(false, false), set() { const text = spanTitle(); if (label.textContent !== text) label.textContent = text; open.setAttribute("aria-label", T("时间范围：{range}", { range: text })); } };
}

function chart(d) {
  // 与屏幕上的宽度一致，文字不会被拉伸
  const u = parseFloat(getComputedStyle(document.body).fontSize) / 17, W = Math.max(200, (wide.matches ? (screen.body.clientWidth - 24) / 2 : screen.body.clientWidth) - 32), ticks = d.ticks, floor = ticks[0].value, last = d.bars.length - 1;
  // 自零起算的不标刻度，只看高低，以最高的一根为顶；点按即有确切的数。不自零起算的须标明上下限
  const cut = floor !== 0, peak = cut && ticks.length > 1 ? ticks[ticks.length - 1].value : Math.max(...d.bars.map((b) => (d.layered ? b.values.reduce((n, v) => n + v, 0) : Math.max(0, ...b.values)))) || floor + 1, foot = 28 * u, top = cut ? 24 * u : 0, H = 150 + foot + top;
  const y = (v) => top + (H - foot - top) * (1 - (v - floor) / (peak - floor || 1)), step = W / Math.max(1, d.bars.length), width = Math.max(1.5, Math.min(30, step * 0.62)), gap = width > 16 ? 2 : width > 5 ? 1 : 0.6;
  const place = (i) => (d.bars.length < 2 ? W / 2 : width / 2 + (i * (W - width)) / last), color = (i) => tone(d.groups[i]?.color);
  // 圆角按整根柱子算：r 为半径，crown 为柱顶，各段截取其 a 到 z 的部分；最上面一段很薄时弧线延续到下一段
  const slice = (x, r, crown, a, z) => {
    const turn = (v) => 1 - Math.sqrt(Math.min(1, Math.max(0, v - crown) / r)), f = turn(z), t = turn(a), left = (m, n) => x + r * m * n, right = (m, n) => x + width - r * m * n, at = (m, n) => crown + r * (1 - m) * (1 - n);
    return t > 0 ? `M${left(f, f)} ${z}V${at(f, f)}Q${left(f, t)} ${at(f, t)} ${left(t, t)} ${at(t, t)}H${right(t, t)}Q${right(f, t)} ${at(f, t)} ${right(f, f)} ${at(f, f)}V${z}Z` : `M${x} ${z}V${a}H${x + width}V${z}Z`;
  };
  const bars = d.bars.map((b, i) => {
    let base = floor;
    const parts = b.values.map((v, k) => {
      const from = d.layered ? base : floor, to = d.layered ? base + v : v; base = to;
      return { k, a: y(to), z: y(from) - (from > floor ? gap : 0) };
    }).filter(({ a, z }) => z - a >= 0.4);
    const crown = Math.min(...parts.map(({ a }) => a)), r = Math.min(4, width / 4, y(floor) - crown);
    return s("g", null, parts.map(({ k, a, z }) => s("path", { fill: d.layered ? color(k) : "var(--accent)", d: slice(place(i) - width / 2, r, crown, a, z) })));
  });
  const readout = h("div", { class: "fold", hidden: true });
  const point = () => {
    const picked = d.bars[state.picked]; bars.forEach((b, i) => b.setAttribute("opacity", picked && d.bars[i] !== picked ? 0.3 : 1));
    readout.hidden = !picked; if (!picked) return;
    readout.replaceChildren(d.layered ? h("ul", null, h("li", { class: "leaf" }, h("span", { class: "name" }, picked.title), h("span", { class: "right num" }, picked.total)), d.groups.map((g, k) => h("li", { class: "leaf" }, dot(g.color), h("span", { class: "name" }, g.name), h("span", { class: "right num" }, picked.texts[k])))) : h("ul", null, h("li", { class: "leaf" }, h("span", { class: "name" }, picked.title), h("span", { class: "right num" }, picked.total))));
  };
  // 手指划过时逐根查看；再点同一根则取消
  let began;
  const at = (e) => { const box = svg.getBoundingClientRect(), i = d.bars.length < 2 ? 0 : Math.round((((e.clientX - box.left) / box.width) * W - width / 2) / ((W - width) / last)); return Math.min(last, Math.max(0, i)); };
  const pick = (i) => { if (i === state.picked) return; const first = state.picked == null; state.picked = i; if (i != null) { point(); if (first) animate(readout, [{ height: 0, opacity: 0 }, { height: `${readout.offsetHeight}px`, opacity: 1 }], { duration: 320 }); return; } const run = animate(readout, [{ height: `${readout.offsetHeight}px`, opacity: 1 }, { height: 0, opacity: 0 }], { duration: 240 }); if (run) { bars.forEach((b) => b.setAttribute("opacity", 1)); run.onfinish = point; } else point(); };
  const svg = s("svg", { class: "plot", viewBox: `0 0 ${W} ${H}`, "aria-hidden": "true", vars: { "--h": `${H}px` }, on: {
    pointerdown: (e) => { began = state.picked; pick(at(e)); }, pointermove: (e) => { if (e.buttons && at(e) !== state.picked) { began = null; pick(at(e)); } }, click: () => { if (began != null && began === state.picked) pick(null); began = null; },
  } },
    s("rect", { width: W, height: H, fill: "transparent" }), bars, cut && s("text", { x: 0, y: top - 9 * u }, `${ticks[0].label} – ${ticks[ticks.length - 1].label}`),
    [...new Set([0, last])].filter((i) => d.bars[i]).map((i) => s("text", { x: last < 1 ? W / 2 : i ? W : 0, y: H - 6 * u, "text-anchor": last < 1 ? "middle" : i ? "end" : "start" }, d.bars[i].label)));
  point();
  return h("div", { class: "chart", "data-whole": JSON.stringify([d.groups, d.bars, ticks, W, dark]) }, svg, readout, h("div", { class: "sr" }, h("table", null, h("caption", null, T("走势图的数值")), d.bars.map((b) => h("tr", null, h("th", null, b.title), h("td", null, b.total))))));
}

function usage(d, stale) {
  chrome.range.set();
  const side = chrome.range.node;
  if (state.trouble && (stale || !d)) return { title: T("用量"), side, body: [blank(T("未能读取此范围的用量"))] };
  if (!d || d.problem) return { title: T("用量"), side, body: [d ? blank(d.problem) : reading()] };
  if (d.empty) return { title: T("用量"), side, stale, body: [blank(T("暂无用量"))] };
  const now = metrics.indexOf(state.metric), name = (i) => T(i === 3 ? "命中率" : d.tiles[i].title);
  // 可以相加的指标，送来时已按它排好；比率与时间在此按显示的数值从大到小排，没有的在最后，相同的保持原有次序
  const rate = { hitRate: "hitRate", speed: "speed", firstToken: "first" }[state.metric], size = (x) => { const n = parseFloat(x[rate].replace("≈", "")); return Number.isNaN(n) ? -1 : n; };
  const ranked = (list) => (rate ? [...list].sort((a, b) => size(b) - size(a)) : list);
  const tile = (i) => { const [value, unit] = d.tiles[i].value.split(" "); return button({ "data-key": `metric/${metrics[i]}`, "data-id": metrics[i], "aria-pressed": String(i === now), on: { click: () => metrics[i] !== state.metric && choose({ metric: metrics[i] }) } }, h("small", null, name(i)), h("span", { class: "num" }, value, unit && h("small", null, ` ${unit}`))); };
  const figures = (x) => h("span", { class: "figures num" }, [x.tokens, x.requests, x.hitRate, x.speed, x.first].map((v) => h("span", null, v)));
  const money = (x) => h("span", { class: "money num" }, h("span", null, x.share), h("span", null, x.cost));
  return {
    title: T("用量"), side, stale,
    body: columns([h("h2", { "data-id": "trend/title" }, T("概览")), paper("trend", h("div", { class: "metrics", role: "group", "aria-label": T("走势图的指标") }, metrics.map((_, i) => tile(i))), chart(d), d.parts && h("dl", { class: "parts num" }, d.parts.map(([title, value]) => h("div", null, h("dt", null, title), h("dd", null, value)))))],
      [h("section", { class: "part", "data-id": "models" }, h("h2", null, h("span", null, T("模型")), h("span", { class: "money" }, h("span", null, T("占比")), h("span", null, T("费用")))), h("div", { class: "paper models" }, h("div", { class: "figures head", "aria-hidden": "true" }, ["Tokens", T("请求数"), T("命中率"), "TPS", "TTFT"].map((x) => h("span", null, x))),
        ranked(d.models).map((m) => { const efforts = m.efforts.filter((e) => e.known !== false), one = efforts.length === 1 && m.efforts.length === 1 && T(efforts[0].name), title = [m.name, one && " ", one && h("small", null, one)];
          return m.efforts.length > 1 ? row("item", `m/${m.id}`, dot(m.color), title, money(m), () => ranked(m.efforts).map((e) => h("div", { class: "leaf", "data-id": e.name }, h("div", { class: "main" }, h("span", { class: "name" }, T(e.name)), h("span", { class: "right" }, money(e))), figures(e))), null, figures(m))
            : h("div", { class: "item", "data-id": `m/${m.id}` }, h("div", { class: "line" }, h("span", { class: "main" }, dot(m.color), h("span", { class: "name" }, title), h("span", { class: "right" }, money(m))), figures(m))); })))]),
  };
}

function choose(next) { Object.assign(state, next); state.picked = null; remember(); draw(); load(); }

// 设置

const find = (path, data = state.data.settings) => data?.sections.flatMap((x) => x.groups).flatMap((g) => g.items).find((i) => i.path === path);
const form = { rows: new Map(), folds: [], sheets: [], frame: "", shape: "", waiting: new Map(), queue: Promise.resolve() };
const typing = () => { const e = document.activeElement; return !!e && screen?.node.contains(e) && /^(INPUT|TEXTAREA|SELECT)$/.test(e.tagName) && e.type !== "color" && e.type !== "file"; };

/// 更改立即显示；连续的更改合并后再交给 Mac。sent 为实际发送的内容（与显示的不同时）
function change(path, value, wait = 0, sent = value) {
  const item = find(path); if (!item) return;
  const entry = form.waiting.get(path) || { before: item.value, turn: 0 };
  clearTimeout(entry.timer); Object.assign(entry, { value, sent, turn: entry.turn + 1, timer: setTimeout(() => deliver(path), wait) });
  form.waiting.set(path, entry); item.value = value; form.rows.get(path)?.set(item);
}
function deliver(path) {
  const entry = form.waiting.get(path); if (!entry) return;
  clearTimeout(entry.timer); const { turn, sent } = entry; if (entry.sending === turn) return; entry.sending = turn;
  form.queue = form.queue.then(async () => {
    try {
      const list = await post("/api/settings", { path, value: sent });
      if (entry.turn === turn) form.waiting.delete(path); else entry.before = sent;
      adopt(list); state.data["settings#"] = undefined;
    } catch (error) {
      if (entry.turn !== turn) return;
      form.waiting.delete(path); const item = find(path); if (item) item.value = entry.before;
      say(T("未能更改：{reason}", { reason: explain(error) }));
    }
    draw();
  });
}
const flush = () => form.waiting.forEach((_, path) => deliver(path));
/// 换用 Mac 给出的清单；尚未送达的更改仍显示手机上的值
function adopt(list) { for (const [path, entry] of form.waiting) { const item = find(path, list); if (item) item.value = entry.value; } state.data.settings = list; }

const round = (name, label, key, work) => button({ class: `tap ${name}`, "aria-label": label, "data-key": key, on: work && { click: work } }, h("i", null, glyph(name)));

const controls = {
  toggle(item) {
    const node = h("button", { type: "button", class: "switch", role: "switch", "data-key": item.path, on: { click: () => change(item.path, node.getAttribute("aria-checked") !== "true") } }, h("i"));
    return { node, set: (x) => node.setAttribute("aria-checked", String(!!x.value)) };
  },

  number(item) {
    let now = item, hold, held = false;
    const input = h("input", { type: "text", inputmode: "numeric", autocomplete: "off", enterkeyhint: "done", "data-key": item.path }), unit = h("span", { class: "unit" });
    const step = (way) => { const n = now.step || 1, v = now.value, next = way > 0 ? Math.floor(v / n + 1e-9) * n + n : Math.ceil(v / n - 1e-9) * n - n; const to = Math.min(now.max, Math.max(now.min, next)); if (to !== v) change(now.path, to, 450); else stop(); };
    const stop = () => { clearTimeout(hold); hold = null; };
    const press = (way) => ({
      pointerdown: () => { held = false; stop(); let pace = 110; const repeat = () => { held = true; step(way); pace = Math.max(36, pace * 0.94); if (hold) hold = setTimeout(repeat, pace); }; hold = setTimeout(repeat, 420); },
      pointerup: stop, pointercancel: stop, pointerleave: stop, contextmenu: (e) => e.preventDefault(), click: () => { stop(); if (!held) step(way); held = false; },
    });
    const less = round("minus", T("减少"), `${item.path}/less`), more = round("plus", T("增加"), `${item.path}/more`);
    put(less, { on: press(-1) }, []); put(more, { on: press(1) }, []);
    const fit = () => input.style.setProperty("width", `calc(${[...input.value].reduce((n, c) => n + (c > "\u2e80" ? 1.85 : 1), 0)}ch + 4px)`);
    const show = () => { const word = now.value === 0 && now.zero; input.value = word ? T(word) : grouped(now.value); unit.textContent = word || !now.unit ? "" : T(now.unit); fit(); };
    put(input, { on: {
      focus: () => { input.value = String(now.value); unit.textContent = now.unit ? T(now.unit) : ""; fit(); requestAnimationFrame(() => input.select()); }, input: fit,
      keydown: (e) => { if (e.key === "Enter") input.blur(); if (e.key === "Escape") { input.value = String(now.value); input.blur(); } },
      blur: () => { const text = input.value.replace(/[,\s，]/g, ""), v = Math.round(Number(text)); if (text && Number.isFinite(v)) { const to = Math.min(now.max, Math.max(now.min, v)); if (to !== v) say(T("可填写 {min} 至 {max}", { min: grouped(now.min), max: grouped(now.max) })); if (to !== now.value) { change(now.path, to); return; } } show(); },
    } }, []);
    return { node: h("div", { class: "stepper" }, less, h("label", null, input, unit), more), field: input, set(x) { now = x; less.disabled = x.value <= x.min; more.disabled = x.value >= x.max; if (less.disabled || more.disabled) stop(); if (document.activeElement !== input) show(); } };
  },

  rate(item) {
    let now = item;
    const input = h("input", { type: "text", inputmode: "decimal", autocomplete: "off", enterkeyhint: "done", "data-key": item.path, on: {
      focus: () => { input.value = String(now.value); requestAnimationFrame(() => input.select()); }, keydown: (e) => e.key === "Enter" && input.blur(),
      blur: () => { const v = Number(input.value.replace(/[,\s，]/g, "")); if (v > 0 && Number.isFinite(v) && v !== now.value) change(now.path, v); else input.value = grouped(now.value); },
    } }), unit = h("span", { class: "unit" });
    return { node: h("label", { class: "rate" }, input, unit), field: input, set(x) { now = x; unit.textContent = x.unit || ""; if (document.activeElement !== input) input.value = grouped(x.value); } };
  },

  choice(item) {
    const text = h("span"), select = h("select", { "data-key": item.path, on: { change: () => { change(item.path, select.value); select.blur(); } } });
    return { node: h("div", { class: "menu" }, text, glyph("open"), select), field: select, set(x) {
      const mark = JSON.stringify(x.options); if (select.dataset.mark !== mark) { select.dataset.mark = mark; select.replaceChildren(...x.options.map((o) => h("option", { value: o.value }, T(o.title)))); }
      select.value = x.value; text.textContent = T(x.options.find((o) => o.value === x.value)?.title || "—").replace(" · ", "  ");
    } };
  },

  order(item) {
    const node = h("div", { class: "order" }); let now = item;
    const picks = () => [...node.querySelectorAll("[data-value]")], places = () => new Map(picks().map((e) => [e.dataset.value, e.getBoundingClientRect().top]));
    const move = (list) => { const before = places(); change(now.path, list); for (const e of picks()) { const by = before.get(e.dataset.value) - e.getBoundingClientRect().top; if (by) animate(e, [{ translate: `0 ${by}px` }, { translate: "0 0" }], { duration: 300 }); } };
    return { node, wide: true, set(x) {
      now = x; const chosen = x.value, title = (v) => T(x.options.find((o) => o.value === v)?.title || v), full = x.maximum != null && chosen.length >= x.maximum;
      const swap = (i, by) => { const list = [...now.value]; [list[i], list[i + by]] = [list[i + by], list[i]]; move(list); };
      const button = (name, label, key, off, work) => put(round(name, label, `${x.path}/${key}`, work), { disabled: off }, []);
      // 未选用的较多时收起
      const others = (list) => (list.length > 3 ? [row("leaf", `rest/${x.path}`, null, T("其余 {n} 个", { n: list.length }), null, () => list)] : list);
      const next = [...chosen.map((v, i) => h("div", { class: "pick on", "data-value": v }, button("minus", T("移除{name}", { name: title(v) }), `${v}/toggle`, chosen.length <= (x.minimum || 0), () => move(now.value.filter((o) => o !== v))), h("span", null, title(v)),
        button("up", T("上移{name}", { name: title(v) }), `${v}/up`, i === 0, () => swap(i, -1)), button("down", T("下移{name}", { name: title(v) }), `${v}/down`, i === chosen.length - 1, () => swap(i, 1)))),
        ...others(x.options.filter((o) => !chosen.includes(o.value)).map((o) => h("div", { class: "pick", "data-value": o.value }, button("plus", T("加入{name}", { name: T(o.title) }), `${o.value}/toggle`, full, () => move([...now.value, o.value])), h("span", null, T(o.title)))))];
      const key = node.contains(document.activeElement) && document.activeElement.dataset.key; node.replaceChildren(...next); if (key) refocus(node, key);
    } };
  },

  names(item) {
    let now = item; const text = (x) => (x.value || []).join("\n"), fit = () => { area.style.setProperty("height", "auto"); if (area.scrollHeight) area.style.setProperty("height", `${area.scrollHeight}px`); };
    const area = h("textarea", { rows: 2, autocapitalize: "off", autocomplete: "off", spellcheck: "false", placeholder: T("尚未填写"), "data-key": item.path, on: { input: fit, blur: () => { const list = area.value.split("\n").map((v) => v.trim()).filter(Boolean); if (JSON.stringify(list) !== JSON.stringify(now.value || [])) change(now.path, list); else area.value = text(now); fit(); } } });
    return { node: area, field: area, wide: true, set(x) { now = x; if (document.activeElement !== area && area.value !== text(x)) area.value = text(x); requestAnimationFrame(fit); } };
  },

  time(item) {
    const input = h("input", { type: "time", "data-key": item.path, on: { input: () => { const [a, b] = input.value.split(":").map(Number); if (Number.isFinite(a + b)) change(item.path, a * 60 + b, 700); } } });
    return { node: input, field: input, set(x) { if (document.activeElement !== input) input.value = `${String(Math.floor(x.value / 60)).padStart(2, "0")}:${String(x.value % 60).padStart(2, "0")}`; } };
  },

  color(item) {
    const input = h("input", { type: "color", "data-key": item.path, on: { change: () => change(item.path, input.value) } }), well = h("span", { class: "well" }, input), reset = h("button", { type: "button", class: "text", "data-key": `${item.path}/reset`, on: { click: () => change(item.path, null) } }, T("恢复为主题自带"));
    return { node: h("div", { class: "tint" }, reset, well), field: input, set(x) { const color = x.value || x.fallback; input.value = color.slice(0, 7); well.style.setProperty("--c", color); reset.hidden = x.value == null; } };
  },

  theme(item) {
    const node = h("div", { class: "themes", role: "group" });
    const half = (p) => h("span", { vars: { "--g": p.ground, "--p": p.surface, "--t": p.text, "--q": p.secondary, "--a": p.accent } }, h("i"), h("i"), h("i"), h("i"));
    return { node, wide: true, set(x) {
      const mark = JSON.stringify(x.options);
      if (node.dataset.mark !== mark) { node.dataset.mark = mark; node.replaceChildren(...x.options.map((o) => h("button", { type: "button", "data-value": o.value, "data-key": `${x.path}/${o.value}`, on: { click: () => change(x.path, o.value) } }, h("span", { class: "thumb", "aria-hidden": "true" }, half(o.light), half(o.dark)), h("span", null, T(o.title))))); }
      for (const b of node.children) b.setAttribute("aria-pressed", String(b.dataset.value === x.value));
    } };
  },

  icon(item) {
    const file = h("input", { type: "file", accept: "image/*", hidden: true, on: { change: async () => { const one = file.files[0]; file.value = ""; if (!one) return; try { change(item.path, "custom", 0, await shrink(one)); } catch { say(T("无法读取这张图片")); } } } });
    const preview = h("span", { class: "preview" }), group = h("div", { class: "three", role: "group" });
    return { node: h("div", { class: "icons" }, group, file), before: preview, wide: true, set(x) {
      patch(preview, [mark({ tool: x.tool, look: lookOf(x) }, "small")]);
      if (!group.children.length) group.append(...x.options.map((o) => h("button", { type: "button", "data-value": o.value, "data-key": `${x.path}/${o.value}`, on: { click: () => { if (o.value === "custom") return file.click(); delete looks[x.tool]; change(x.path, o.value); } } }, T(o.title))));
      for (const b of group.children) b.setAttribute("aria-pressed", String(b.dataset.value === x.value));
    } };
  },
};

/// 裁成正方形并缩到 160 像素；PNG 超过 40 KB 时改用白底 JPEG
async function shrink(file) {
  const image = await createImageBitmap(file).catch(async () => { const reader = new FileReader(); await new Promise((done, fail) => { reader.onload = done; reader.onerror = fail; reader.readAsDataURL(file); }); const node = new Image(); node.src = reader.result; await node.decode(); return node; });
  const w = image.naturalWidth || image.width, t = image.naturalHeight || image.height, side = Math.min(w, t), canvas = h("canvas", { width: 160, height: 160 }), paint = canvas.getContext("2d");
  paint.imageSmoothingQuality = "high";
  const draw = () => paint.drawImage(image, (w - side) / 2, (t - side) / 2, side, side, 0, 0, 160, 160), heavy = (url) => (url.length - url.indexOf(",")) * 0.75 > 40960;
  draw(); let url = canvas.toDataURL("image/png");
  if (heavy(url)) { paint.fillStyle = "#fff"; paint.fillRect(0, 0, 160, 160); draw(); for (const quality of [0.9, 0.75, 0.55]) if (!heavy((url = canvas.toDataURL("image/jpeg", quality)))) break; }
  return url;
}

/// 名称、说明与控件；说明收在 ⓘ 之后。extra 为所在分组的说明，分组没有标题时由第一项代为显示
function line(item, group, extra) {
  const control = (controls[item.kind] || (() => ({ node: h("span", { class: "dim" }), set() { this.node.textContent = String(item.value ?? ""); } })))(item), id = `s-${item.path}`, key = `note/${item.path}`;
  const title = h("span", { class: "label", id }), info = tip(key), note = h("p", { class: "note", id: `${id}-note`, "data-fold": key });
  const told = ["order", "theme"].includes(item.kind) && !item.note && group.title?.includes(item.title);
  const node = h("div", { class: `field ${item.kind} ${control.wide ? "wide" : ""}`, "data-id": item.path }, control.before, h("div", { class: `name ${told ? "sr" : ""}` }, title, info), !control.wide && control.node, note, control.wide && control.node), named = control.field || control.node;
  named.setAttribute("aria-labelledby", id);
  return { node, kind: item.kind, set(x) {
    const off = !x.enabled || !state.data.settings.canChange, words = [x.note, extra].filter(Boolean).map((t) => T(t)).join("");
    if (title.textContent !== T(x.title)) title.textContent = T(x.title);
    if (note.textContent !== words) note.textContent = words;
    info.hidden = !words; note.hidden = !words || !state.open.has(key); info.setAttribute("aria-expanded", String(!note.hidden)); if (words) named.setAttribute("aria-describedby", note.id); else named.removeAttribute("aria-describedby");
    // 前提未满足的项目暂不列出，满足后随即出现；仅可查看时一律列出
    const absent = !x.enabled && state.data.settings.canChange; if (node.hidden && !absent && node.isConnected) requestAnimationFrame(() => animate(node, [{ opacity: 0 }, { opacity: 1 }], { duration: 300 }));
    node.hidden = absent; node.classList.toggle("off", off);
    const parts = () => node.querySelectorAll("button:not(.info), input, select, textarea");
    parts().forEach((e) => (e.disabled = false)); control.set(x); if (off) parts().forEach((e) => (e.disabled = true));
  } };
}
const tip = (key) => button({ class: "info", "aria-label": T("说明"), "aria-expanded": String(state.open.has(key)), "data-key": key, on: { click: () => fold(key) } }, glyph("info"));
/// 带 ⓘ 的一行字
const remark = (key, text, note) => h("div", { class: "field", "data-id": key }, h("div", { class: "name" }, h("span", { class: "label" }, text), tip(key)), h("p", { class: "note", "data-fold": key, hidden: !state.open.has(key) }, note));
const locked = (d) => !d.canChange && paper("locked", remark("note/locked", T("仅可查看"), T("{device} 上已关闭“允许手机修改设置”。")));

const pushWords = { on: "已开启", off: "未开启", install: "未开启", denied: "未开启", unsupported: "不可用" };
async function checkPush() { let now = "unsupported"; try { now = (await window.Push?.state()) || now; } catch { /* 视为不支持 */ } if (now !== state.push) { state.push = now; draw(); } }

const entry = (id, icon, title, right) => button({ class: "entry", "data-id": id, "data-key": `section/${id}`, on: { click: () => enter(id) } }, glyph(icon), h("span", { class: "name" }, title), h("span", { class: "right" }, right, glyph("next")));
/// 目录的分组；此处没有写到的归入最后一组
const parts = [["appearance", "menuBar", "panel", "sessions", "alerts"], []];
function directory(d) {
  const of = (x) => { const i = parts.findIndex((p) => p.includes(x.id)); return i < 0 ? parts.length - 1 : i; };
  const group = (i) => d && paper(`part/${i}`, d.sections.filter((x) => of(x) === i).map((x) => entry(x.id, x.id, T(x.title))));
  return { title: T("设置"), body: [d && locked(d), columns([
    paper("push", entry("push", "phone", T("通知"), pushWords[state.push] && T(pushWords[state.push]))),
    group(0) || reading(),
  ], [
    group(1),
    paper("leave", button({ class: "entry", "data-key": "leave", on: { click: leave } }, glyph("leave"), h("span", { class: "name" }, T("退出登录")))),
  ])] };
}

/// 通知：授权必须在点按时直接询问
function pushPage() {
  const now = state.push, steps = (...list) => h("ol", { class: "steps" }, list.map((x) => h("li", null, h("span", null, x))));
  const work = async (run, done) => { try { await run(); if (done) say(done); } catch (error) { say(explain(error)); } await checkPush(); draw(); };
  if (now === "on" || now === "off") return [paper("push", h("div", { class: "field toggle", "data-id": "push" }, h("div", { class: "name" }, h("span", { class: "label", id: "s-push" }, T("接收通知")), tip("note/push")),
    button({ class: "switch", role: "switch", "aria-checked": String(now === "on"), "aria-labelledby": "s-push", "data-key": "push", on: { click: (e) => { const on = state.push === "on"; e.currentTarget.setAttribute("aria-checked", String(!on)); work(on ? () => window.Push.disable() : () => window.Push.enable()); } } }, h("i")),
    state.open.has("note/push") && h("p", { class: "note", "data-fold": "note/push" }, T("会话等待处理或运行结束时，在这部手机上通知。提醒哪些情况，可在“提醒”中选择。"))),
  now === "on" && button({ class: "entry", "data-id": "test", "data-key": "push/test", on: { click: () => work(() => window.Push.test(), T("已发送")) } }, h("span", { class: "name" }, T("发送测试通知"))))];
  if (now === "install") return [paper("push", steps(T("在 Safari 中点按“共享”，选择“添加到主屏幕”。"), T("从主屏幕打开，再到此处开启通知。")))];
  if (now === "denied") return [paper("push", steps(T("打开手机的“设置”，前往“通知”。"), T("选择 Sessions Helper，打开“允许通知”。")))];
  return [now ? blank(T("请改用 Safari 或 Chrome")) : reading()];
}

/// 较长的页面只先给出一部分，其余各组点按标题后展开。没有写明的，给出第一个有标题的组
const leading = { watch: ["watch.preset", "watch.totalLimitGB"] };
function arrange(page, long) {
  const first = page.groups.find((g) => g.title), chosen = leading[page.id];
  const all = page.groups.map((g) => ({ g, id: `group/${page.id}/${g.title}`, shut: !!g.title && long && (chosen ? !g.items.some((x) => chosen.includes(x.path)) : g !== first) }));
  return chosen ? [...all.filter((x) => !x.shut), ...all.filter((x) => x.shut)] : all;
}
function settings(d) {
  if (!state.section) return directory(d);
  if (state.section === "push") return { title: T("通知"), body: pushPage() };
  const page = d?.sections.find((x) => x.id === state.section);
  if (!page) return { title: T("设置"), body: [d ? blank(T("没有此项设置")) : reading()] };
  // 逐行更新，开关等控件得以保留：项目有增减时只增减相应的行，分组有变化时才整页重建；正在填写时都延后。是否收起较长的分组，进入时即定下
  const alive = form.screen === screen && screen.body.childNodes.length > 0, long = alive ? form.long : page.groups.reduce((n, g) => n + g.items.length, 0) > 6, groups = arrange(page, long);
  const frame = JSON.stringify([page.id, d.canChange, groups.map((x) => [x.id, x.g.note])]), shape = JSON.stringify(groups.map((x) => x.g.items.map((i) => [i.path, i.kind])));
  if (alive && (form.frame !== frame || form.shape !== shape) && typing()) { form.late = true; return { title: T(page.title) }; }
  let body;
  if (!alive || form.frame !== frame) {
    Object.assign(form, { frame, shape: "", screen, long, folds: [], sheets: [] }); form.rows.clear(); screen.body.replaceChildren();
    const lock = locked(d); if (lock) form.folds.push({ id: "note/locked", node: lock.querySelector("[data-fold]"), head: lock.querySelector(".info") });
    body = [lock]; let sheet;
    for (const { g, id, shut } of groups) {
      if (!shut) {
        const info = g.title && g.note && tip(`note/${id}`), node = h("div", { class: "paper" });
        sheet = null; body.push(h("section", { class: "part" }, g.title && h("h2", null, h("span", null, T(g.title)), info), info && folded(`note/${id}`, h("p", { class: "note" }, T(g.note)), info), node)); form.sheets.push({ node }); continue;
      }
      if (!sheet) body.push((sheet = h("section", { class: "paper" })));
      const head = button({ "data-key": id, on: { click: () => fold(id) } }, h("span", { class: "main" }, h("span", { class: "name" }, T(g.title)), glyph("fold"))), node = h("div");
      sheet.append(h("div", { class: "item group" }, head, folded(id, node, head))); form.sheets.push({ node, below: g.note && h("p", { class: "note" }, T(g.note)) });
    }
  }
  if (form.shape !== shape) {
    form.shape = shape;
    groups.forEach(({ g }, i) => { const { node, below } = form.sheets[i]; patch(node, [g.items.map((item, k) => {
      let own = form.rows.get(item.path); if (own?.kind !== item.kind) form.rows.set(item.path, (own = line(item, g, k || g.title ? "" : g.note)));
      // 新增的行由 set 淡入
      if (!own.node.isConnected) own.node.hidden = true;
      return own.node;
    }), below]); });
  }
  form.folds.forEach((f) => { const open = state.open.has(f.id); f.node.hidden = !open; f.head?.setAttribute("aria-expanded", String(open)); f.head?.parentNode.classList.toggle("open", open); });
  page.groups.forEach((g) => g.items.forEach((item) => form.rows.get(item.path)?.set(item)));
  return { title: T(page.title), body };
}
function folded(id, node, head) { node.classList.add("fold"); node.setAttribute("data-fold", id); form.folds.push({ id, node, head }); return node; }
addEventListener("focusout", () => setTimeout(() => { if (form.late && !typing()) { form.late = false; draw(); } }));

// 页面：标题与其下的几张卡片

const tabs = { sessions: "会话", performance: "性能", usage: "用量", settings: "设置" }, names = Object.keys(tabs);
const views = { sessions, performance: performance_, usage, settings };
if (!names.includes(state.tab)) state.tab = "sessions";
let screen, chrome, moving = false, again = false;

/// 悬浮的玻璃控件：只建一次
const glass = (node, kind) => { node.classList.add("glass"); node.setAttribute("data-glass", kind); return node; };
function build() {
  const nav = glass(h("nav", { class: "tabs", "aria-label": T("页面"), vars: { "--n": names.length, "--i": 0 } }, h("i", { class: "lens" }), names.map((t) => button({ on: { click: () => show(t) } }, glyph(t), h("span", null, T(tabs[t]))))), "tabs");
  const veil = h("div", { class: "veil", "data-glass-skip": true, "aria-hidden": "true" }), back = glass(button({ class: "back", "aria-label": T("返回"), on: { click: () => { if (!back.classList.contains("on")) return; back.classList.remove("on"); history.back(); } } }, glyph("back")), "back");
  return { nav, veil, back, tip: glass(h("div", { class: "tip", role: "status" }, h("span")), "tip"), range: timeline() };
}

function make(key) {
  const title = h("h1"), side = h("div", { class: "side" }), body = h("div", { class: "body" });
  const node = h("main", { class: `page ${key.split("/")[0]} ${key.includes("/") ? "detail" : ""}` }, h("header", null, title, side), body);
  return { key, node, title, side, body };
}

function refocus(root, key) { [...root.querySelectorAll("[data-key]")].find((e) => e.dataset.key === key)?.focus({ preventScroll: true }); }

function draw() {
  if (!state.signedIn) return;
  if (moving) { again = true; return; }
  lookUp(); chrome ||= build();
  const key = state.tab === "settings" && state.section ? `settings/${state.section}` : state.tab;
  if (!screen || screen.key !== key || !screen.node.isConnected) { screen = make(key); if (chrome.nav.isConnected) app.prepend(screen.node); else app.replaceChildren(screen.node, chrome.veil, chrome.back, chrome.tip, chrome.nav); }
  // 切换范围或指标时，新数据到达之前保留原有内容并变淡
  const fresh = state.data[state.tab === "usage" ? `usage/${spanKey()}/${state.metric}` : state.tab];
  if (state.tab === "usage" && fresh) state.data.usageShown = fresh;
  const data = fresh || (state.tab === "usage" ? state.data.usageShown : undefined), stale = state.tab === "usage" && !fresh && !!data;
  seek();
  const focus = screen.node.contains(document.activeElement) ? document.activeElement.dataset.key : null, held = focus && document.activeElement;
  const view = !data && state.tab !== "settings" && state.tab !== "usage" ? { title: T(tabs[state.tab]), body: [reading()] } : views[state.tab](data, stale);
  if (screen.title.textContent !== view.title) screen.title.textContent = view.title;
  patch(screen.side, [view.side]);
  if (view.body) patch(screen.body, [view.body]);
  screen.node.classList.toggle("stale", !!view.stale); screen.body.setAttribute("aria-busy", String(!!view.stale));
  // 替换与调换次序都会使焦点丢失
  if (focus && document.activeElement !== held) refocus(screen.node, focus);
  chrome.nav.style.setProperty("--i", names.indexOf(state.tab)); [...chrome.nav.querySelectorAll("button")].forEach((b, i) => b.setAttribute("aria-pressed", String(names[i] === state.tab)));
  chrome.back.classList.toggle("on", key.includes("/")); chrome.back.tabIndex = key.includes("/") ? 0 : -1;
  // 系统状态栏与页面同色
  let meta = document.querySelector('meta[name="theme-color"]'); if (!meta) document.head.append((meta = h("meta", { name: "theme-color" })));
  const ground = getComputedStyle(document.documentElement).backgroundColor; if (meta.content !== ground) meta.content = ground;
  notice(); glaze(); reveal();
}

let spoken, quiet;
function say(text) { spoken = text; clearTimeout(quiet); quiet = setTimeout(() => { spoken = ""; notice(); }, 3600); notice(); }
function notice() {
  if (!chrome) return;
  const text = spoken || state.trouble, words = chrome.tip.querySelector("span");
  if (text && words.textContent !== text) words.textContent = text;
  chrome.tip.classList.toggle("on", !!text);
}

/// 更换页面：旧页固定在原处退出，新页进入；标签栏等悬浮控件不动
function move(next, kind, target = 0, instant = false) {
  flush(); if (document.activeElement !== document.body && screen?.node.contains(document.activeElement)) document.activeElement.blur();
  chrome?.range.close();
  const old = screen, y = scrollY; moving = false; Object.assign(state, next); state.picked = null; screen = null;
  app.querySelectorAll("main.leaving").forEach((e) => e.remove());
  if (old) { old.node.classList.add("leaving"); old.node.inert = true; }
  draw(); scrollTo(0, target); old?.node.style.setProperty("--lift", `${scrollY - y}px`);
  const time = { push: 420, pop: 380 }[kind] || 260, side = kind === "left" ? -1 : 1, from = { push: ["100%", 1], pop: ["-22%", 0] }[kind] || [`${side * 22}px`, 0], to = { push: ["-22%", 0], pop: ["100%", 1] }[kind] || [`${side * -14}px`, 0];
  const run = !instant && animate(screen.node, [{ translate: from[0], opacity: from[1] }, { translate: "0", opacity: 1 }], { duration: time });
  if (!run) { old?.node.remove(); glaze(); return; }
  moving = true;
  if (old) animate(old.node, [{ translate: "0", opacity: 1 }, { opacity: kind === "pop" ? 1 : 0, offset: 0.55 }, { translate: to[0], opacity: kind === "pop" ? 1 : 0 }], { duration: time, fill: "forwards" });
  const finish = () => { old?.node.remove(); glaze(); if (!moving) return; moving = false; if (again) { again = false; draw(); } };
  run.onfinish = finish; run.oncancel = finish;
}

function show(tab) {
  if (tab === state.tab) return state.section ? history.back() : scrollTo({ top: 0, behavior: still.matches ? "auto" : "smooth" });
  // 离开设置的详情时，一并撤去为返回手势留下的记录
  if (state.section) { skip = true; history.back(); }
  const kind = names.indexOf(tab) < names.indexOf(state.tab) ? "left" : "right";
  move({ tab, section: null }, kind); remember(); load();
  if (tab === "settings") checkPush();
}

let skip = false, place = 0;
history.scrollRestoration = "manual";
function enter(section) { place = scrollY; history.pushState({ section }, ""); move({ section }, "push"); }
addEventListener("popstate", (e) => {
  if (skip) { skip = false; return; }
  // 在其他标签中前进到设置的某一页时，随之切换，使所见的页面与历史一致
  const section = e.state?.section || null; if (!state.signedIn || section === state.section || (!section && state.tab !== "settings")) return;
  // 系统的返回手势已自带过渡，不再重复
  const other = state.tab !== "settings"; move({ tab: "settings", section }, section ? "push" : "pop", section ? 0 : place, e.hasUAVisualTransition);
  if (other) { remember(); load(); checkPush(); }
});
if (history.state?.section) { state.tab = "settings"; state.section = history.state.section; }

/// 自通知打开：展开该会话，滚动到该处并短暂突出
const address = new URLSearchParams(location.search);
if (address.has("open")) {
  state.wanted = address.get("open"); state.tab = "sessions"; state.section = null; address.delete("open");
  history.replaceState(null, "", location.pathname + (address.size ? `?${address}` : "") + location.hash);
}
/// 画出之前先将其展开
function seek() {
  const found = state.wanted && state.tab === "sessions" && state.data.sessions?.sessions.find((x) => x.id === state.wanted); if (!found) return;
  state.open.add(`s/${found.id}`); if (found.state === "idle") state.open.add("idle");
  state.flash = { id: found.id };
}
function reveal() {
  if (!state.wanted || state.tab !== "sessions" || !state.data.sessions) return;
  state.wanted = null;
  const node = state.flash && [...screen.node.querySelectorAll("[data-session]")].find((e) => e.dataset.session === state.flash.id);
  if (!node) return say(T("该会话已不在列表中"));
  requestAnimationFrame(() => node.scrollIntoView({ block: node.offsetHeight > innerHeight * 0.6 ? "start" : "center", behavior: still.matches ? "auto" : "smooth" }));
  setTimeout(() => { state.flash = null; draw(); }, 2600);
}

// 取数：只在页面可见时进行；内容没有变化时不重画

let timer, turns = 0, waitingFor;
// 所载入的页面与主题的版本，由 Mac 写在页面中
let { page, theme } = document.documentElement.dataset;
async function load() {
  clearTimeout(timer);
  waitingFor?.abort();
  if (!state.signedIn || document.hidden) return;
  const turn = ++turns, usageTab = state.tab === "usage", key = usageTab ? `usage/${spanKey()}/${state.metric}` : state.tab;
  const path = usageTab ? `/api/usage?range=${spanQuery()}&metric=${state.metric}` : `/api/${state.tab}`, stop = (waitingFor = new AbortController());
  const limit = setTimeout(() => stop.abort(), 15000), edits = form.waiting.size, began = performance.now();
  let text, trouble = "";
  try {
    const response = await fetch(path, { signal: stop.signal });
    if (turn !== turns) return;
    if (response.status === 401) { state.signedIn = false; return start(); }
    if (!response.ok) throw new Error(String(response.status));
    text = await response.text();
    const now = Number(response.headers.get("X-Now")); if (now) skew = now - Date.now() / 1000;
    follow(response.headers.get("X-Page"), response.headers.get("X-Theme"));
  } catch { trouble = T("无法连接 {device}，正在重试"); } finally { clearTimeout(limit); }
  if (turn !== turns) return;
  // 其间有更改正在送出的，这份清单可能是旧的，留待下次核对
  const changed = text !== undefined && state.data[`${key}#`] !== text && !(key === "settings" && (edits || form.waiting.size));
  try {
    if (changed) { const data = (state.data[key] = JSON.parse(text)); state.data[`${key}#`] = text; for (const x of data.sessions || data.rows || data.models || []) looks[x.tool] = x.look; }
    if (changed || trouble !== state.trouble) { state.trouble = trouble; draw(); }
  } catch (error) { console.error(error); state.data[`${key}#`] = undefined; state.trouble = trouble = T("页面显示出错，正在重试"); notice(); }
  if (!trouble && !warmed) setTimeout(warm, 300);
  // 出错后尽快再试。间隔从上次请求算起，网络较慢时至少隔一半
  const every = trouble ? 3000 : usageTab ? 30000 : state.tab === "settings" ? 5000 : 1000;
  timer = setTimeout(load, Math.max(every / 2, every - (performance.now() - began)));
}
/// 首页显示之后，先取好其余各页的数据，点过去即可显示，不必等待
let warmed = false;
async function warm() {
  if (warmed) return; warmed = true;
  for (const [key, path] of [["sessions", "/api/sessions"], ["performance", "/api/performance"], [`usage/${spanKey()}/${state.metric}`, `/api/usage?range=${spanQuery()}&metric=${state.metric}`], ["settings", "/api/settings"]]) {
    if (state.data[key]) continue;
    try {
      const response = await fetch(path); if (!response.ok) return;
      const text = await response.text(); if (!state.signedIn) return;
      if (state.data[key] || (key === "settings" && form.waiting.size)) continue;
      const data = JSON.parse(text); state.data[key] = data; state.data[`${key}#`] = text; for (const x of data.sessions || data.rows || data.models || []) looks[x.tool] = x.look;
    } catch { return; }
  }
}
/// Mac 上的应用更新后重新载入页面；主题改变后换用新的颜色
function follow(nextPage, nextTheme) {
  if (page && nextPage && page !== nextPage) return location.reload();
  if (nextTheme && theme !== nextTheme) {
    const old = [...document.querySelectorAll('link[href^="/theme.css"]')], before = theme;
    // 载入成功后去掉其余的；失败时恢复原状，下次取数时再试
    const link = h("link", { rel: "stylesheet", href: `/theme.css?v=${encodeURIComponent(nextTheme)}`, on: { load: () => { old.forEach((e) => e.remove()); draw(); }, error: () => { link.remove(); if (theme === nextTheme) theme = before; } } });
    theme = nextTheme;
    old[old.length - 1].after(link);
  }
}
document.addEventListener("visibilitychange", () => { if (document.hidden) { flush(); turns++; clearTimeout(timer); waitingFor?.abort(); } else { load(); if (state.signedIn && state.tab === "settings") checkPush(); } });
addEventListener("online", load);
let width = innerWidth;
addEventListener("resize", () => { if (innerWidth !== width) { width = innerWidth; draw(); } });
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", draw);

// 通行密钥

const bytes = (text) => Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
const text = (buffer) => btoa(String.fromCharCode(...new Uint8Array(buffer))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
async function post(path, body) {
  const response = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body || {}), signal: AbortSignal.timeout(15000) });
  const result = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(result.error || T("请求失败，请重试"));
  follow(null, response.headers.get("X-Theme"));
  return result;
}

async function register(token) {
  const options = await post("/api/pair/start", { token });
  const made = await navigator.credentials.create({ publicKey: { ...options, challenge: bytes(options.challenge), user: { ...options.user, id: bytes(options.user.id) }, excludeCredentials: options.excludeCredentials.map((c) => ({ ...c, id: bytes(c.id) })) } });
  await post("/api/pair/finish", { token, clientData: text(made.response.clientDataJSON), attestation: text(made.response.attestationObject) });
}

async function login() {
  const options = await post("/api/login/start");
  const used = await navigator.credentials.get({ publicKey: { ...options, challenge: bytes(options.challenge) } });
  await post("/api/login/finish", { id: text(used.rawId), clientData: text(used.response.clientDataJSON), authenticatorData: text(used.response.authenticatorData), signature: text(used.response.signature) });
}

// 退出时 Mac 可能不在线：记下来，连上后先退出，再做其他事
const leaving = { get: () => { try { return localStorage.getItem("leaving") === "1"; } catch { return false; } }, set: (on) => { try { if (on) localStorage.setItem("leaving", "1"); else localStorage.removeItem("leaving"); } catch { /* 无法记录 */ } } };
async function leave() {
  leaving.set(true);
  state.signedIn = false; state.data = {}; state.tab = "sessions"; state.section = null; form.waiting.forEach((e) => clearTimeout(e.timer)); form.waiting.clear(); remember(); clearTimeout(timer); turns++; waitingFor?.abort();
  // 先撤下内容，再去通知 Mac
  gate(T("正在退出…"), "");
  start();
}

function explain(error) {
  if (error.name === "NotAllowedError") return T("已取消，或等待超时。");
  if (error.name === "TimeoutError" || error.name === "TypeError") return T("无法连接 {device}，请稍后重试。");
  if (error.name === "SecurityError" || error.name === "NotSupportedError") return T("浏览器不允许在此地址使用通行密钥。请确认已在手机上信任证书，且以 {device} 的名称（.local）访问。");
  return T(error.message);
}

/// 每次登录后补一次通知的订阅：退出时 Mac 已将其删去
let refreshed = false;
function begin() { warmed = false; draw(); load(); if (!refreshed) { refreshed = true; try { window.Push?.refresh?.()?.catch?.(() => {}); } catch { /* 下次打开时再试 */ } } if (state.tab === "settings") checkPush(); }

function gate(title, lead, action, work, extra) {
  const problem = h("p", { class: "warn", role: "alert" });
  const go = action && button({ class: "primary", on: { click: async () => {
    go.disabled = true; problem.textContent = "";
    try { await work(); state.signedIn = true; begin(); } catch (error) { problem.textContent = explain(error); go.disabled = false; }
  } } }, action);
  screen = null; moving = false;
  app.replaceChildren(h("main", { class: "gate" }, h("div", { class: "words" }, h("img", { class: "logo", src: "/apple-touch-icon.png", alt: "" }), h("h1", null, title), lead && h("p", null, lead)), h("div", { class: "acts" }, problem, go, extra)));
}

// 登记口令只在地址的片段中，不会发往服务器；读取后立即自地址中去掉
let token = "";
function takeToken() {
  if (location.hash.length < 2) return false;
  token = location.hash.slice(1);
  history.replaceState(null, "", location.pathname);
  return true;
}
takeToken();
// 在已打开的页面中再次扫码时，页面不会重新载入
addEventListener("hashchange", () => { if (takeToken()) { state.signedIn = false; turns++; clearTimeout(timer); start(); } });

let retry;
async function start() {
  clearTimeout(retry);
  if (!window.PublicKeyCredential) return gate(T("无法使用通行密钥"), T("请先按 {device} 上“手机访问”中的步骤信任证书，再重新打开此页。"));
  let me;
  try { if (leaving.get()) { await post("/api/logout"); leaving.set(false); } const reply = await fetch("/api/me", { signal: AbortSignal.timeout(10000) }); follow(reply.headers.get("X-Page"), reply.headers.get("X-Theme")); me = await reply.json(); } catch { gate(T("无法连接"), T("请确认手机与 {device} 在同一局域网，且 Sessions Helper 正在运行。") + (leaving.get() ? T("连接后将完成退出登录。") : "")); retry = setTimeout(start, 4000); return; }
  state.signedIn = me.signedIn; if (!me.signedIn) refreshed = false;
  if (me.signedIn && !token) return begin();
  if (token) return gate(T("添加这部手机"), T("此后凭面容、指纹或锁屏密码登录。"), T("创建通行密钥"), async () => {
    try { await register(token); token = ""; } catch (error) {
      if (error.name !== "InvalidStateError") throw error;
      // 这部手机（或与之同步的设备）已有通行密钥，直接登录
      await login(); token = "";
    }
  }, me.hasDevices && button({ class: "secondary", on: { click: () => { token = ""; start(); } } }, me.signedIn ? T("已登记过，直接进入") : T("已登记过，直接登录")));
  if (!me.hasDevices) return gate(T("尚未添加手机"), T("请在 {device} 上的“手机访问”中选择“添加手机”，再用手机扫码。"));
  gate("Sessions Helper", "", T("用通行密钥登录"), login);
}
start();
