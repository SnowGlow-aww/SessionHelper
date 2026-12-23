// 水滴透镜：标签栏或分段控件中表示当前项的一块。静止时是一片平的高亮；切换时抬起成透明的水滴，
// 放大并折射经过的图标与文字，流动到新的一项后落回；按住可以拖动，松手选中所在的一项。
//
// 思路取自 liquid-glass 的 glass-lens.ts（MIT，版本 d707245），绘制与手势为重写。

import { clamp, lerp, newLast, newTex, rubber, spring, type Engine, type Rgba, type Spring } from './engine'
import { LENS_DARK, LENS_LIGHT, resolve, type Looks } from './look'
import { dprOf, layerOf, MARK, newCanvas, optics, place } from './layer'
import { drawDom, type Options } from './dom-snapshot'
import { add, bandOf, dark, farMap, farPicture, farTex, reducedMotion, release, remove, rgba, skipping, stats, viewport, wake, type View } from './stage'

export type LensOptions = Looks & {
  /** 各项的选择器，或取得各项的函数。默认：带 role=tab / role=radio 的后代，没有则为直属的 a 与 button。 */
  items?: string | (() => HTMLElement[])
  /** 当前项；省略则由 aria-current、aria-selected、aria-pressed、aria-checked 得出，并随之变化。 */
  selected?: number
  /** 点按或拖动后选中了某一项。返回 false 表示不接受，透镜退回原处。省略时改为触发该项的 click。 */
  onSelect?: (index: number, item: HTMLElement) => unknown
}
const CHOSEN = ['aria-current', 'aria-selected', 'aria-pressed', 'aria-checked']
const isChosen = (el: Element) => CHOSEN.some((name) => !['false', null, ''].includes(el.getAttribute(name)))
const PAD = { x: 18, top: 16, bottom: 26 }

type Slot = { el: HTMLElement; x: number; y: number; w: number; h: number; r: number }
const lenses = new WeakMap<HTMLElement, Lens>()
export const lens = (host: HTMLElement, options: LensOptions = {}) => {
  const own = lenses.get(host)
  if (!own) return new Lens(host, options)
  own.update(options)
  add(own)
  return own
}

export class Lens implements View {
  readonly fixed = false
  readonly late = true
  readonly need = null
  stale = true
  /** 当前项。 */
  index = -1
  private canvas: HTMLCanvasElement
  private ctx: CanvasRenderingContext2D
  private pill = document.createElement('span')
  private slots: Slot[] = []
  private box = { x: 0, y: 0, w: 0, h: 0 }
  private pad = { l: PAD.x, r: PAD.x }
  private last = newLast()
  private live = false
  private active = false
  private shown = false
  private x: Spring = { x: 0, v: 0 }
  private w: Spring = { x: 0, v: 0 }
  private rise: Spring = { x: 0, v: 0 }
  private touch: { id: number; x: number; to: number; moved: boolean } | null = null
  private known = -2
  private rest = ''
  private chosen = ''
  private fill: Rgba = [0, 0, 0, 0]
  private back = { canvas: document.createElement('canvas'), tex: newTex(), key: '', at: 0 }
  private front = { canvas: document.createElement('canvas'), tex: newTex(), stale: true }
  private touchAction: string

  constructor(readonly host: HTMLElement, private options: LensOptions) {
    this.canvas = newCanvas(host, 'lens')
    this.ctx = this.canvas.getContext('2d')!
    this.pill.setAttribute('data-glass-pill', '')
    this.pill.setAttribute('aria-hidden', 'true')
    this.touchAction = host.style.touchAction
    host.addEventListener('pointerdown', this.down)
    lenses.set(host, this)
    if (options.selected !== undefined) this.index = options.selected
    add(this)
  }
  update = (options: LensOptions) => {
    this.options = { ...this.options, ...options }
    if (options.selected !== undefined) this.select(options.selected)
    this.stale = true
    wake()
  }
  /** 移到某一项；animate 为 false 时直接到位。 */
  select = (index: number, animate = true) => {
    if (index === this.index) return
    if (animate && this.live && !reducedMotion.matches && this.slots[this.index] && this.slots[index]) this.start()
    this.index = index
    if (!this.active) this.settle()
    // 页内的分段控件随页面滚动：重新定位，透镜才会折射现在所在之处
    this.stale = true
    wake()
  }
  detach = () => {
    remove(this)
    lenses.delete(this.host)
    this.host.removeEventListener('pointerdown', this.down)
    this.release()
    this.canvas.remove()
    this.pill.remove()
    if (!this.host.querySelector(`:scope > [${MARK}]`)) this.host.removeAttribute('data-glass-host')
  }

