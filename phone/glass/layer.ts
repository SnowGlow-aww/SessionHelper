// 把一个元素变成玻璃：画布垫在它的内容之下，元素自己的底色、边框与阴影由玻璃代替。
//
// 按压的胀大、拖拽的橡皮筋与受光取自 liquid-glass 的 glass-layer.ts 与 engine.ts（MIT，版本 d707245）。

import { clamp, newLast, rubber, spring, type Engine, type Frame, type Rgba, type Spring } from './engine'
import { DARK, LIGHT, resolve, type Look, type Looks } from './look'
import { add, bandOf, dark, farMap, farTex, pageMap, reducedMotion, remove, rgba, stats, viewport, wake, type View } from './stage'
import type { Rect } from './dom-snapshot'

export type LayerOptions = Looks & {
  /** 按下时：'swell' 胀大并可被拖动少许（按钮的默认值），'light' 只在按处受光，false 没有反应。 */
  respond?: 'swell' | 'light' | false
}

export const dprOf = (w: number, h: number) => Math.min(devicePixelRatio || 1, w * h > 90_000 ? 2 : 3)
export const MARK = 'data-glass-canvas'
export function newCanvas(host: HTMLElement, name: string) {
  const canvas = document.createElement('canvas')
  canvas.setAttribute(MARK, name)
  canvas.setAttribute('aria-hidden', 'true')
  canvas.width = canvas.height = 0
  host.setAttribute('data-glass-host', '')
  return canvas
}
export function place(canvas: HTMLCanvasElement, left: number, top: number, w: number, h: number) {
  const s = canvas.style
  s.left = `${left}px`
  s.top = `${top}px`
  s.width = `${w}px`
  s.height = `${h}px`
}
/** 外观换算成着色器的各项；`k` 为透镜抬起的程度（玻璃层恒为 1）。 */
export function optics(look: Look, hx: number, hy: number, tint: Rgba, k = 1): Pick<Frame, 'bezel' | 'frost' | 'tint' | 'rim' | 'shadow'> {
  const depth = clamp(look.depth, 0.02, 1) * Math.min(hx, hy)
  return {
    bezel: [depth, look.refraction * 0.5 * depth * k, 1 + (look.zoom - 1) * k, 0.22 * look.dispersion],
    frost: [look.blur * k, look.edgeBlur * k, 1 + (look.saturation - 1) * k],
    tint: [tint[0], tint[1], tint[2], clamp(look.cover) * tint[3] * k],
    rim: [look.shine * k, look.shade * k, look.sheen * k, look.line * k],
    shadow: [look.shadow * k, look.shadowBlur, look.shadowOffset],
  }
}

const layers = new WeakMap<HTMLElement, Layer>()
export const layerOf = (host: HTMLElement) => layers.get(host)
export const attach = (host: HTMLElement, options: LayerOptions = {}) => {
  const own = layers.get(host)
  if (!own) return new Layer(host, options)
  own.update(options)
  add(own)
  return own
}

export class Layer implements View {
  readonly canvas: HTMLCanvasElement
  private ctx: CanvasRenderingContext2D
  fixed = false
  rides = false
  need: Rect | null = null
  stale = true
  /** 玻璃在窗口中的位置（静止时）与画布四周的余地。 */
  box = { x: 0, y: 0, w: 0, h: 0, r: 0 }
  pad = { l: 0, t: 0, r: 0, b: 0 }
  /** 每画一次加一：透镜据此重取。 */
  version = 0
  look: Look = LIGHT
  private tint: Rgba = [1, 1, 1, 1]
  private last = newLast()
  private ready = false
  private press: Spring = { x: 0, v: 0 }
  private pullX: Spring = { x: 0, v: 0 }
  private pullY: Spring = { x: 0, v: 0 }
  private glow: Spring = { x: 0, v: 0 }
  private spread: Spring = { x: 0, v: 0 }
  private held = false
  private holdUntil = 0
  private at = { x: 0, y: 0 }
  private from = { id: -1, x: 0, y: 0, dx: 0, dy: 0 }
  private sx = 1
  private sy = 1
  private written = ''
  private ownTranslate: string[] | null = null

