// 舞台：帧循环、对页面的观察，以及玻璃背后那张页面的图。
//
// 图分两层：随内容滚动的一层（Band，比玻璃高出一段，滚动时只移动取样位置），
// 与固定不动的背景一层（far，整个窗口，半分辨率）。没有变化时不请求任何一帧。

import { createEngine, newTex, type Engine, type Rgba, type Tex } from './engine'
import { drawDom, drawFar, forgetSvg, isVisible, paintBackgrounds, type Far, type Rect } from './dom-snapshot'

export type View = {
  host: HTMLElement
  /** 随窗口固定（而不是随页面滚动）。 */
  fixed: boolean
  /** 吸附的：滚动时位置可能变，须重新测量。 */
  rides?: boolean
  /** 排在其余的之后绘制（透镜要取用刚画好的玻璃）。 */
  late?: boolean
  /** 玻璃取用的范围，窗口坐标；null 为此刻不需要图。 */
  need: Rect | null
  /** 尺寸、外观要重新读取。 */
  stale: boolean
  /** 恢复 CSS 外观（不支持、过慢、上下文丢失）；下一次绘制时再接管。 */
  off: () => void
  measure: () => void
  step: (dt: number) => boolean
  draw: (engine: Engine) => void
}

/** 图上下各多画这么多（CSS 像素）：滚动这么远才需要重画一次。 */
const SLACK = 420
/** 内容变化后重画的间隔（毫秒），实际取它与单次耗时数倍中较大的。 */
const GAP = 90
/** 等待图形载入的上限（毫秒）。 */
const HOLD = 250
/** 图的密度上限：模糊之后看不出更细的差别；而在 WebKit 中，把图交给显卡是最费时的一步，时间与像素数成正比。 */
const PAGE_DPR = 1
/** 滚动或过渡期间沿用原来的图，至多这么久（毫秒）更新一次；停下后随即更新。 */
const STILL = 600
const FAR_SCALE = 0.5

/** `box` 为画布上所画的范围（文档坐标）。 */
type Pic = { canvas: HTMLCanvasElement; ctx: CanvasRenderingContext2D; tex: Tex; box: Rect }
const newPic = (): Pic => {
  const canvas = document.createElement('canvas')
  return { canvas, ctx: canvas.getContext('2d')!, tex: newTex(), box: { left: 0, top: 0, right: 1, bottom: 1 } }
}
export type Band = {
  views: Set<View>
  wide: Pic
  tight: Pic
  /** 现用的图、它的密度与所含的范围（文档坐标）。 */
  pic: Pic | null
  density: number
  box: Rect
  at: number
  cost: number
  stale: boolean
  /** 新图中有图形尚未载入，暂且沿用原来的图：自此刻起（0 为没有）。 */
  held: number
  /** 会随窗口固定的内容（吸顶的标题等）：到了玻璃背后时，图不能随滚动沿用。 */
  pinned: Element[]
  sx: number
  sy: number
}

export const reducedTransparency = matchMedia('(prefers-reduced-transparency: reduce)')
export const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)')

let webgl2: boolean | null = null
const hasWebgl2 = () => {
  if (webgl2 === null) {
    try {
      const gl = document.createElement('canvas').getContext('webgl2')
      webgl2 = !!gl
      gl?.getExtension('WEBGL_lose_context')?.loseContext()
    } catch {
      webgl2 = false
    }
  }
  return webgl2
}
/** 本次过慢，已停用。 */
let slow = false
export const supported = () => hasWebgl2() && !reducedTransparency.matches && !slow

const views = new Set<View>()
let bands: Band[] = []
let regroup = false
let engine: Engine | null = null
/** 固定的背景，及由它得出的主题。 */
const far = { pic: null as Pic | null, items: [] as Far[], stale: true }
export let dark = false
export const farTex = () => far.pic!.tex
export const farPicture = () => far.pic!.canvas
export const viewport = { w: innerWidth, h: innerHeight }
/** 窗口的高度。iOS 中双指放大时 innerWidth 与 innerHeight 会一同缩小，而固定的元素仍按原来的窗口排布，故按宽度还原。 */
const tall = () => {
  const w = document.documentElement.clientWidth
  return (visualViewport?.scale ?? 1) > 1.01 && innerWidth < w * 0.99 ? Math.round((innerHeight * w) / innerWidth) : innerHeight
}

