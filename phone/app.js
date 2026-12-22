"use strict";
// SessionHelper 的手机页面：只读。所有文字都以文本节点写入，不拼接 HTML。

const app = document.getElementById("app");
const state = { tab: "sessions", range: "today", metric: "tokens", open: new Set(), data: {}, picked: null, trouble: "" };
try { Object.assign(state, JSON.parse(localStorage.getItem("view") || "{}")); } catch { /* 沿用默认 */ }
const remember = () => { try { localStorage.setItem("view", JSON.stringify({ tab: state.tab, range: state.range, metric: state.metric })); } catch { /* 记不住也不影响使用 */ } };

// 元素

const SVG = "http://www.w3.org/2000/svg";
function put(node, props, children) {
  for (const [key, value] of Object.entries(props || {})) {
    if (value == null || value === false) continue;
    if (key === "on") for (const [name, work] of Object.entries(value)) node.addEventListener(name, work);
    else if (key === "vars") for (const [name, v] of Object.entries(value)) node.style.setProperty(name, v);
    else node.setAttribute(key, value === true ? "" : value);
  }
  node.append(...children.flat(3).filter((c) => c != null && c !== false).map((c) => (c instanceof Node ? c : String(c))));
  return node;
}
const h = (tag, props, ...children) => put(document.createElement(tag), props, children);
const s = (tag, props, ...children) => put(document.createElementNS(SVG, tag), props, children);

const glyphs = {
  sessions: ["M4 6.5A2.5 2.5 0 0 1 6.5 4h7A2.5 2.5 0 0 1 16 6.5v4a2.5 2.5 0 0 1-2.5 2.5H9l-3.5 3v-3.1A2.5 2.5 0 0 1 4 10.5z", "M19 9.5a2 2 0 0 1 1.5 2v4a2 2 0 0 1-2 2v2.5l-3-2.5H11"],
  performance: ["M4.5 17a8.5 8.5 0 1 1 15 0", "M12 14l3.5-4.5", "M12 14h.01"],
  usage: ["M5 20v-7", "M12 20V5", "M19 20v-11"],
  leave: ["M14 4h4a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-4", "M10 8l-4 4 4 4", "M6 12h9"],
};
const glyph = (name) => s("svg", { viewBox: "0 0 24 24", width: 22, height: 22, fill: "none", stroke: "currentColor", "stroke-width": 1.8, "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true" }, glyphs[name].map((d) => s("path", { d })));
const mono = new Set(["codex", "opencode", "grokbuild", "copilot", "codebuddy", "qoder"]);
const icon = (tool, title) => h("img", { src: `/icons/${encodeURIComponent(tool)}.svg`, alt: title || "", class: mono.has(tool) && "mono" });

function segments(label, items, chosen, pick, style = "") {
  return h("div", { class: `seg ${style}`, role: "group", "aria-label": label, vars: { "--n": items.length, "--i": Math.max(0, items.findIndex((i) => i[0] === chosen)) } },
    items.map(([value, title, mark]) => h("button", { type: "button", "data-key": `${label}/${value}`, "aria-pressed": String(value === chosen), on: { click: () => pick(value) } }, mark, title)));
}

const tile = (title, value, detail, warns) => {
  const [figure, unit] = /^(.*\d) (tok\/s|秒|MB|GB)$/.exec(value)?.slice(1) || [value];
  return h("div", { class: "card tile" }, h("span", null, title), h("b", { class: warns && "warn" }, figure, unit && h("i", null, unit)), detail && h("span", { class: "cut" }, detail));
};

// 时间：随时间推移只改文字，不重画整页

function elapsed(since) {
  const t = Math.max(0, Math.floor(Date.now() / 1000 + skew - since));
  if (t < 60) return `${t} 秒`;
  if (t < 3600) return `${Math.floor(t / 60)} 分`;
  if (t < 86400) { const m = Math.floor((t % 3600) / 60); return m ? `${Math.floor(t / 3600)} 时 ${m} 分` : `${Math.floor(t / 3600)} 时`; }
  return `${Math.floor(t / 86400)} 天`;
}
let skew = 0;
const clock = (since) => (since ? h("span", { class: "num muted", "data-since": since }, elapsed(since)) : h("span", { class: "muted" }, "—"));
const moment = (at) => new Date(at * 1000).toLocaleString("zh-CN", { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });
setInterval(() => document.querySelectorAll("[data-since]").forEach((e) => { const text = elapsed(+e.dataset.since); if (e.textContent !== text) e.textContent = text; }), 1000);

