// 介绍页的演示。判定泄漏的规则与应用相同（Sources/Live/Watchdog.swift 的 leak），只是时间加快了 60 倍。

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

if (typeof document !== "undefined") {
  const text = JSON.parse(document.getElementById("text").textContent), fill = (line, values) => line.replace(/\{(\w+)\}/g, (_, key) => values[key]);
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const svg = (name, attributes = {}, inner) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", name);
    for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
    if (inner !== undefined) node.textContent = inner;
    return node;
  };

  // 各系统：下载按钮指向当前所用的
  const agent = navigator.userAgent, touch = /iPhone|iPad|Android/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);
  const system = touch ? "" : /Windows/.test(agent) ? "windows" : /Mac/.test(agent) ? "mac" : /Linux/.test(agent) ? "linux" : "";
  document.body.classList.toggle("pc", system === "windows" || system === "linux");
  const mine = document.querySelector(`[data-system="${system}"]`);
  if (mine) {
    mine.classList.add("mine");
    const button = document.getElementById("hero-get");
    button.href = mine.querySelector(".get").href;
    button.setAttribute("download", "");
    button.textContent = fill(text.heroGet, { system: text.systems[system][0] });
    document.getElementById("hero-other").hidden = false;
  }

  // 四种走势的小图
  for (const node of document.querySelectorAll("[data-curve]")) {
    const points = trace(curves[node.dataset.curve]), x = (t) => (t / 5) * 200, y = (memory) => 104 - (memory / 3.8) * 96;
    const line = points.map(([t, memory], at) => `${at ? "L" : "M"}${x(t).toFixed(1)} ${y(memory).toFixed(1)}`).join("");
    const picture = svg("svg", { viewBox: "0 0 200 108", "aria-hidden": "true", class: leak(points) ? "bad" : "" });
    picture.append(svg("path", { d: `${line}L200 108L0 108Z`, class: "area" }), svg("path", { d: line, class: "line" }));
    node.prepend(picture);
  }

  // 主画面
  const TOTAL = 36, END = 14, TOP = 38, stage = document.getElementById("stage"), notes = document.getElementById("notes");
  const chart = stage.querySelector("svg"), gigabytes = (value) => `${value.toFixed(1)} GB`;
  const wave = (t, a, b) => (Math.sin(t * a) + Math.sin(t * a * 2.3 + 1) * 0.5) * b * 0.4;
  let mode = "pause", run;

  const others = (t) => [18.6 + wave(t, 0.8, 0.18), 2.6 + wave(t, 1.7, 0.12), 2.4 + wave(t + 3, 1.3, 0.1)];
  function begin() {
    notes.replaceChildren();
    run = { t: 0, state: "before", node: 0, points: [], layers: [], events: [], found: false, trusted: false, done: false };
    note("quiet");
  }
  function mark(kind) { run.events.push({ kind, t: run.t }); }

  function note(kind, values = {}) {
    notes.querySelector(".quiet")?.remove();
    notes.querySelectorAll(".actions").forEach((node) => node.remove());
    const item = document.createElement("div");
    if (kind === "quiet") { item.className = "quiet"; item.textContent = text.quiet; notes.append(item); return; }
    item.className = "note";
    const [title, body] = [document.createElement("b"), document.createElement("p")];
    title.textContent = text[`note${kind}Title`];
    body.textContent = fill(text[`note${kind}`], values);
    const session = document.createElement("span");
    session.textContent = text.noteSession;
    item.append(title, session, body);
    if (kind === "Pause") {
      const actions = document.createElement("div");
      actions.className = "actions";
      for (const [label, act] of [[text.resume, resume], [text.end, end]]) {
        const button = document.createElement("button");
        button.type = "button"; button.textContent = label; button.onclick = act;
        actions.append(button);
      }
      item.append(actions);
    }
    notes.prepend(item);
    // 只保留最近两条
    [...notes.children].slice(2).forEach((node) => node.remove());
  }
  function resume() { run.state = "growing"; run.trusted = true; run.done = false; mark("resumed"); note("Resumed"); start(); }
  function end() { run.state = "ending"; run.done = false; mark("ended"); note("Ended"); start(); }

  /** 向前推进一个采样（10 秒） */
  function step() {
    run.t += 1 / 6;
    const base = others(run.t);
    if (run.state === "before" && run.t >= 1) { run.state = "growing"; run.node = 0.6; mark("start"); }
    if (run.state === "growing") run.node += 0.93 / 6 + Math.sin(run.t * 11) * 0.02;
    if (run.state === "ending") run.node = Math.max(0, run.node * 0.45 - 0.05);
    const rest = base[0] + base[1] + base[2];
    if (run.state === "growing" && rest + run.node >= TOTAL) {
      run.node = TOTAL - rest;
      if (!run.full) { run.full = true; mark("full"); note("Full", { p: pressure(TOTAL) }); }
    }
    run.layers.push([run.t, ...base, run.node]);
    if (run.node > 0 && run.state === "growing") run.points.push([run.t, run.node]);
    const found = !run.found && leak(run.points, TOTAL - rest - run.node);
    if (found) {
      run.found = true;
      mark("found");
      const values = { from: gigabytes(found.from), to: gigabytes(found.to), n: Math.max(1, Math.floor(found.left)) };
      note("Leak", values);
      // 预计 15 分钟内用尽时才暂停
      if (mode === "pause" && !run.trusted && found.left <= 15) { run.state = "paused"; run.events.at(-1).kind = "paused"; note("Pause", values); }
    }
    if (run.t >= END) run.done = true;
  }
  const pressure = (used) => Math.round(Math.min(1, used / TOTAL) ** 2.2 * 97);

  function draw() {
    const { width, height } = chart.getBoundingClientRect(), left = 4, right = width - 74, bottom = height - 24;
    if (!width) return;
    const x = (t) => left + (t / END) * (right - left), y = (memory) => bottom - (memory / TOP) * (bottom - 8);
    chart.setAttribute("viewBox", `0 0 ${width} ${height}`);
    const parts = [], rows = run.layers.length ? run.layers : [[0, ...others(0), 0]];
    const first = [0, ...others(0), 0], all = [first, ...rows];
    let below = all.map(() => 0);
    ["system", "a", "b", "node"].forEach((name, at) => {
      const above = all.map((row, index) => below[index] + row[at + 1]);
      const line = all.map((row, index) => `${x(row[0]).toFixed(1)} ${y(above[index]).toFixed(1)}`), floor = all.map((row, index) => `${x(row[0]).toFixed(1)} ${y(below[index]).toFixed(1)}`).reverse();
      parts.push(svg("path", { class: `layer ${name}`, d: `M${line.join("L")}L${floor.join("L")}Z` }));
      if (name === "node") parts.push(svg("path", { class: "edge", d: `M${line.filter((_, index) => all[index][4] > 0).join("L") || "0 0"}` }));
      if (name !== "node") parts.push(svg("text", { class: "band", x: x(7 / 6) + 8, y: y(below[0] + first[at + 1] / 2) + 4 }, text[{ system: "system", a: "sessionA", b: "sessionB" }[name]]));
      below = above;
    });
    parts.push(svg("path", { class: "limit", d: `M${left} ${y(TOTAL)}H${right}` }), svg("text", { class: "limit-text", x: left + 8, y: y(TOTAL) - 6 }, text.limit));
    const now = all.at(-1), used = now[1] + now[2] + now[3] + now[4], at = [x(now[0]), y(used)];
    for (const event of run.events) {
      const row = all.findLast((row) => row[0] <= event.t + 1e-6), top = y(row[1] + row[2] + row[3] + row[4]);
      // 时间轴下方逐一标出，相邻的错开
      const near = x(event.t) > right - 60;
      parts.push(svg("path", { class: "tick", d: `M${x(event.t)} ${top}V${bottom}` }), svg("circle", { class: `dot ${event.kind}`, cx: x(event.t), cy: top, r: 5 }), svg("text", { class: `when ${event.kind}`, x: x(event.t), y: bottom + 17, "text-anchor": near ? "end" : "middle" }, text.marks[event.kind]));
    }
    if (now[4] > 0) {
      parts.push(svg("text", { class: "size", x: at[0] + 10, y: Math.max(20, at[1] + 6) }, now[4].toFixed(1)), svg("text", { class: "unit", x: at[0] + 10, y: Math.max(36, at[1] + 22) }, "GB"));
    }
    chart.replaceChildren(...parts);
    const percent = pressure(used);
    stage.dataset.level = percent >= 85 ? "critical" : percent >= 62 ? "warning" : "normal";
    document.getElementById("pressure").textContent = `${percent}%`;
    document.getElementById("bar").style.transform = `scaleX(${percent / 100})`;
    document.getElementById("minute").textContent = fill(text.minute, { n: Math.floor(run.t) });
  }

  let frame = 0, before = 0, visible = true;
  function tick(now) {
    frame = 0;
    const steps = Math.min(4, Math.floor((now - before) / (1000 / 6)));
    if (steps) { before = now - ((now - before) % (1000 / 6)); for (let at = 0; at < steps && !run.done; at++) step(); draw(); }
    if (!run.done && visible) frame = requestAnimationFrame(tick);
  }
  function start() {
    // 不播放动画时直接到结尾
    if (still) { while (!run.done) step(); draw(); return; }
    if (!frame && visible && !run.done) { before = performance.now(); frame = requestAnimationFrame(tick); }
  }
  function choose(next) {
    mode = next;
    document.querySelectorAll("[data-mode]").forEach((node) => node.setAttribute("aria-pressed", String(node.dataset.mode === mode)));
    begin(); draw(); start();
  }
  document.querySelectorAll("[data-mode]").forEach((node) => { node.onclick = () => choose(node.dataset.mode); });
  document.getElementById("replay").onclick = () => choose(mode);
  new ResizeObserver(draw).observe(chart);
  new IntersectionObserver(([entry]) => { visible = entry.isIntersecting; start(); }).observe(stage);
  begin();
  choose("pause");
} else {
  // 由 node site/demo.js 核对：只有最后一种判定为泄漏
  const found = Object.fromEntries(Object.entries(curves).map(([name, curve]) => [name, Boolean(leak(trace(curve)))]));
  console.log(found);
  if (found.compile || found.gc || found.load || !found.leak) process.exit(1);
}