const probe = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!
const colors = new Map<string, Rgba>()
/** 已算出的 CSS 颜色 → 0–1 的 RGBA。 */
export function rgba(css: string): Rgba {
  let c = colors.get(css)
  if (!c) {
    if (colors.size > 200) colors.clear()
    probe.canvas.width = probe.canvas.height = 1
    probe.fillStyle = css
    probe.fillRect(0, 0, 1, 1)
    const [r, g, b, a] = probe.getImageData(0, 0, 1, 1).data
    colors.set(css, (c = [r / 255, g / 255, b / 255, a / 255]))
  }
  return c
}

const meets = (a: Rect, b: Rect) => a.right > b.left && a.left < b.right && a.bottom > b.top && a.top < b.bottom
const zOf = (el: Element) => parseInt(getComputedStyle(el).zIndex, 10) || 0

/** 不画进图里的：玻璃自己与其他玻璃、标明略过的，以及盖在玻璃之上的浮层。 */
const isFixed = (el: Element) => [...views].some((v) => v.host === el && v.fixed)
export function skipping(host: HTMLElement) {
  let top = host
  for (let el = host.parentElement; el; el = el.parentElement) if (getComputedStyle(el).position === 'fixed') top = el
  const z = zOf(top)
  return (el: Element, style: CSSStyleDeclaration) => {
    if (el === host || el.hasAttribute('data-glass-skip') || (el.hasAttribute('data-glass-host') && isFixed(el))) return true
    if (style.position !== 'fixed' || el.contains(host)) return false
    if (el.matches(':is(:modal, :popover-open)')) return true
    const own = parseInt(style.zIndex, 10) || 0
    return own > z || (own === z && !!(top.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING))
  }
}

/** 页面的底：html 的背景，没有则取 body 的（CSS 即是如此上推的）。 */
function groundOf() {
  const html = getComputedStyle(document.documentElement)
  if (isVisible(html.backgroundColor) || html.backgroundImage !== 'none') return { style: html, body: false }
  return { style: getComputedStyle(document.body), body: true }
}

function takeFar() {
  far.stale = false
  far.pic ??= newPic()
  const { canvas, ctx, tex } = far.pic
  const w = Math.max(2, Math.round(viewport.w * FAR_SCALE))
  const h = Math.max(2, Math.round(viewport.h * FAR_SCALE))
  if (canvas.width !== w || canvas.height !== h) {
    canvas.width = w
    canvas.height = h
  }
  const { style } = groundOf()
  const scheme = getComputedStyle(document.documentElement).colorScheme
  const base = /dark/.test(scheme) && (!/light/.test(scheme) || matchMedia('(prefers-color-scheme: dark)').matches) ? '#121212' : '#fff'
  ctx.setTransform(1, 0, 0, 1, 0, 0)
  ctx.globalAlpha = 1
  for (const color of [base, style.backgroundColor]) {
    ctx.fillStyle = color
    ctx.fillRect(0, 0, w, h)
  }
  const [r, g, b, a] = rgba(style.backgroundColor)
  ctx.setTransform(w / viewport.w, 0, 0, h / viewport.h, 0, 0)
  const all = { x: 0, y: 0, w: viewport.w, h: viewport.h }
  const onStale = () => ((far.stale = true), wake())
  if (style.backgroundImage !== 'none' && style.backgroundAttachment.includes('fixed')) paintBackgrounds(ctx, style, all, all, onStale)
  const region = { left: 0, top: 0, right: viewport.w, bottom: viewport.h }
  for (const item of far.items) drawFar(ctx, item, { origin: { left: 0, top: 0 }, region, density: FAR_SCALE, onStale })
  ctx.globalAlpha = 1
  engine!.upload(tex, canvas, false)
  const was = dark
  dark = (0.2126 * r + 0.7152 * g + 0.0722 * b) * a + (base === '#fff' ? 1 - a : 0) < 0.5
  if (was !== dark) for (const v of views) v.stale = true
}