function toggle(id) { if (!state.open.delete(id)) state.open.add(id); draw(); }

// 会话

function agent(a) {
  return h("div", { class: "agent", vars: { "margin-left": `${Math.min(a.depth || 0, 4) * 14}px` } },
    h("div", { class: "line" }, h("span", { class: "cut" }, a.title), clock(a.since)),
    h("div", { class: "muted small" }, `${a.model} · ${a.effort}`, a.quiet && h("span", { class: "warn" }, `  ${a.quiet}无输出`)));
}

function workflow(w) {
  const open = state.open.has(w.id), phases = new Map();
  for (const a of w.agents) { if (!phases.has(a.phase || "")) phases.set(a.phase || "", []); phases.get(a.phase || "").push(a); }
  const progress = [`运行 ${w.running}`, `完成 ${w.finished}`, w.failed && `失败 ${w.failed}`, w.limited && `受限 ${w.limited}`].filter(Boolean).join(" · ");
  return h("div", null,
    h("button", { type: "button", class: "agent", "data-key": w.id, "aria-expanded": String(open), vars: { width: "100%" }, on: { click: () => toggle(w.id) } },
      h("div", { class: "line" }, h("span", { class: "row cut" }, h("span", { class: "cut" }, w.name), h("i", { class: "chev" })), clock(w.since)),
      h("div", { class: "muted small num" }, progress)),
    h("div", { vars: { "margin-top": "7px" } }, open
      ? h("div", { class: "nest" }, [...phases].map(([name, list]) => [name && h("div", { class: "muted small" }, name), list.map(agent)]))
      : h("div", { class: "chips" }, w.uses.map((u) => h("span", { class: "chip fill num" }, `${u.model} `, h("span", { class: "muted" }, `${u.effort} × ${u.count}`))))));
}

function session(x) {
  if (x.state === "idle" && !x.cloud.length) {
    return h("div", { class: "session idle" }, h("div", { class: "icon" }, icon(x.tool, x.toolName)),
      h("div", { class: "row" }, h("span", { class: "name cut grow" }, x.name), h("span", { class: "small" }, `${x.model} · ${x.effort}`)));
  }
  const facts = [x.model, x.effort, x.commands && `后台命令 ${x.commands} 个`].filter(Boolean).join(" · ");
  const below = [x.workflows.map(workflow), x.agents.map(agent), x.cloud.map((c) => h("a", { class: "agent line", href: c.link, rel: "noreferrer", target: "_blank" }, h("span", { class: "cut" }, c.title), h("span", { class: "muted" }, "云端 ↗")))].flat();
  return h("div", { class: "session" },
    h("div", { class: "icon fill" }, icon(x.tool, x.toolName), h("i", { class: `dot ${x.state}`, role: "img", "aria-label": x.label })),
    h("div", { class: "grow" },
      h("div", { class: "row" }, h("span", { class: "name cut" }, x.name), x.ultracode && h("span", { class: "tag fill" }, "Ultracode"), h("span", { class: "grow" }),
        x.state === "busy" ? clock(x.since) : h("span", { class: x.state === "waiting" ? "warn" : "muted" }, x.label)),
      h("div", { class: "muted small cut" }, x.reason && h("span", { class: "warn" }, `${x.reason} · `), facts)),
    below.length > 0 && h("div", { class: "below" }, below));
}

function sessions(d) {
  const peak = Math.max(1, d.agents);
  return [
    h("div", { class: "tiles" }, tile("代理", d.agents, `${d.workflows} 个 workflow`), tile("会话", d.running, `共打开 ${d.open} 个`), tile("等待处理", d.waiting.length, d.waiting.join("、") || "无", d.waiting.length > 0)),
    d.uses.length > 0 && h("div", { class: "card pad" }, d.uses.map((u) => h("div", { class: "use num" }, h("span", { class: "cut" }, u.model), h("span", { class: "muted" }, u.effort), h("div", { class: "meter fill" }, h("div", { vars: { width: `${(u.count / peak) * 100}%` } })), h("span", { vars: { "text-align": "right" } }, u.count)))),
    d.sessions.length ? h("div", { class: "card" }, d.sessions.map(session)) : h("div", { class: "card empty" }, "当前没有打开的会话"),
  ];
}