  constructor(readonly host: HTMLElement, public options: LayerOptions) {
    this.canvas = newCanvas(host, 'layer')
    this.ctx = this.canvas.getContext('2d')!
    // 放在最后：页面若按次序取用宿主的子节点（第几个标签），不受影响
    host.append(this.canvas)
    host.addEventListener('pointerdown', this.down)
    layers.set(host, this)
    add(this)
  }
  update = (options: LayerOptions) => {
    this.options = { ...this.options, ...options }
    this.stale = true
    wake()
  }
  /** 应答一次：胀大片刻并从中心亮起。 */
  pulse = () => {
    if (reducedMotion.matches) return
    this.holdUntil = performance.now() + 160
    this.light(0, 0)
  }
  detach = () => {
    remove(this)
    layers.delete(this.host)
    this.host.removeEventListener('pointerdown', this.down)
    this.lift()
    this.canvas.remove()
    if (!this.host.querySelector(`:scope > [${MARK}]`)) this.host.removeAttribute('data-glass-host')
  }

  private get respond() {
    return this.options.respond ?? (this.host.matches('button, a, summary, [role=button]') ? 'swell' : false)
  }
  private light(x: number, y: number) {
    if (this.glow.x < 0.08) this.spread.x = this.spread.v = 0
    this.at = { x, y }
    this.glow.v += 1
    this.holdUntil = Math.max(this.holdUntil, performance.now() + 120)
    wake()
  }
  private down = (e: PointerEvent) => {
    if (!this.respond || e.button || this.held || reducedMotion.matches || !this.ready || this.host.matches(':disabled, [aria-disabled=true]')) return
    this.held = true
    this.from = { id: e.pointerId, x: e.clientX, y: e.clientY, dx: 0, dy: 0 }
    this.light(e.clientX - this.box.x - this.box.w / 2, e.clientY - this.box.y - this.box.h / 2)
    addEventListener('pointermove', this.move, { passive: true })
    addEventListener('pointerup', this.lift)
    addEventListener('pointercancel', this.lift)
  }
  private move = (e: PointerEvent) => {
    if (e.pointerId !== this.from.id) return
    this.from.dx = e.clientX - this.from.x
    this.from.dy = e.clientY - this.from.y
    wake()
  }
  private lift = (e?: PointerEvent) => {
    if (e && e.pointerId !== this.from.id) return
    this.held = false
    removeEventListener('pointermove', this.move)
    removeEventListener('pointerup', this.lift)
    removeEventListener('pointercancel', this.lift)
    wake()
  }

  measure() {
    const { host, canvas } = this
    if (canvas.parentElement !== host) host.append(canvas)
    const style = getComputedStyle(host)
    this.fixed = this.rides = false
    for (let el: Element | null = host; el; el = el.parentElement) {
      const position = el === host ? style.position : getComputedStyle(el).position
      if (position === 'fixed') this.fixed = true
      if (position === 'sticky') this.fixed = this.rides = true
    }
    const rect = host.getBoundingClientRect()
    const w = rect.width / this.sx
    const h = rect.height / this.sy
    const x = rect.left + rect.width / 2 - this.pullX.x - w / 2
    const y = rect.top + rect.height / 2 - this.pullY.x - h / 2
    if (w < 4 || h < 4 || style.visibility === 'hidden' || (!this.fixed && (y > viewport.h + 60 || y + h < -60))) {
      this.need = null
      return
    }
    const radius = style.borderTopLeftRadius
    const r = Math.min(radius.endsWith('%') ? (Math.min(w, h) * parseFloat(radius)) / 100 : parseFloat(radius) || 0, w / 2, h / 2)
    this.box = { x, y, w, h, r }
    const look = (this.look = resolve({ light: LIGHT, dark: DARK }, this.options, dark))
    canvas.style.color = look.tint
    this.tint = rgba(getComputedStyle(canvas).color)
    // 画布要容得下投影，但不越出窗口左右，否则会算进页面的宽度
    const reach = look.shadow > 0 ? Math.ceil(look.shadowBlur) + 1 : 3
    const side = (room: number) => Math.min(reach, Math.max(0, Math.floor(room)))
    this.pad = { l: side(x), r: side(document.documentElement.clientWidth - x - w), t: Math.max(3, reach - Math.floor(look.shadowOffset)), b: reach + Math.ceil(look.shadowOffset) }
    const { l, t, r: right, b } = this.pad
    place(canvas, -l - host.clientLeft, -t - host.clientTop, w + l + right, h + t + b)
    const m = Math.ceil(look.blur * 2.4 + 6)
    this.need = { left: x - m, top: y - m, right: x + w + m, bottom: y + h + m }
  }