/** 取一张图。`tight`：只取眼前所需（内容正在动，或不能沿用时）；`covers`：现有的图仍盖得住眼前所需。 */
function take(band: Band, need: Rect, tight: boolean, covers: boolean) {
  const begun = performance.now()
  const host = [...band.views][0].host
  const slack = tight || ![...band.views].some((v) => v.fixed) ? 0 : SLACK
  // 正在滚动时，往前多取一些
  const ahead = slack && speed ? Math.sign(speed) * slack * 0.45 : 0
  const density = Math.min(devicePixelRatio || 1, PAGE_DPR)
  const W = Math.ceil((need.right - need.left) * density)
  const H = Math.ceil((need.bottom - need.top + 2 * slack) * density)
  const pic = slack ? band.wide : band.tight
  if (pic.canvas.width !== W || pic.canvas.height !== H) {
    pic.canvas.width = W
    pic.canvas.height = H
  }
  const left = Math.floor(need.left)
  const top = Math.floor(need.top - slack + ahead)
  const region = { left, top, right: left + W / density, bottom: top + H / density }
  const { ctx } = pic
  ctx.setTransform(1, 0, 0, 1, 0, 0)
  ctx.globalAlpha = 1
  ctx.clearRect(0, 0, W, H)
  ctx.setTransform(density, 0, 0, density, 0, 0)
  const options = {
    origin: { left, top },
    region,
    density,
    skip: skipping(host),
    onStale: () => {
      band.stale = true
      wake()
    },
    pinnedIn: need,
    found: { far: [] as Far[], pinned: [] as Element[], missing: false },
  }
  const ground = groundOf()
  if (ground.style.backgroundImage !== 'none' && !ground.style.backgroundAttachment.includes('fixed')) {
    const r = document.documentElement.getBoundingClientRect()
    paintBackgrounds(ctx, ground.style, { x: r.left - left, y: r.top - top, w: r.width, h: r.height }, { x: 0, y: 0, w: W / density, h: H / density }, options.onStale)
  }
  drawDom(ctx, document.body, options, ground.body)
  for (const p of ['::before', '::after'] as const) {
    const s = getComputedStyle(document.documentElement, p)
    if (s.content && s.content !== 'none' && s.content !== 'normal' && s.position === 'fixed') options.found.far.push({ element: document.documentElement, pseudo: p })
  }
  pic.box = { left: left + scrollX, top: top + scrollY, right: region.right + scrollX, bottom: region.bottom + scrollY }
  band.stale = false
  band.at = begun
  // 整页重画之后，走势图等图形要过片刻才载入：其间沿用原来的图，免得玻璃之后空白一下
  if (options.found.missing && band.pic && covers && (!band.held || begun - band.held < HOLD)) {
    if (!band.held) {
      band.held = begun
      setTimeout(() => band.held && options.onStale(), HOLD + 10)
    }
  } else {
    band.held = 0
    engine!.upload(pic.tex, pic.canvas, true)
    const items = options.found.far
    if (items.length !== far.items.length || items.some((f, i) => f.element !== far.items[i].element || f.pseudo !== far.items[i].pseudo)) {
      far.items = items
      far.stale = true
    }
    band.pic = pic
    band.density = density
    band.box = pic.box
    band.pinned = options.found.pinned
    band.sx = scrollX
    band.sy = scrollY
  }
  const cost = performance.now() - begun
  band.cost = band.cost ? band.cost * 0.7 + cost * 0.3 : cost
  stats.takes++
  stats.cost += cost
  stats.worst = Math.max(stats.worst, cost)
}

/** 供测试读取。 */
export const stats = { frames: 0, draws: 0, takes: 0, cost: 0, worst: 0, busy: 0 }