// 性能

function performance_(d) {
  const figures = (r) => h("div", { class: "figures num" }, h("span", null, `CPU ${r.cpu}`), h("span", null, r.memory), h("span", null, `GPU ${r.gpu}`));
  return [
    h("div", { class: "tiles" }, tile("CPU", d.total.cpu, d.full), tile("内存", d.total.memory, d.free), tile("GPU", d.total.gpu, "满载为 100%")),
    d.paused.length > 0 && h("div", { class: "card" }, h("h2", { class: "head warn" }, "已暂停的进程"), d.paused.map((p) => h("div", { class: "item" }, h("div", { class: "row" }, h("span", { class: "cut grow" }, p.name), h("span", { class: "muted num" }, p.memory)), h("div", { class: "muted small" }, `${p.session} · ${moment(p.at)}`)))),
    d.rows.length ? h("div", { class: "card" }, d.rows.map((r) => {
      const id = `p${r.id}`, open = state.open.has(id);
      return h("div", { class: "item" },
        h("button", { type: "button", "data-key": id, "aria-expanded": String(open), vars: { width: "100%" }, on: { click: () => toggle(id) } },
          h("div", { class: "row" }, icon(r.tool), h("span", { class: "cut", vars: { "font-weight": 500 } }, r.name), h("i", { class: "chev" })), figures(r)),
        open && r.processes.map((p) => h("div", { class: "sub" }, h("div", { class: "row" }, h("span", { class: "cut" }, p.name), h("span", { class: "small num" }, p.pid), p.paused && h("span", { class: "tag fill" }, "已暂停")), figures(p))));
    })) : h("div", { class: "card empty" }, "正在采样…"),
    d.history.length > 0 && h("div", { class: "card" }, h("h2", { class: "head" }, "干预记录"), d.history.map((e) => h("div", { class: "item" }, h("div", null, e.title), h("div", { class: "muted small" }, `${moment(e.at)} · ${e.reason}`)))),
  ];
}

// 用量

const isDark = () => getComputedStyle(document.documentElement).getPropertyValue("--dark").trim() === "1";
const ranges = [["today", "当天"], ["week", "7 天"], ["month", "30 天"], ["all", "全部"]];
const metrics = [["tokens", "Tokens"], ["cost", "费用"], ["requests", "请求"], ["hitRate", "命中率"], ["speed", "TPS"], ["firstToken", "TTFT"]];