  private items() {
    const { items } = this.options
    if (typeof items === 'function') return items()
    if (items) return [...this.host.querySelectorAll<HTMLElement>(items)]
    const marked = [...this.host.querySelectorAll<HTMLElement>('[role=tab], [role=radio]')]
    return marked.length ? marked : [...this.host.querySelectorAll<HTMLElement>(':scope > a, :scope > button')]
  }

  measure() {
    this.locate()
    this.front.stale = true
  }
  private locate() {
    const { host, canvas, pill } = this
    const layer = layerOf(host)
    if (pill.parentElement !== host) host.append(pill)
    if (canvas.parentElement !== host) host.append(canvas)
    const items = this.items()
    const rect = layer?.need ? { left: layer.box.x, top: layer.box.y, width: layer.box.w, height: layer.box.h } : host.getBoundingClientRect()
    this.box = { x: rect.left, y: rect.top, w: rect.width, h: rect.height }
    const style = getComputedStyle(host)
    const round = parseFloat(style.borderTopLeftRadius) || 0
    this.slots = items.map((el) => {
      const r = el.getBoundingClientRect()
      const y = r.top - rect.top
      el.setAttribute('data-glass-item', '')
      return { el, x: r.left - rect.left + r.width / 2, y: y + r.height / 2, w: r.width, h: r.height, r: clamp(Math.min(round, rect.height / 2) - y, 0, Math.min(r.width, r.height) / 2) }
    })
    const fixed = layer?.fixed || style.position === 'fixed'
    host.style.touchAction = fixed ? 'none' : 'pan-y'
    const room = (v: number) => Math.min(PAD.x, Math.max(0, Math.floor(v)))
    this.pad = { l: room(rect.left), r: room(document.documentElement.clientWidth - rect.left - rect.width) }
    if (!this.live) {
      this.live = true
      host.setAttribute('data-glass-lens', '')
    }
    // 页面自行切换了当前项
    const dom = items.findIndex(isChosen)
    if (dom !== this.known) {
      this.known = dom
      if (dom >= 0 && !this.touch && this.options.selected === undefined) this.index < 0 ? (this.index = dom) : this.select(dom)
    }
    if (!this.active) {
      const on = this.slots[this.index]
      const off = this.slots.find((s, i) => i !== this.index)
      if (on) this.chosen = getComputedStyle(on.el).color
      this.rest = off && !isChosen(off.el) ? getComputedStyle(off.el).color : this.rest || this.chosen
      host.style.setProperty('--glass-rest', this.rest)
      this.fill = rgba(getComputedStyle(pill).backgroundColor)
      this.settle()
    }
  }

  /** 平的高亮放到当前项之下。 */
  private settle() {
    const s = this.slots[this.index]
    const { host, pill } = this
    pill.hidden = !s
    if (!s) return
    place(pill as unknown as HTMLCanvasElement, s.x - s.w / 2 - host.clientLeft, s.y - s.h / 2 - host.clientTop, s.w, s.h)
    pill.style.borderRadius = `${s.r}px`
  }

  private start() {
    if (this.active) return
    const s = this.slots[this.index]
    if (!s) return
    this.active = true
    this.x = { x: s.x, v: 0 }
    this.w = { x: s.w, v: 0 }
    this.rise = { x: 0, v: 0 }
    this.back.key = ''
    wake()
  }
  private stop() {
    this.active = this.shown = false
    this.settle()
    this.host.removeAttribute('data-glass-moving')
    this.ctx.clearRect(0, 0, this.canvas.width, this.canvas.height)
    this.last = newLast()
    this.stale = true
  }

  // ── 手势 ──