/** 视图在画布坐标 (0,0) 处对应的窗口坐标与缩放 → 取样的映射。 */
export function pageMap(band: Band, x: number, y: number, sx = 1, sy = 1): Rgba {
  const { box } = band
  return [(x + scrollX - box.left) / sx, (y + scrollY - box.top) / sy, sx / (box.right - box.left), sy / (box.bottom - box.top)]
}
/** 释放一张纹理；上下文已丢失时只清去记录。 */
export function release(tex: Tex) {
  engine?.free(tex)
  tex.tex = null
  tex.w = tex.h = 0
}
export const farMap = (x: number, y: number, sx = 1, sy = 1): Rgba => [x / sx, y / sy, sx / viewport.w, sy / viewport.h]
export const bandOf = (view: View) => bands.find((b) => b.views.has(view) && b.pic)

/** 上下相近的固定玻璃合用一张图（右上角的按钮与分段控件）；其余的各用各的。 */
function group() {
  regroup = false
  const old = bands
  bands = []
  const sets: { views: View[]; top: number; bottom: number }[] = []
  for (const v of [...views].filter((v) => v.need).sort((a, b) => a.need!.top - b.need!.top)) {
    const near = v.fixed && sets.find((s) => s.views[0].fixed && zOf(s.views[0].host) === zOf(v.host) && v.need!.top < s.bottom + 40)
    if (near) {
      near.views.push(v)
      near.bottom = Math.max(near.bottom, v.need!.bottom)
    } else sets.push({ views: [v], top: v.need!.top, bottom: v.need!.bottom })
  }
  for (const s of sets) {
    const i = old.findIndex((b) => s.views.some((v) => b.views.has(v)))
    const band = i >= 0 ? old.splice(i, 1)[0] : { views: new Set<View>(), wide: newPic(), tight: newPic(), pic: null, density: 1, box: { left: 0, top: 0, right: 1, bottom: 1 }, at: 0, cost: 0, stale: true, held: 0, pinned: [], sx: 0, sy: 0 }
    band.views = new Set(s.views)
    bands.push(band)
  }
  for (const b of old) for (const p of [b.wide, b.tight]) drop(p)
}
function drop(p: Pic) {
  engine?.free(p.tex)
  p.canvas.width = p.canvas.height = 0
}

const needOf = (band: Band) => {
  let need: Rect | null = null
  for (const { need: n } of band.views) {
    if (!n) continue
    need = need ? { left: Math.min(need.left, n.left), top: Math.min(need.top, n.top), right: Math.max(need.right, n.right), bottom: Math.max(need.bottom, n.bottom) } : { ...n }
  }
  return need
}

let timer = 0
function later(ms: number) {
  if (!timer) timer = window.setTimeout(() => ((timer = 0), wake()), Math.max(ms, 8))
}
/** 这一刻之前，玻璃背后有过渡或动画在进行：图须接连重取。 */
let liveUntil = 0
/** 滚动的速度（像素/秒，向下为正）。 */
let speed = 0
let lastScroll = { y: scrollY, at: 0 }
let scrolling = false

function update(now: number) {
  let taken = false
  for (const band of bands) {
    const need = needOf(band)
    if (!need) continue
    if (need.bottom < -50 || need.top > viewport.h + 50) continue
    const { box } = band
    const top = need.top + scrollY
    const bottom = need.bottom + scrollY
    const covers = !!band.pic && need.left + scrollX >= box.left - 1.01 && need.right + scrollX <= box.right + 1.01 && top >= box.top - 1.01 && bottom <= box.bottom + 1.01
    const live = now < liveUntil
    const scrolled = band.sx !== scrollX || band.sy !== scrollY
    const loose = band.pinned.some((el) => meets(el.getBoundingClientRect(), need))
    // （尚有图形未载入时稍等，几个先后载入的合并为一次）
    const gap = live || scrolling ? STILL : Math.max(band.held ? GAP * 1.6 : GAP, band.cost * 6)
    if (live) band.stale = true
    if (!covers || (loose && scrolled)) take(band, need, loose, false)
    else if (band.stale) {
      // 过渡较短时等它结束，其间不更新：恰在开始的一刻重画最容易看出停顿
      const wait = live && liveUntil - now < STILL ? liveUntil - now + 8 : gap - (now - band.at)
      if (wait > 0) {
        later(wait)
        continue
      }
      take(band, need, false, true)
    } else if (!live && band.pic === band.tight && [...band.views].some((v) => v.fixed) && !loose && !taken) take(band, need, false, true)
    else if (speed && !taken && (speed > 0 ? box.bottom - bottom : top - box.top) < SLACK * 0.3) take(band, need, false, true)
    else continue
    taken = true
  }
}