function chart(d) {
  // 与屏幕上的宽度一致，文字不会被拉伸
  const W = Math.max(240, Math.min(innerWidth, 640) - 32 - 28), H = 188, foot = 20, top = 8, ticks = d.ticks, dark = isDark() ? 1 : 0;
  const axis = Math.max(...ticks.map((t) => [...t.label].reduce((n, c) => n + (c > "\u2e80" ? 11 : 6.4), 0))) + 6;
  const floor = ticks[0].value, peak = ticks.length > 1 ? ticks[ticks.length - 1].value : floor + 1;
  const y = (v) => top + (H - foot - top) * (1 - (v - floor) / (peak - floor || 1)), step = (W - axis) / Math.max(1, d.bars.length), width = Math.max(1, Math.min(30, step * 0.7));
  const every = Math.max(1, Math.ceil(44 / step)), color = (i) => d.groups[i]?.color[dark] || "currentColor", picked = d.bars[state.picked];
  const bars = d.bars.map((b, i) => {
    const x = axis + step * (i + 0.5) - width / 2; let base = floor;
    const last = b.values.reduce((n, v, k) => (v > 0 ? k : n), -1);
    return s("g", { opacity: picked && picked !== b ? 0.4 : 1 }, b.values.map((v, k) => {
      if (!(v > 0)) return null;
      const from = d.layered ? base : floor, to = d.layered ? base + v : v; base = to;
      const a = y(to), z = y(from), r = k === last ? Math.min(5, width / 2.5, (z - a) / 2) : 0;
      return s("path", { fill: d.layered ? color(k) : "var(--accent)", d: `M${x} ${z}V${a + r}Q${x} ${a} ${x + r} ${a}H${x + width - r}Q${x + width} ${a} ${x + width} ${a + r}V${z}Z` });
    }));
  });
  const pick = (e) => {
    const box = svg.getBoundingClientRect(), i = Math.floor(((e.clientX - box.left) / box.width * W - axis) / step);
    const next = i >= 0 && i < d.bars.length ? i : null; if (next !== state.picked) { state.picked = next; draw(); }
  };
  const svg = s("svg", { viewBox: `0 0 ${W} ${H}`, "aria-hidden": "true", on: { pointerdown: pick, pointermove: (e) => e.buttons && pick(e) } },
    ticks.map((t) => [s("line", { x1: axis, x2: W, y1: y(t.value), y2: y(t.value), "stroke-width": 0.7 }), s("text", { x: axis - 6, y: y(t.value) + 4, "text-anchor": "end" }, t.label)]), bars,
    d.bars.map((b, i) => (d.bars.length - 1 - i) % every === 0 && s("text", { x: Math.min(W - 14, axis + step * (i + 0.5)), y: H - 4, "text-anchor": "middle" }, b.label)));
  const parts = picked && d.layered ? picked.values.map((v, k) => [v, k]).filter(([v]) => v > 0).sort((a, b) => b[0] - a[0]).slice(0, 3) : [];
  return h("div", { class: "card chart" },
    segments("走势图的指标", metrics, state.metric, (m) => { state.metric = m; state.picked = null; remember(); draw(); load(); }, "thin fill"),
    h("div", { class: "readout" }, picked
      ? [h("div", { class: "row num" }, h("span", { class: "muted" }, picked.title), h("b", null, picked.total)), h("div", { class: "legend num" }, parts.map(([, k]) => h("span", { class: "row", vars: { gap: "5px" } }, h("i", { class: "sw", vars: { background: color(k) } }), `${d.groups[k].name} ${picked.texts[k]}`)))]
      : [h("div", { class: "muted" }, d.unit), h("table", { class: "sr" }, h("caption", null, "走势图的数值"), d.bars.map((b) => h("tr", null, h("th", null, b.title), h("td", null, b.total)))), d.layered && h("div", { class: "legend" }, d.groups.map((g, k) => h("span", { class: "row", vars: { gap: "5px" } }, h("i", { class: "sw", vars: { background: color(k) } }), g.name)))]),
    svg);
}

function usage(d, stale) {
  const picker = segments("时间范围", ranges, state.range, (r) => { state.range = r; state.picked = null; remember(); draw(); load(); }, "fill");
  if (stale && state.trouble) return [picker, h("div", { class: "card empty" }, "未能读取此范围的用量，正在重试")];
  if (!d || d.problem) return [picker, h("div", { class: "card empty" }, d ? d.problem : "正在读取…")];
  const dark = isDark() ? 1 : 0;
  return [picker, h("div", { class: `tiles two ${stale ? "stale" : ""}`, "aria-busy": String(!!stale) }, d.tiles.map((t) => tile(t.title, t.value, t.detail))), d.empty ? h("div", { class: "card empty" }, "所选范围内暂无用量") : [chart(d),
    h("div", { class: "card" }, d.models.map((m) => {
      const several = m.efforts.length > 1, open = several && state.open.has(m.id);
      const line = (x, effort) => h("div", { class: "figures num" }, h("span", { class: "cut" }, effort && `${effort} · `, `${x.requests} 次`), h("span", null, `${x.speed} tok/s`), h("span", null, `首字 ${x.first}`));
      return h("div", { class: "item" },
        h(several ? "button" : "div", { type: several && "button", "data-key": several && m.id, "aria-expanded": several && String(open), vars: { width: "100%" }, on: several ? { click: () => toggle(m.id) } : null },
          h("div", { class: "row" }, h("i", { class: "sw", vars: { background: m.color[dark] } }), icon(m.tool), h("span", { class: "cut", vars: { "font-weight": 500 } }, m.name), several && h("i", { class: "chev" }),
            h("span", { class: "grow" }), h("b", { class: "num" }, m.tokens), h("span", { class: "num muted", vars: { "min-width": "70px", "text-align": "right" } }, m.cost)), line(m, !several && m.efforts[0]?.name !== "未记录 effort" && m.efforts[0]?.name)),
        open && m.efforts.map((e) => h("div", { class: "sub" }, h("div", { class: "row num" }, h("span", { class: "grow" }, e.name), h("span", null, e.tokens), h("span", { vars: { "min-width": "78px", "text-align": "right" } }, e.cost)), line(e))));
    }))]];
}