  step(dt: number) {
    const swells = this.respond === 'swell'
    const now = performance.now()
    const down = this.held || now < this.holdUntil
    const small = Math.max(this.box.w, this.box.h) <= 80
    const limit = small ? 4 + 0.15 * this.box.w : 5
    const a = spring(this.press, down ? 1 : 0, 24, 0.5, dt, 3e-3)
    const b = spring(this.pullX, this.held && swells ? rubber(this.from.dx, limit) : 0, this.held ? 26 : 18, this.held ? 1 : 0.5, dt, 0.02)
    const c = spring(this.pullY, this.held && swells ? rubber(this.from.dy, limit) : 0, this.held ? 26 : 18, this.held ? 1 : 0.5, dt, 0.02)
    const d = spring(this.glow, down ? 1 : 0, down ? 28 : 8, 1, dt, 4e-3)
    const e = spring(this.spread, this.glow.x > 0.01 ? 1 : 0, 9, 1, dt)
    let sx = 1
    let sy = 1
    if (swells) {
      const grow = this.press.x * Math.min(0.1, 12 / Math.max(this.box.w, 1))
      const kx = Math.min(0.2, (0.5 * Math.abs(this.pullX.x)) / Math.max(this.box.w, 1))
      const ky = Math.min(0.2, (0.5 * Math.abs(this.pullY.x)) / Math.max(this.box.h, 1))
      sx = ((1 + grow) * (1 + kx)) / Math.sqrt(1 + ky)
      sy = ((1 + grow) * (1 + ky)) / Math.sqrt(1 + kx)
      const still = !a && !b && !c && !down
      const next = still ? '' : `${sx.toFixed(4)} ${sy.toFixed(4)}|${this.pullX.x.toFixed(2)}px|${this.pullY.x.toFixed(2)}px`
      if (next !== this.written) {
        const s = this.host.style
        if (!this.written) {
          const own = getComputedStyle(this.host).translate
          this.ownTranslate = !own || own === 'none' ? null : own.split(' ')
        }
        this.written = next
        const [scale, x, y] = next.split('|')
        s.scale = scale
        s.translate = !next ? '' : this.ownTranslate ? `calc(${this.ownTranslate[0]} + ${x}) calc(${this.ownTranslate[1] ?? '0px'} + ${y})` : `${x} ${y}`
      }
      if (still) sx = sy = 1
    }
    this.sx = sx
    this.sy = sy
    return a || b || c || d || (e && this.glow.x > 0.01) || down
  }

  draw(engine: Engine) {
    const band = bandOf(this)
    if (!this.need || !band) return
    const { box, pad, look, sx, sy } = this
    const w = box.w + pad.l + pad.r
    const h = box.h + pad.t + pad.b
    const cx = pad.l + box.w / 2
    const cy = pad.t + box.h / 2
    // 画布随宿主胀大：由画布坐标换算到窗口时一并计入，折射的仍是实际位置上的内容
    const x = box.x + box.w / 2 + this.pullX.x - cx * sx
    const y = box.y + box.h / 2 + this.pullY.x - cy * sy
    const small = Math.min(box.w, box.h)
    const light = 0.25 + 3.9 * look.press
    const drawn = engine.draw(this.ctx, {
      w,
      h,
      dpr: dprOf(w, h),
      body: [cx, cy, box.w / 2, box.h / 2],
      radius: box.r,
      ...optics(look, box.w / 2, box.h / 2, this.tint),
      glow: [this.at.x, this.at.y, small * (0.8 + 0.9 * this.spread.x), Math.max(0, this.glow.x) * light],
      white: look.press / light,
      page: band.pic!.tex,
      pageMap: pageMap(band, x, y, sx, sy),
      density: band.density,
      far: farTex(),
      farMap: farMap(x, y, sx, sy),
    }, this.last)
    if (!drawn) return
    stats.draws++
    this.version++
    if (this.ready) return
    this.ready = true
    this.host.setAttribute('data-glass-ready', '')
  }

  off() {
    this.ready = false
    this.last = newLast()
    this.need = null
    this.host.removeAttribute('data-glass-ready')
    if (this.written) this.host.style.scale = this.host.style.translate = this.written = ''
    this.sx = this.sy = 1
    for (const s of [this.press, this.pullX, this.pullY, this.glow, this.spread]) s.x = s.v = 0
    // 立即归还画布的内存：iOS 对全页画布的总量有限制，不能等回收
    this.canvas.width = this.canvas.height = 0
  }
}