let raf = 0
let last = 0
let slowFor = 0
/** 每帧超过这么久算慢（毫秒）。 */
let pace = 24
/** 疑为过慢时试停：玻璃停在原样若干帧，记下其间的帧间隔。 */
let trial: number[] | null = null
let failures = 0
function frame(now: number) {
  raf = 0
  if (!views.size || !supported() || document.hidden) return void (last = 0)
  if (!engine) {
    engine = createEngine(lose)
    if (!engine) {
      // 刚从后台回来时可能暂时取不到：稍后再试几次
      if (++failures > 4) webgl2 = false
      else later(400 * failures)
      return suspend()
    }
    failures = 0
  }
  const begun = performance.now()
  const gap = last ? now - last : 0
  last = now
  // 连续 1.5 秒每帧都超过 24 毫秒（偶有一帧赶上，只抵去它的三倍；单独一次很长的停顿不算过慢）：
  // 先试停几帧，不画玻璃时确实快得多，才停用并恢复 CSS 外观。低电量模式下系统只给 30 帧，停用也无济于事
  if (trial) {
    if (gap) trial.push(gap)
    if (trial.length < 10) return wake()
    const usual = trial.sort((a, b) => a - b)[5]
    trial = null
    slowFor = 0
    if (usual < pace) {
      slow = true
      return suspend()
    }
    pace = usual * 1.35
  }
  slowFor = gap > pace ? slowFor + Math.min(gap, 100) : Math.max(0, slowFor - gap * 3)
  if (slowFor > 1500) {
    trial = []
    return wake()
  }
  stats.frames++
  for (const v of [...views])
    if (!v.host.isConnected) {
      remove(v)
      away.set(v.host, (away.get(v.host) ?? new Set()).add(v))
    }
  if (now - lastScroll.at > 50 && scrolling) {
    // 滚动停下：工具栏收放后，固定在底部的元素可能移了位置
    scrolling = false
    speed = 0
    for (const v of views) if (!v.late) v.stale = true
  }
  if (far.stale) takeFar()
  for (const v of views) {
    if (!v.stale) continue
    v.stale = false
    const had = v.need && { ...v.need }
    const fixed = v.fixed
    v.measure()
    if (!!had !== !!v.need || fixed !== v.fixed || (had && v.need && (Math.abs(had.top - v.need.top) > 0.5 || Math.abs(had.bottom - v.need.bottom) > 0.5))) regroup = true
  }
  if (regroup) group()
  let moving = false
  const dt = Math.min((gap || 16.7) / 1000, 1 / 30)
  for (const v of views) if (v.step(dt)) moving = true
  update(now)
  if (far.stale) takeFar()
  for (const late of [false, true]) {
    for (const v of views) if (!!v.late === late) v.draw(engine)
    engine.flush()
  }
  // （滚动停下后再跟几帧：帧间隔因此是连续的，过慢才判断得出）
  stats.busy += performance.now() - begun
  if (moving || now - lastScroll.at < 60 || [...views].some((v) => v.stale)) wake()
  else if (!raf) last = 0
}
let asked = 0
export function wake() {
  if (!views.size || document.hidden) return
  const now = performance.now()
  // （iOS 从后台回来时，已请求的一帧偶尔不再到来：等得过久便重新请求）
  if (raf && now - asked < 1000) return
  cancelAnimationFrame(raf)
  asked = now
  raf = requestAnimationFrame(frame)
}