// 页面

const titles = { sessions: "会话", performance: "性能", usage: "用量" };
const views = { sessions: (d) => (d ? sessions(d) : [waiting()]), performance: (d) => (d ? performance_(d) : [waiting()]), usage };
const waiting = () => h("div", { class: "card empty" }, "正在读取…");
let bar;

function draw() {
  if (!state.signedIn) return;
  const key = state.tab === "usage" ? `usage/${state.range}/${state.metric}` : state.tab;
  // 切换范围或指标时，新数据到达之前保留原有内容并变淡
  const fresh = state.data[key], data = fresh || (state.tab === "usage" ? state.data.usageShown : undefined);
  if (state.tab === "usage" && fresh) state.data.usageShown = fresh;
  const page = h("main", { class: "page" },
    h("header", { class: "top" }, h("h1", null, titles[state.tab]), h("button", { type: "button", class: "round glass", "data-key": "leave", "aria-label": "退出登录", title: "退出登录", on: { click: leave } }, glyph("leave"))),
    views[state.tab](data, state.tab === "usage" && !fresh && !!data));
  if (!bar) bar = h("nav", { class: "tabs seg glass", "aria-label": "页面", vars: { "--n": 3, "--i": 0 } }, Object.keys(titles).map((t) => h("button", { type: "button", on: { click: () => show(t) } }, glyph(t), titles[t])));
  bar.style.setProperty("--i", Object.keys(titles).indexOf(state.tab));
  [...bar.children].forEach((b, i) => b.setAttribute("aria-pressed", String(Object.keys(titles)[i] === state.tab)));
  const old = app.querySelector("main.page"), focus = old?.contains(document.activeElement) ? document.activeElement.dataset.key : null;
  if (old && bar.isConnected) old.replaceWith(page); else app.replaceChildren(page, bar);
  if (focus) [...page.querySelectorAll("[data-key]")].find((e) => e.dataset.key === focus)?.focus({ preventScroll: true });
  notice();
}

function notice() {
  app.querySelector(".notice")?.remove();
  if (state.trouble) app.append(h("div", { class: "notice glass", role: "status" }, state.trouble));
}

function show(tab) {
  if (tab === state.tab) return scrollTo({ top: 0, behavior: "smooth" });
  state.tab = tab; state.picked = null; remember(); draw(); scrollTo(0, 0); load();
}

// 取数：只在页面可见时进行；内容没有变化时不重画