  private nearest(x: number) {
    let best = 0
    this.slots.forEach((s, i) => Math.abs(s.x - x) < Math.abs(this.slots[best].x - x) && (best = i))
    return best
  }
  private down = (e: PointerEvent) => {
    if (e.button || this.touch || !this.live || reducedMotion.matches || !this.slots[this.index]) return
    // （页内的分段控件随页面滚动，按下时再定位）
    if (!this.active) this.locate()
    const x = e.clientX - this.box.x
    const to = this.slots.findIndex((s) => s.el.contains(e.target as Node))
    if (to < 0 && !this.host.contains(e.target as Node)) return
    this.touch = { id: e.pointerId, x, to: to < 0 ? this.nearest(x) : to, moved: false }
    this.start()
    addEventListener('pointermove', this.move, { passive: true })
    addEventListener('pointerup', this.up)
    addEventListener('pointercancel', this.up)
    wake()
  }
  private move = (e: PointerEvent) => {
    const t = this.touch
    if (!t || e.pointerId !== t.id) return
    const x = e.clientX - this.box.x
    if (!t.moved && Math.abs(x - t.x) < 6) return
    t.moved = true
    t.x = x
    t.to = this.nearest(x)
    wake()
  }
  private up = (e: PointerEvent) => {
    const t = this.touch
    if (!t || e.pointerId !== t.id) return
    this.release()
    if (e.type === 'pointercancel') return
    const slot = this.slots[t.to]
    if (!slot) return
    try {
      if ((t.moved && t.to === this.index) || slot.el.matches(':disabled, [aria-disabled=true]')) return
      const before = this.index
      this.index = t.to
      const { onSelect } = this.options
      if (!onSelect) slot.el.click()
      else if (onSelect(t.to, slot.el) === false) this.index = before
      if (this.options.selected !== undefined) this.options.selected = this.index
    } finally {
      // 页面的处理可能很慢，等它结束再开始计时
      this.swallow()
    }
  }
  /** 随后浏览器还会发出一次 click（按下与松开在同一项时）：已代为触发，那一次略去。宿主可能已被页面换掉，故在窗口上拦截。 */
  private swallow() {
    const stop = (e: MouseEvent) => {
      if (!e.isTrusted || !e.detail) return
      e.preventDefault()
      e.stopImmediatePropagation()
      end()
    }
    const end = () => {
      clearTimeout(timer)
      removeEventListener('click', stop, true)
      removeEventListener('pointerdown', end, true)
    }
    const timer = setTimeout(end, 400)
    addEventListener('click', stop, true)
    addEventListener('pointerdown', end, true)
  }
  private release() {
    this.touch = null
    removeEventListener('pointermove', this.move)
    removeEventListener('pointerup', this.up)
    removeEventListener('pointercancel', this.up)
    wake()
  }

  // ── 动作与绘制 ──

  step(dt: number) {
    if (!this.active) return false
    const t = this.touch
    const to = this.slots[t ? t.to : this.index]
    if (!to) {
      this.stop()
      return false
    }
    let goal = to.x
    if (t?.moved) {
      const first = this.slots[0].x
      const end = this.slots[this.slots.length - 1].x
      goal = clamp(t.x, first, end)
      goal += rubber(t.x - goal, 14)
    }
    const a = t?.moved ? spring(this.x, goal, 34, 0.86, dt, 0.05) : spring(this.x, goal, 19, 0.76, dt, 0.05)
    const b = spring(this.w, to.w, 22, 1, dt, 0.05)
    const far = Math.abs(this.x.x - goal) > to.w * 0.3 || Math.abs(this.x.v) > 420
    const up = !!t || far
    const c = spring(this.rise, up ? 1 : 0, up ? 28 : 19, up ? 0.62 : 0.82, dt)
    if (!a && !b && !c && !t) {
      this.stop()
      return false
    }
    return a || b || c
  }

  private size() {
    const w = this.box.w + this.pad.l + this.pad.r
    const h = this.box.h + PAD.top + PAD.bottom
    return { w, h, dpr: dprOf(w, h) }
  }
  private begin(canvas: HTMLCanvasElement) {
    const { w, h, dpr } = this.size()
    const W = Math.round(w * dpr)
    const H = Math.round(h * dpr)
    if (canvas.width !== W || canvas.height !== H) {
      canvas.width = W
      canvas.height = H
    }
    const ctx = canvas.getContext('2d')!
    ctx.setTransform(1, 0, 0, 1, 0, 0)
    ctx.globalAlpha = 1
    ctx.clearRect(0, 0, W, H)
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    const left = this.box.x - this.pad.l
    const top = this.box.y - PAD.top
    const options: Options = {
      origin: { left, top },
      region: { left, top, right: left + w, bottom: top + h },
      density: dpr,
      onStale: () => {
        this.front.stale = true
        wake()
      },
    }
    return { ctx, w, h, left, top, options }
  }
  private paintFront() {
    const { ctx, options } = this.begin(this.front.canvas)
    options.recolor = (c) => (c === this.rest ? this.chosen : c)
    for (const s of this.slots) drawDom(ctx, s.el, options, true)
    this.front.stale = false
  }
  private paintBack() {
    const { ctx, w, h, left, top, options } = this.begin(this.back.canvas)
    const layer = layerOf(this.host)
    const band = layer && bandOf(layer)
    const far = farPicture()
    const fx = far.width / viewport.w
    const fy = far.height / viewport.h
    ctx.drawImage(far, left * fx, top * fy, w * fx, h * fy, 0, 0, w, h)
    if (band && layer.need) {
      const k = band.density
      const { canvas, box } = band.pic!
      ctx.drawImage(canvas, (left + scrollX - box.left) * k, (top + scrollY - box.top) * k, w * k, h * k, 0, 0, w, h)
      const c = layer.canvas
      ctx.drawImage(c, this.pad.l - layer.pad.l, PAD.top - layer.pad.t, layer.box.w + layer.pad.l + layer.pad.r, layer.box.h + layer.pad.t + layer.pad.b)
      return
    }
    // 宿主不是玻璃：连同它自己的底色，按页面现在的样子画一份
    const skip = skipping(this.host)
    options.skip = (el, style) => el !== this.host && (el === this.canvas || el === this.pill || this.slots.some((s) => s.el === el) || skip(el, style))
    drawDom(ctx, document.body, options, false)
  }