/** 上下文丢失（iOS 在后台时会收回）：先恢复 CSS 外观，下一帧重建。 */
function lose() {
  engine = null
  for (const b of bands) b.pic = null
  const fresh = (p: Pic | null) => p && (p.tex = newTex())
  for (const b of bands) [b.wide, b.tight].forEach(fresh)
  fresh(far.pic)
  far.stale = true
  for (const v of views) {
    v.off()
    v.stale = true
  }
  later(300)
}
function suspend() {
  cancelAnimationFrame(raf)
  raf = last = slowFor = 0
  trial = null
  for (const v of views) {
    v.off()
    v.stale = true
  }
}

/** 全部重新读取（主题、窗口尺寸变化）。 */
export function refresh() {
  viewport.w = document.documentElement.clientWidth || innerWidth
  viewport.h = tall()
  colors.clear()
  forgetSvg()
  far.stale = true
  for (const b of bands) b.stale = true
  for (const v of views) v.stale = true
  wake()
}
/** 玻璃背后的内容变了。底色只随样式改变（见 refresh）；有固定不动的背景元素时才须一并重取。 */
export function touch() {
  if (far.items.length) far.stale = true
  for (const b of bands) b.stale = true
  wake()
}
function near(el: Element) {
  const r = el.getBoundingClientRect()
  return bands.some((b) => {
    const need = needOf(b)
    return !!need && meets(r, need)
  })
}