let timer, round = 0, waitingFor;
// 所载入的页面与主题的版本，由 Mac 写在页面中
let { page, theme } = document.documentElement.dataset;
async function load() {
  clearTimeout(timer);
  waitingFor?.abort();
  if (!state.signedIn || document.hidden) return;
  const turn = ++round, usageTab = state.tab === "usage", key = usageTab ? `usage/${state.range}/${state.metric}` : state.tab;
  const path = usageTab ? `/api/usage?range=${state.range}&metric=${state.metric}` : `/api/${state.tab}`, stop = (waitingFor = new AbortController());
  const limit = setTimeout(() => stop.abort(), 15000);
  let text, trouble = "";
  try {
    const response = await fetch(path, { signal: stop.signal });
    if (turn !== round) return;
    if (response.status === 401) { state.signedIn = false; return start(); }
    if (!response.ok) throw new Error(String(response.status));
    text = await response.text();
    skew = Number(response.headers.get("X-Now")) - Date.now() / 1000 || 0;
    follow(response.headers.get("X-Page"), response.headers.get("X-Theme"));
  } catch { trouble = "无法连接 Mac，正在重试"; } finally { clearTimeout(limit); }
  if (turn !== round) return;
  const changed = text !== undefined && state.data[`${key}#`] !== text;
  try {
    if (changed) { state.data[key] = JSON.parse(text); state.data[`${key}#`] = text; }
    if (changed || trouble !== state.trouble) { state.trouble = trouble; draw(); }
  } catch (error) { console.error(error); state.data[`${key}#`] = undefined; state.trouble = trouble = "页面显示出错，正在重试"; notice(); }
  // 出错后尽快再试
  timer = setTimeout(load, trouble ? 3000 : usageTab ? 30000 : 2000);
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
document.addEventListener("visibilitychange", () => { if (document.hidden) { round++; clearTimeout(timer); waitingFor?.abort(); } else load(); });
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
  if (!response.ok) throw new Error(result.error || "请求失败，请重试");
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
  state.signedIn = false; state.data = {}; clearTimeout(timer); round++; waitingFor?.abort();
  // 先撤下内容，再去通知 Mac
  gate("正在退出…", "");
  start();
}

function explain(error) {
  if (error.name === "NotAllowedError") return "已取消，或等待超时。";
  if (error.name === "TimeoutError" || error.name === "TypeError") return "无法连接 Mac，请稍后重试。";
  if (error.name === "SecurityError" || error.name === "NotSupportedError") return "浏览器不允许在此地址使用通行密钥。请确认已在手机上信任证书，且以 Mac 的名称（.local）访问。";
  return error.message;
}

function gate(title, lead, action, work, extra) {
  const problem = h("p", { class: "warn small", role: "alert" });
  const button = action && h("button", { type: "button", class: "primary", on: { click: async () => {
    button.disabled = true; problem.textContent = "";
    try { await work(); state.signedIn = true; draw(); load(); } catch (error) { problem.textContent = explain(error); button.disabled = false; }
  } } }, action);
  bar = null;
  app.replaceChildren(h("main", { class: "gate" }, h("img", { class: "logo", src: "/icon-180.png", alt: "" }), h("h1", null, title), h("p", { class: "muted" }, lead), button, problem, extra));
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
addEventListener("hashchange", () => { if (takeToken()) { state.signedIn = false; round++; clearTimeout(timer); start(); } });

let retry;
async function start() {
  clearTimeout(retry);
  if (!window.PublicKeyCredential) return gate("无法使用通行密钥", "此浏览器不支持通行密钥，或证书尚未受到信任。请在 Mac 的“手机访问”设置中按步骤安装并信任证书，再重新打开此页。");
  let me;
  try { if (leaving.get()) { await post("/api/logout"); leaving.set(false); } const reply = await fetch("/api/me", { signal: AbortSignal.timeout(10000) }); follow(reply.headers.get("X-Page"), reply.headers.get("X-Theme")); me = await reply.json(); } catch { gate("无法连接", "请确认手机与 Mac 在同一局域网，且 SessionHelper 正在运行。" + (leaving.get() ? "连接后将完成退出登录。" : "")); retry = setTimeout(start, 4000); return; }
  state.signedIn = me.signedIn;
  if (me.signedIn && !token) { draw(); return load(); }
  if (token) return gate("登记通行密钥", "创建后，凭面容、指纹或锁屏密码即可在这部手机上查看。通行密钥保存在手机中。", "创建通行密钥", async () => {
    try { await register(token); token = ""; } catch (error) {
      if (error.name !== "InvalidStateError") throw error;
      // 这部手机（或与之同步的设备）已有通行密钥，直接登录
      await login(); token = "";
    }
  }, me.hasDevices && h("button", { type: "button", class: "secondary", on: { click: () => { token = ""; start(); } } }, me.signedIn ? "已登记过，直接进入" : "已登记过，直接登录"));
  if (!me.hasDevices) return gate("尚未添加手机", "请在 Mac 上打开 SessionHelper 的“手机访问”设置，选择“添加手机”，再用手机扫码。");
  gate("SessionHelper", "登录后可查看这台 Mac 上的会话、性能与用量。", "用通行密钥登录", login);
}
start();