  draw(engine: Engine) {
    const slot = this.slots[this.index]
    if (!slot) return
    // 标签层静止时就备好：其中的 SVG 要先载入，否则首次抬起时图标会缺，也会顿一下
    if (this.front.stale || !this.front.tex.tex) {
      this.paintFront()
      engine.upload(this.front.tex, this.front.canvas, true)
    }
    if (!this.active) return
    const layer = layerOf(this.host)
    if (layer && !layer.need) return
    const { w, h, dpr } = this.size()
    const key = layer ? `${layer.version}|${bandOf(layer)?.pic?.tex.version}|${w}|${h}` : `own|${w}|${h}`
    // 移动期间背后的图无须逐帧更新：隔着玻璃看不出，而每次上传都会占去数毫秒
    const now = performance.now()
    if (!this.back.tex.tex || !this.back.key || (key !== this.back.key && now - this.back.at > 120)) {
      this.back.key = key
      this.back.at = now
      this.paintBack()
      engine.upload(this.back.tex, this.back.canvas, true)
    }
    const look = resolve({ light: LENS_LIGHT, dark: LENS_DARK }, this.options, dark)
    const rise = clamp(this.rise.x, -0.1, 1.2)
    const k = clamp(rise)
    // 快的时候沿路拉长、略扁，像水滴
    const pull = clamp(Math.abs(this.x.v) / 2600, 0, 0.2) * k
    const hx = (this.w.x / 2) * (1 + 0.08 * rise) * (1 + pull)
    const hy = lerp(slot.h / 2, this.box.h / 2 + 5, rise) * (1 - 0.5 * pull)
    const scale = [1 / w, 1 / h] as const
    place(this.canvas, -this.pad.l - this.host.clientLeft, -PAD.top - this.host.clientTop, w, h)
    const drawn = engine.draw(this.ctx, {
      w,
      h,
      dpr,
      body: [this.pad.l + this.x.x, PAD.top + slot.y, hx, hy],
      radius: Math.min(lerp(slot.r, Math.min(hx, hy), k), hx, hy),
      ...optics(look, hx, hy, rgba(look.tint), k),
      glow: [0, 0, 1, 0],
      white: 0,
      page: this.back.tex,
      pageMap: [0, 0, ...scale],
      density: dpr,
      far: farTex(),
      farMap: farMap(this.box.x - this.pad.l, this.box.y - PAD.top),
      front: this.front.tex,
      frontMap: [0, 0, ...scale],
      pill: [this.fill[0], this.fill[1], this.fill[2], this.fill[3] * (1 - k)],
    }, this.last)
    if (drawn) stats.draws++
    if (!drawn || this.shown) return
    this.shown = true
    this.host.setAttribute('data-glass-moving', '')
  }

  off() {
    this.active = this.shown = this.live = false
    for (const { canvas, tex } of [this.back, this.front]) {
      release(tex)
      canvas.width = canvas.height = 0
    }
    this.back.key = ''
    this.canvas.width = this.canvas.height = 0
    this.last = newLast()
    this.known = -2
    this.host.removeAttribute('data-glass-lens')
    this.host.removeAttribute('data-glass-moving')
    this.host.style.touchAction = this.touchAction
    this.host.style.removeProperty('--glass-rest')
    for (const s of this.slots) s.el.removeAttribute('data-glass-item')
    this.pill.remove()
  }
}