/** 元素在已取的图的范围之内（每秒跳动的计时若离玻璃很远，就不必重取）。 */
function within(el: Element) {
  const r = el.getBoundingClientRect()
  const at = { left: r.left + scrollX, top: r.top + scrollY, right: r.right + scrollX, bottom: r.bottom + scrollY }
  return el === document.body || !r.width || bands.some((b) => !b.pic || meets(at, b.box))
}
/** 宿主的尺寸变了，或由隐藏变为显示；页面的高度变了（改变字号时没有节点的变化可供观察）。 */
const sizes = new ResizeObserver((list) => {
  for (const { target } of list) for (const v of views) if (v.host === target) v.stale = true
  if (grown()) shift()
  wake()
})
let height = 0
const grown = () => height !== (height = document.documentElement.scrollHeight)
/** 内容变了或移了位置。 */
function shift() {
  for (const v of views) if (!v.late) v.stale = true
  touch()
}
let watching = false
function watch() {
  if (watching) return
  watching = true
  sizes.observe(document.body)
  const passive = { passive: true, capture: true } as const
  addEventListener('scroll', (e) => {
    if (e.target instanceof Element) {
      // 页面中某个可滚动的框：经过玻璃背后才重取
      if (!e.target.closest('[data-glass-host]') && near(e.target)) {
        for (const b of bands) b.stale = true
        for (const v of views) if (e.target.contains(v.host)) v.stale = true
        liveUntil = Math.max(liveUntil, performance.now() + 60)
      }
    } else {
      const now = performance.now()
      const dt = now - lastScroll.at
      if (dt < 80 && dt > 0) speed = ((scrollY - lastScroll.y) / dt) * 1000
      lastScroll = { y: scrollY, at: now }
      scrolling = true
      for (const v of views) if (!v.late && (!v.fixed || v.rides)) v.stale = true
    }
    wake()
  }, passive)
  const resized = () => {
    // 只是高度变了（iOS 的工具栏收放）：图仍然可用
    const w = document.documentElement.clientWidth || innerWidth
    if (w !== viewport.w) return refresh()
    viewport.h = tall()
    far.stale = true
    for (const v of views) v.stale = true
    wake()
  }
  addEventListener('resize', resized, passive)
  visualViewport?.addEventListener('resize', resized)
  addEventListener('pageshow', refresh)
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      cancelAnimationFrame(raf)
      raf = last = slowFor = 0
      trial = null
    } else refresh()
  })
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', refresh)
  reducedTransparency.addEventListener('change', () => (supported() ? refresh() : suspend()))
  // （load 事件不会传到 window，只能在 document 上捕获）
  document.addEventListener('load', (e) => e.target instanceof HTMLLinkElement && refresh(), true)
  addEventListener('input', touch, passive)
  document.fonts?.addEventListener('loadingdone', touch)
  // 玻璃背后的过渡与动画：进行期间接连重取，结束后再取一次；无休止的动画不跟随
  for (const type of ['transitionrun', 'animationstart'] as const)
    addEventListener(type, (e) => {
      const el = e.target
      if (!(el instanceof Element)) return
      const host = el.closest<HTMLElement>('[data-glass-host]')
      const end = Math.max(0, ...el.getAnimations({ subtree: false }).map((a) => Number(a.effect?.getComputedTiming().endTime ?? 0)).filter((t) => t < 5000))
      if (!end) return
      if (host) {
        if (el === host) for (const v of views) if (v.host === host) follow(v, end)
        return
      }
      if (near(el)) liveUntil = Math.max(liveUntil, performance.now() + end)
      wake()
    }, passive)
  for (const type of ['transitionend', 'transitioncancel', 'animationend'] as const) addEventListener(type, (e) => e.target instanceof Element && !e.target.closest('[data-glass-host]') && touch(), passive)
  new MutationObserver((list) => {
    let changed = false
    for (const m of list) m.addedNodes.forEach(welcome)
    for (const m of list) {
      const el = m.target instanceof Element ? m.target : m.target.parentElement
      if (!el) continue
      // 样式表或主题变了：颜色与尺寸都要重新读取
      if ((el === document.documentElement && m.type === 'attributes') || el.matches('style, link') || [...m.addedNodes, ...m.removedNodes].some((n) => n instanceof HTMLStyleElement || n instanceof HTMLLinkElement)) return refresh()
      const host = el.closest<HTMLElement>('[data-glass-host]')
      if (host) {
        // 玻璃自己：位置与尺寸可能变了，背后的图不变
        if (m.attributeName?.startsWith('data-glass') || el.hasAttribute('data-glass-canvas')) continue
        for (const v of views) if (v.host === host) v.stale = true
        const svg = el.closest('svg')
        if (svg) forgetSvg(svg)
        wake()
        continue
      }
      const svg = el.closest('svg')
      if (svg) forgetSvg(svg)
      if (!changed && !el.closest('head') && within(el)) changed = true
    }
    // 图之外的变化若改变了页面的高度，图中的内容也会移位
    if (grown() || changed) shift()
  }).observe(document.documentElement, { subtree: true, childList: true, characterData: true, attributes: true })
}
/** 跟随宿主自身的过渡（标签栏收起、展开）：其间每帧重新测量。 */
function follow(view: View, ms: number) {
  const until = performance.now() + ms + 50
  const again = () => {
    if (!views.has(view)) return
    view.stale = true
    wake()
    if (performance.now() < until) requestAnimationFrame(again)
  }
  again()
}

/** 宿主暂时离开页面的：放回时自行恢复。 */
const away = new WeakMap<HTMLElement, Set<View>>()
function welcome(node: Node) {
  if (!(node instanceof Element)) return
  for (const host of [node, ...node.querySelectorAll('[data-glass-host]')] as HTMLElement[]) away.get(host)?.forEach(add)
}

export function add(view: View) {
  watch()
  away.get(view.host)?.delete(view)
  views.add(view)
  sizes.observe(view.host)
  viewport.w = document.documentElement.clientWidth || innerWidth
  viewport.h = tall()
  view.stale = true
  wake()
}
export function remove(view: View) {
  away.get(view.host)?.delete(view)
  if (!views.delete(view)) return
  view.off()
  if (![...views].some((v) => v.host === view.host)) sizes.unobserve(view.host)
  regroup = true
  if (views.size) wake()
  else {
    cancelAnimationFrame(raf)
    raf = 0
    group()
  }
}
