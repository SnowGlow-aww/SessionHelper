// 用 Canvas 2D 重画一段页面，供玻璃取用（网页读不到自己的像素）。
//
// 改自 liquid-glass 的 dom-snapshot.ts（MIT，https://github.com/bilalgursen/liquid-glass，版本 d707245）。
// 背景的解析、渐变的画法与遍历的次序沿用原文；其余的改动见 README.md。

export type Rect = { left: number; top: number; right: number; bottom: number }
type Box = { x: number; y: number; w: number; h: number }
type Ctx = CanvasRenderingContext2D
type Drawable = HTMLImageElement | HTMLCanvasElement
/** 随窗口固定、垫在内容之下的背景：元素本身，或它的伪元素。 */
export type Far = { element: Element; pseudo?: '::before' | '::after' }

export type Options = {
  /** 落在画布原点的窗口坐标。 */
  origin: { left: number; top: number }
  /** 只画与此窗口矩形相交的内容。 */
  region: Rect
  /** 画布每 CSS 像素的点数；阴影与模糊不随变换缩放，须自行乘上。 */
  density: number
  skip?: (element: Element, style: CSSStyleDeclaration) => boolean
  /** 固定的元素只在伸进此窗口矩形时才画（图比眼前所需的大，而它们不随内容滚动）。 */
  pinnedIn?: Rect
  /** 图片或 SVG 载入后调用：应重画。 */
  onStale?: () => void
  /** 改写文字与 currentColor 的颜色（透镜下的标签用所选的颜色）。 */
  recolor?: (color: string) => string
  /** 遍历所得：`far` 为固定的背景，`pinned` 为画到的固定与吸附的元素，`missing` 为有图形尚未载入而没有画。 */
  found?: { far: Far[]; pinned: Element[]; missing?: boolean }
}

export const isVisible = (color: string) => !!color && color !== 'transparent' && !/rgba\(.*,\s*0\)$/.test(color) && !/\/\s*0%?\)$/.test(color)
const px = (value: string) => parseFloat(value) || 0

/** 按括号外的分隔符拆开。 */
function split(text: string, separator: string) {
  const parts: string[] = []
  let depth = 0
  let start = 0
  for (let i = 0; i < text.length; i++) {
    const c = text[i]
    if (c === '(') depth++
    else if (c === ')') depth--
    else if (c === separator && !depth) {
      parts.push(text.slice(start, i))
      start = i + 1
    }
  }
  parts.push(text.slice(start))
  return parts.map((part) => part.trim()).filter(Boolean)
}
const lengthOf = (token: string, span: number) => (token.endsWith('%') ? (span * parseFloat(token)) / 100 : px(token))

function along(token: string | undefined, free: number) {
  if (!token) return free / 2
  const calc = /^calc\(([-\d.]+)% ([+-]) ([\d.]+)px\)$/.exec(token)
  if (calc) return (free * +calc[1]) / 100 + (calc[2] === '-' ? -1 : 1) * +calc[3]
  if (/^-?[\d.]/.test(token)) return lengthOf(token, free)
  return token === 'left' || token === 'top' ? 0 : token === 'right' || token === 'bottom' ? free : free / 2
}
/** background-position、object-position 与渐变的 at。 */
function placeOf(position: string, freeX: number, freeY: number): [number, number] {
  let [a, b, c, d] = split(position, ' ')
  if (d) return [a === 'right' ? freeX - along(b, freeX) : along(b, freeX), c === 'bottom' ? freeY - along(d, freeY) : along(d, freeY)]
  if (a === 'top' || a === 'bottom' || b === 'left' || b === 'right') [a, b] = [b, a]
  return [along(a, freeX), along(b, freeY)]
}

// ── 图片 ──

const verdicts = new Map<string, boolean>()
/** 画上去会不会使画布不可读（跨源的图）：先在 1×1 的画布上试一次。回读很慢，故同一地址只试一次。 */
function isClean(source: Drawable, key: string) {
  const known = verdicts.get(key)
  if (known !== undefined) return known
  let ok = false
  try {
    const probe = document.createElement('canvas')
    probe.width = probe.height = 1
    const ctx = probe.getContext('2d', { willReadFrequently: true })!
    ctx.drawImage(source, 0, 0, 1, 1)
    ctx.getImageData(0, 0, 1, 1)
    ok = true
  } catch {
    // 跨源或已损坏
  }
  if (verdicts.size > 300) verdicts.clear()
  verdicts.set(key, ok)
  return ok
}
const canvases = new WeakMap<HTMLCanvasElement, string>()
const isCleanCanvas = (canvas: HTMLCanvasElement) => {
  let key = canvases.get(canvas)
  if (!key) canvases.set(canvas, (key = `#canvas${verdicts.size}-${Math.random()}`))
  return isClean(canvas, key)
}
const waiting = new WeakMap<HTMLImageElement, Set<() => void>>()
/** 可以画了没有；没有时，载入后调用 onStale。 */
function isLoaded(image: HTMLImageElement, onStale?: () => void) {
  if (image.complete) return !!image.src
  if (!onStale) return false
  let calls = waiting.get(image)
  if (!calls) {
    const pending = (calls = new Set())
    waiting.set(image, pending)
    image.addEventListener('load', () => (waiting.delete(image), pending.forEach((call) => call())), { once: true })
  }
  calls.add(onStale)
  return false
}
const copies = new Map<string, HTMLImageElement>()
function imageOf(src: string) {
  let image = copies.get(src)
  if (!image) {
    if (copies.size > 100) copies.clear()
    image = new Image()
    image.src = src
    copies.set(src, image)
  }
  return image
}

let temp: HTMLCanvasElement | undefined
/** 反相（深色主题下的单色图标：filter: invert(1)）。Safari 的画布没有 filter，用合成运算代替。 */
function inverted(source: Drawable, w: number, h: number) {
  temp ??= document.createElement('canvas')
  temp.width = Math.max(1, Math.ceil(w))
  temp.height = Math.max(1, Math.ceil(h))
  const c = temp.getContext('2d')!
  c.drawImage(source, 0, 0, temp.width, temp.height)
  c.globalCompositeOperation = 'difference'
  c.fillStyle = '#fff'
  c.fillRect(0, 0, temp.width, temp.height)
  c.globalCompositeOperation = 'destination-in'
  c.drawImage(source, 0, 0, temp.width, temp.height)
  return temp
}

function drawImage(ctx: Ctx, image: HTMLImageElement, box: Box, radii: number[], style: CSSStyleDeclaration, density: number) {
  const sw = image.naturalWidth || box.w
  const sh = image.naturalHeight || box.h
  const fit = style.objectFit
  let { w, h } = box
  if (fit !== 'fill') {
    const contain = Math.min(box.w / sw, box.h / sh)
    const k = fit === 'cover' ? Math.max(box.w / sw, box.h / sh) : fit === 'none' ? 1 : fit === 'scale-down' ? Math.min(1, contain) : contain
    w = sw * k
    h = sh * k
  }
  const [ox, oy] = placeOf(style.objectPosition, box.w - w, box.h - h)
  const clips = radii.some((r) => r > 0) || w > box.w + 0.5 || h > box.h + 0.5
  if (clips) {
    ctx.save()
    ctx.beginPath()
    ctx.roundRect(box.x, box.y, box.w, box.h, radii)
    ctx.clip()
  }
  const invert = /invert\(([\d.]+)(%?)\)/.exec(style.filter)
  const flip = !!invert && +invert[1] / (invert[2] ? 100 : 1) > 0.5
  ctx.drawImage(flip ? inverted(image, w * density, h * density) : image, box.x + ox, box.y + oy, w, h)
  if (clips) ctx.restore()
}

// ── 内联 SVG ──

type Vector = { key: string; image: HTMLImageElement; before?: HTMLImageElement }
let vectors = new WeakMap<Element, Map<string, Vector>>()
/** SVG 的内容或主题变了：下次重新生成（新图载入之前仍画旧图）。 */
export function forgetSvg(svg?: Element) {
  if (svg) for (const v of vectors.get(svg)?.values() ?? []) v.key = ''
  else epoch++
}
let epoch = 0
/** 由类名与样式表给出的外观，写成属性后随图带走（不用内联样式，内容安全策略因此不受影响）。 */
const PAINT = ['fill', 'stroke', 'stop-color'] as const
const LOOK = ['fill-opacity', 'stroke-opacity', 'stroke-width', 'stroke-linecap', 'stroke-linejoin', 'stroke-dasharray', 'stroke-dashoffset', 'opacity', 'stop-opacity', 'visibility', 'display'] as const
const FONT = ['font-family', 'font-size', 'font-weight', 'font-style', 'letter-spacing', 'text-anchor', 'dominant-baseline'] as const

function drawSvg(ctx: Ctx, svg: SVGSVGElement, style: CSSStyleDeclaration, box: Box, options: Options) {
  const recolor = options.recolor
  const color = recolor ? recolor(style.color) : style.color
  const slot = recolor ? 'lens' : 'page'
  let byUse = vectors.get(svg)
  if (!byUse) vectors.set(svg, (byUse = new Map()))
  const key = `${color}|${epoch}|${box.w.toFixed(1)}x${box.h.toFixed(1)}`
  let entry = byUse.get(slot)
  if (!entry || entry.key !== key) {
    const clone = svg.cloneNode(true) as SVGSVGElement
    const originals = [svg, ...svg.querySelectorAll('*')]
    const clones = [clone, ...clone.querySelectorAll('*')]
    originals.forEach((original, i) => {
      const from = getComputedStyle(original)
      const to = clones[i]
      to.removeAttribute('class')
      to.removeAttribute('style')
      for (const name of PAINT) {
        const value = from.getPropertyValue(name)
        // 引用同一 SVG 内的渐变时，浏览器可能写成完整的地址
        if (value) to.setAttribute(name, value.startsWith('url') ? value.replace(/url\((['"]?)[^#)]*#/, 'url($1#') : recolor ? recolor(value) : value)
      }
      for (const name of LOOK) {
        const value = from.getPropertyValue(name)
        if (value && (i || name !== 'opacity')) to.setAttribute(name, value)
      }
      if (original instanceof SVGTextContentElement) for (const name of FONT) to.setAttribute(name, from.getPropertyValue(name))
      if (original instanceof SVGUseElement) {
        // 引用页面别处的图形：一并带上
        const id = (original.getAttribute('href') ?? original.getAttribute('xlink:href') ?? '').slice(1)
        const target = id && !svg.querySelector(`#${CSS.escape(id)}`) ? document.getElementById(id) : null
        if (target) clone.prepend(target.cloneNode(true))
      }
    })
    clone.setAttribute('xmlns', 'http://www.w3.org/2000/svg')
    clone.setAttribute('width', String(box.w))
    clone.setAttribute('height', String(box.h))
    clone.setAttribute('color', color)
    const image = new Image()
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(new XMLSerializer().serializeToString(clone))}`
    entry = { key, image, before: entry?.image.complete ? entry.image : entry?.before }
    byUse.set(slot, entry)
  }
  const ready = isLoaded(entry.image, options.onStale)
  const image = ready ? entry.image : entry.before
  if (ready) entry.before = undefined
  if (!image && options.found) options.found.missing = true
  if (image && isClean(image, svg.querySelector('foreignObject') ? '#foreign' : '#svg')) ctx.drawImage(image, box.x, box.y, box.w, box.h)
}

// ── 渐变与背景图 ──

type Stop = { color: string; at: number | null; px: boolean }
type Gradient =
  | { kind: 'linear'; repeating: boolean; stops: Stop[]; angle: number; corner: string }
  | { kind: 'radial'; repeating: boolean; stops: Stop[]; circle: boolean; extent: string; size: string[]; at: string }
type Picture = { kind: 'url'; src: string } | Gradient

function parseStops(args: string[]): Stop[] | null {
  const stops: Stop[] = []
  for (const arg of args) {
    const tokens = split(arg, ' ')
    const positions: string[] = []
    while (tokens.length && /^-?[\d.]+(%|px)$/.test(tokens[tokens.length - 1])) positions.unshift(tokens.pop()!)
    if (!tokens.length) continue
    const color = tokens.join(' ')
    if (!positions.length) stops.push({ color, at: null, px: false })
    for (const position of positions) stops.push({ color, at: parseFloat(position), px: position.endsWith('px') })
  }
  return stops.length > 1 ? stops : null
}

function parsePicture(text: string): Picture | null {
  const url = /^url\((['"]?)(.*)\1\)$/.exec(text)
  if (url) return { kind: 'url', src: url[2] }
  const gradient = /^(repeating-)?(linear|radial)-gradient\(([\s\S]*)\)$/.exec(text)
  if (!gradient) return null
  const repeating = !!gradient[1]
  const args = split(gradient[3], ',')
  // 第一项是方向或形状，除非它已是颜色；插值所用的色彩空间略去
  const first = args[0] ?? ''
  const head = first.replace(/\bin\s+[\w-]+(\s+\w+\s+hue)?/i, '').trim()
  const spaceOnly = head === '' && first !== ''
  if (gradient[2] === 'linear') {
    let angle = Math.PI
    let corner = ''
    let isDirection = spaceOnly
    if (/^to\s/.test(head)) {
      const v = /top/.test(head) ? 't' : /bottom/.test(head) ? 'b' : ''
      const hz = /left/.test(head) ? 'l' : /right/.test(head) ? 'r' : ''
      if (v && hz) corner = v + hz
      else angle = ({ t: 0, r: Math.PI / 2, b: Math.PI, l: Math.PI * 1.5 } as Record<string, number>)[v || hz] ?? Math.PI
      isDirection = true
    } else if (/^-?[\d.]+(deg|grad|rad|turn)$/.test(head)) {
      const n = parseFloat(head)
      angle = head.endsWith('turn') ? n * Math.PI * 2 : head.endsWith('grad') ? (n * Math.PI) / 200 : head.endsWith('rad') ? n : (n * Math.PI) / 180
      isDirection = true
    }
    const stops = parseStops(isDirection ? args.slice(1) : args)
    return stops && { kind: 'linear', repeating, stops, angle, corner }
  }
  const isShape = spaceOnly || /^(circle|ellipse|closest-|farthest-|at\s|-?[\d.]+(px|%))/.test(head)
  const [shape = '', at = 'center'] = isShape ? head.split(/\s*\bat\s+/) : []
  const size = shape.match(/-?[\d.]+(px|%)/g) ?? []
  const stops = parseStops(isShape ? args.slice(1) : args)
  return stops && { kind: 'radial', repeating, stops, circle: /circle/.test(shape) || size.length === 1, extent: /(closest|farthest)-(side|corner)/.exec(shape)?.[0] ?? 'farthest-corner', size, at }
}
const parsed = new Map<string, (Picture | null)[]>()
function picturesOf(value: string) {
  let pictures = parsed.get(value)
  if (!pictures) {
    if (parsed.size > 200) parsed.clear()
    parsed.set(value, (pictures = split(value, ',').map(parsePicture)))
  }
  return pictures
}

/** 同色而全透明：CSS 的渐变按预乘的颜色过渡，画布则不是，“transparent” 须取相邻的颜色。 */
function clearOf(color: string) {
  const legacy = /^rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)/.exec(color)
  if (legacy) return `rgba(${legacy[1]}, ${legacy[2]}, ${legacy[3]}, 0)`
  const modern = /^([a-z-]+\([^/)]+?)\s*(\/[^)]*)?\)$/.exec(color)
  return modern ? `${modern[1]} / 0)` : color
}

function rampOf(stops: Stop[], length: number, repeating: boolean, reach = 1) {
  const at = stops.map((stop) => (stop.at === null ? null : stop.px ? stop.at / Math.max(length, 1e-6) : stop.at / 100))
  at[0] ??= 0
  at[at.length - 1] ??= 1
  for (let i = 1; i < at.length; i++) {
    if (at[i] === null) {
      let j = i
      while (at[j] === null) j++
      const a = at[i - 1]!
      const b = Math.max(at[j]!, a)
      for (let k = i; k < j; k++) at[k] = a + ((b - a) * (k - i + 1)) / (j - i + 1)
    }
    at[i] = Math.max(at[i]!, at[i - 1]!)
  }
  let list: [number, string][] = []
  stops.forEach((stop, i) => {
    const p = at[i]!
    const before = stops[i - 1]
    const after = stops[i + 1]
    const fades = !isVisible(stop.color)
    const fromBefore = fades && !!before && isVisible(before.color)
    const toAfter = fades && !!after && isVisible(after.color)
    if (fromBefore) list.push([p, clearOf(before.color)])
    if (toAfter) list.push([p, clearOf(after.color)])
    if (!fromBefore && !toAfter) list.push([p, stop.color])
  })
  let from = list[0][0]
  let to = list[list.length - 1][0]
  const period = to - from
  if (repeating && period > 1e-4) {
    const first = Math.floor(-from / period)
    const count = Math.ceil((reach - from) / period) - first
    if (count > 200) return null
    const one = list
    list = []
    for (let k = first; k < first + count; k++) for (const [p, color] of one) list.push([p + k * period, color])
    from += first * period
    to = from + count * period
  }
  const span = Math.max(to - from, 0.02 / Math.max(length, 1e-6))
  return { from, to: from + span, stops: list.map(([p, color]): [number, string] => [Math.min(1, Math.max(0, (p - from) / span)), color]) }
}

function fillGradient(ctx: Ctx, gradient: Gradient, w: number, h: number) {
  if (gradient.kind === 'linear') {
    let angle = gradient.angle
    if (gradient.corner) {
      const base = Math.atan2(h, w)
      angle = ({ tr: base, br: Math.PI - base, bl: Math.PI + base, tl: -base } as Record<string, number>)[gradient.corner] ?? base
    }
    const sin = Math.sin(angle)
    const cos = Math.cos(angle)
    const length = Math.abs(w * sin) + Math.abs(h * cos)
    const ramp = rampOf(gradient.stops, length, gradient.repeating)
    if (!ramp) return
    const x = (t: number) => w / 2 + sin * length * (t - 0.5)
    const y = (t: number) => h / 2 - cos * length * (t - 0.5)
    const fill = ctx.createLinearGradient(x(ramp.from), y(ramp.from), x(ramp.to), y(ramp.to))
    for (const [p, color] of ramp.stops) fill.addColorStop(p, color)
    ctx.fillStyle = fill
    ctx.fillRect(0, 0, w, h)
    return
  }
  const [cx, cy] = placeOf(gradient.at, w, h)
  const dx = [Math.abs(cx), Math.abs(w - cx)]
  const dy = [Math.abs(cy), Math.abs(h - cy)]
  const pick = gradient.extent.startsWith('closest') ? Math.min : Math.max
  let rx = pick(...dx)
  let ry = pick(...dy)
  if (gradient.size.length) {
    rx = lengthOf(gradient.size[0], w)
    ry = gradient.size[1] ? lengthOf(gradient.size[1], h) : rx
  } else if (gradient.circle) rx = ry = gradient.extent.endsWith('corner') ? Math.hypot(rx, ry) : pick(rx, ry)
  else if (gradient.extent.endsWith('corner')) {
    rx *= Math.SQRT2
    ry *= Math.SQRT2
  }
  if (rx < 0.01 || ry < 0.01) return
  const ramp = rampOf(gradient.stops, rx, gradient.repeating, Math.hypot(Math.max(...dx) / rx, Math.max(...dy) / ry))
  if (!ramp) return
  const inner = Math.max(0, rx * ramp.from)
  const fill = ctx.createRadialGradient(0, 0, inner, 0, 0, Math.max(rx * ramp.to, inner + 1e-3))
  for (const [p, color] of ramp.stops) fill.addColorStop(p, color)
  ctx.save()
  ctx.translate(cx, cy)
  ctx.scale(1, ry / rx)
  ctx.fillStyle = fill
  ctx.fillRect(-cx, (-cy * rx) / ry, w, (h * rx) / ry)
  ctx.restore()
}

/** 画 background-image 的各层。area 是定位与定尺寸的框，bounds 是值得画的部分；裁切由调用者完成。 */
export function paintBackgrounds(ctx: Ctx, style: CSSStyleDeclaration, area: Box, bounds: Box, onStale?: () => void) {
  const pictures = picturesOf(style.backgroundImage)
  const sizes = split(style.backgroundSize, ',')
  const positions = split(style.backgroundPosition, ',')
  const repeats = split(style.backgroundRepeat, ',')
  for (let n = pictures.length - 1; n >= 0; n--) {
    const picture = pictures[n]
    if (!picture) continue
    let source: HTMLImageElement | null = null
    let tw = area.w
    let th = area.h
    if (picture.kind === 'url') {
      source = imageOf(picture.src)
      if (!isLoaded(source, onStale) || !source.naturalWidth || !isClean(source, picture.src)) continue
      tw = source.naturalWidth
      th = source.naturalHeight
    }
    const size = sizes[n % sizes.length] ?? 'auto'
    if (size === 'cover' || size === 'contain') {
      const k = (size === 'cover' ? Math.max : Math.min)(area.w / tw, area.h / th)
      tw *= k
      th *= k
    } else {
      const [sw = 'auto', sh = 'auto'] = split(size, ' ')
      const ratio = tw / th
      if (sw !== 'auto') tw = lengthOf(sw, area.w)
      if (sh !== 'auto') th = lengthOf(sh, area.h)
      if (source && sw !== 'auto' && sh === 'auto') th = tw / ratio
      if (source && sw === 'auto' && sh !== 'auto') tw = th * ratio
    }
    if (!(tw >= 0.5 && th >= 0.5)) continue
    const [ox, oy] = placeOf(positions[n % positions.length] ?? '0% 0%', area.w - tw, area.h - th)
    const [repeatX, repeatY = repeatX] = (repeats[n % repeats.length] ?? 'repeat').split(' ')
    const tilesX = repeatX !== 'no-repeat' && repeatX !== 'repeat-y'
    const tilesY = repeatY !== 'no-repeat' && repeatX !== 'repeat-x'
    const x0 = area.x + ox
    const y0 = area.y + oy
    const i0 = tilesX ? Math.floor((bounds.x - x0) / tw) : 0
    const i1 = tilesX ? Math.floor((bounds.x + bounds.w - x0 - 0.01) / tw) : 0
    const j0 = tilesY ? Math.floor((bounds.y - y0) / th) : 0
    const j1 = tilesY ? Math.floor((bounds.y + bounds.h - y0 - 0.01) / th) : 0
    if ((i1 - i0 + 1) * (j1 - j0 + 1) > 400) continue
    for (let j = j0; j <= j1; j++) {
      for (let i = i0; i <= i1; i++) {
        ctx.save()
        ctx.translate(x0 + i * tw, y0 + j * th)
        try {
          if (source) ctx.drawImage(source, 0, 0, tw, th)
          else fillGradient(ctx, picture as Gradient, tw, th)
        } catch {
          // 画布不认识的颜色：略去这一层
        }
        ctx.restore()
      }
    }
  }
}

// ── 文字 ──

const broken = new WeakMap<Text, { key: string; lines: string[] }>()
/** 各行的文字。中文没有空格可供断行，故按页面实际排出的位置二分查找每行的末尾。 */
function linesOf(node: Text, rects: DOMRect[], range: Range) {
  const raw = node.data
  if (rects.length === 1) return [raw]
  const key = `${raw}|${rects.map((r) => r.width.toFixed(1)).join()}`
  const known = broken.get(node)
  if (known?.key === key) return known.lines
  const lines: string[] = []
  let from = 0
  for (let i = 0; i < rects.length; i++) {
    let to = raw.length
    if (i < rects.length - 1) {
      const middle = (rects[i].bottom + rects[i + 1].top) / 2
      let low = from
      while (low < to) {
        const at = (low + to) >> 1
        range.setStart(node, at)
        range.setEnd(node, at + 1)
        // （行首的字在 Safari 中另有一个位于上一行末尾、没有宽度的框；行末收起的空格没有框，算在这一行）
        const r = [...range.getClientRects()].filter((one) => one.width > 0).pop()
        if (r && (r.top + r.bottom) / 2 > middle) to = at
        else low = at + 1
      }
    }
    lines.push(raw.slice(from, to))
    from = to
  }
  broken.set(node, { key, lines })
  return lines
}

function drawText(ctx: Ctx, node: Text, parent: Element, style: CSSStyleDeclaration, range: Range, options: Options, region: Rect) {
  if (!/\S/.test(node.data)) return false
  range.selectNodeContents(node)
  const rects = [...range.getClientRects()].filter((r) => r.width > 0.5)
  const { origin } = options
  const shows = (r: DOMRect) => r.right > region.left && r.left < region.right && r.bottom > region.top && r.top < region.bottom
  if (!rects.some(shows)) return false
  const lines = linesOf(node, rects, range)
  ctx.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`
  if ('letterSpacing' in ctx) ctx.letterSpacing = style.letterSpacing === 'normal' ? '0px' : style.letterSpacing
  ctx.textAlign = 'left'
  ctx.textBaseline = 'alphabetic'
  ctx.fillStyle = options.recolor ? options.recolor(style.color) : style.color
  const metrics = ctx.measureText('国Hg')
  const ascent = metrics.fontBoundingBoxAscent
  const descent = metrics.fontBoundingBoxDescent
  const kept = style.whiteSpace.startsWith('pre')
  const transform = style.textTransform
  rects.forEach((rect, i) => {
    if (!shows(rect)) return
    let line = kept ? lines[i].replace(/\n/g, '') : lines[i].replace(/\s+/g, ' ')
    if (transform === 'uppercase') line = line.toLocaleUpperCase()
    else if (transform === 'lowercase') line = line.toLocaleLowerCase()
    // 行首尾的空格可能已收起：取与实际宽度最接近的写法
    let width = ctx.measureText(line).width
    for (const other of [line.trimStart(), line.trimEnd(), line.trim()]) {
      const w = ctx.measureText(other).width
      if (Math.abs(w - rect.width) < Math.abs(width - rect.width) - 0.1) [line, width] = [other, w]
    }
    let x = rect.left - origin.left
    const y = rect.top - origin.top + (rect.height - ascent - descent) / 2 + ascent
    if (style.textOverflow === 'ellipsis' && parent.scrollWidth > parent.clientWidth + 1) {
      const end = parent.getBoundingClientRect().right - px(style.paddingRight) - px(style.borderRightWidth)
      if (rect.left + width > end + 0.5) {
        let low = 0
        let high = line.length
        while (low < high) {
          const at = (low + high + 1) >> 1
          if (rect.left + ctx.measureText(`${line.slice(0, at)}…`).width <= end) low = at
          else high = at - 1
        }
        return ctx.fillText(`${line.slice(0, low)}…`, x, y)
      }
    }
    // 等宽数字、不支持的字距等使宽度略有出入：横向补足
    const k = width > 0 ? rect.width / width : 1
    if (Math.abs(k - 1) < 0.002 || Math.abs(k - 1) > 0.2) return ctx.fillText(line, x, y)
    ctx.save()
    ctx.translate(x, y)
    ctx.scale(k, 1)
    ctx.fillText(line, 0, 0)
    ctx.restore()
  })
  return true
}

// ── 框 ──

function radiiOf(style: CSSStyleDeclaration, w: number, h: number) {
  const of = (value: string) => lengthOf(value.split(' ')[0], w)
  const r = [style.borderTopLeftRadius, style.borderTopRightRadius, style.borderBottomRightRadius, style.borderBottomLeftRadius].map(of)
  // 相邻两角之和超过边长时一同缩小
  const k = Math.min(1, w / Math.max(r[0] + r[1], r[2] + r[3], 1e-6), h / Math.max(r[1] + r[2], r[3] + r[0], 1e-6))
  return r.map((v) => v * k)
}

const SIDES = ['Top', 'Right', 'Bottom', 'Left'] as const
type Side = { w: number; color: string }
function bordersOf(style: CSSStyleDeclaration): Side[] {
  return SIDES.map((s) => {
    const color = style[`border${s}Color`]
    const shape = style[`border${s}Style`]
    return { w: shape === 'none' || shape === 'hidden' || !isVisible(color) ? 0 : px(style[`border${s}Width`]), color }
  })
}
function paintBorders(ctx: Ctx, style: CSSStyleDeclaration, { x, y, w, h }: Box, radii: number[]) {
  const [t, r, b, l] = bordersOf(style)
  if (!(t.w || r.w || b.w || l.w)) return
  if ([r, b, l].every((s) => s.w === t.w && s.color === t.color)) {
    ctx.beginPath()
    ctx.roundRect(x + t.w / 2, y + t.w / 2, w - t.w, h - t.w, radii.map((v) => Math.max(0, v - t.w / 2)))
    ctx.lineWidth = t.w
    ctx.strokeStyle = t.color
    ctx.setLineDash(/dashed|dotted/.test(style.borderTopStyle) ? [4, 3] : [])
    ctx.stroke()
    ctx.setLineDash([])
    return
  }
  ctx.save()
  ctx.beginPath()
  ctx.roundRect(x, y, w, h, radii)
  ctx.clip()
  for (const [s, bx, by, bw, bh] of [[t, x, y, w, t.w], [r, x + w - r.w, y, r.w, h], [b, x, y + h - b.w, w, b.w], [l, x, y, l.w, h]] as const) {
    if (!s.w) continue
    ctx.fillStyle = s.color
    ctx.fillRect(bx, by, bw, bh)
  }
  ctx.restore()
}

/** 外投的阴影（内阴影略去）。只画在框外，与页面一致。 */
function paintShadow(ctx: Ctx, value: string, { x, y, w, h }: Box, radii: number[], density: number) {
  for (const one of split(value, ',').reverse()) {
    if (/\binset\b/.test(one)) continue
    const lengths = one.match(/-?[\d.]+px/g)
    const color = one.replace(/-?[\d.]+px/g, '').trim()
    if (!lengths || lengths.length < 2 || !isVisible(color)) continue
    const [dx, dy, blur = 0, spread = 0] = lengths.map(px)
    const far = 10000
    ctx.save()
    ctx.beginPath()
    ctx.rect(x - blur * 2 - spread - Math.abs(dx) - 2, y - blur * 2 - spread - Math.abs(dy) - 2, w + (blur * 2 + spread + Math.abs(dx) + 2) * 2, h + (blur * 2 + spread + Math.abs(dy) + 2) * 2)
    ctx.roundRect(x, y, w, h, radii)
    ctx.clip('evenodd')
    ctx.shadowColor = color
    ctx.shadowBlur = blur * density
    ctx.shadowOffsetX = (dx + far) * density
    ctx.shadowOffsetY = dy * density
    ctx.fillStyle = '#000'
    ctx.beginPath()
    ctx.roundRect(x - far - spread, y - spread, Math.max(0, w + 2 * spread), Math.max(0, h + 2 * spread), radii.map((r) => (r ? Math.max(0, r + spread) : 0)))
    ctx.fill()
    ctx.restore()
  }
}

/** backdrop-filter: blur()：缩小再放大，画布的 filter 在 Safari 中不可用。 */
function blurBehind(ctx: Ctx, box: Box, radii: number[], blur: number) {
  const m = ctx.getTransform()
  const left = Math.max(0, Math.floor(box.x * m.a + m.e))
  const top = Math.max(0, Math.floor(box.y * m.d + m.f))
  const w = Math.min(ctx.canvas.width, Math.ceil((box.x + box.w) * m.a + m.e)) - left
  const h = Math.min(ctx.canvas.height, Math.ceil((box.y + box.h) * m.d + m.f)) - top
  if (w < 2 || h < 2) return
  const k = Math.max(1, blur * m.a * 0.8)
  temp ??= document.createElement('canvas')
  temp.width = Math.max(2, Math.round(w / k))
  temp.height = Math.max(2, Math.round(h / k))
  const c = temp.getContext('2d')!
  c.imageSmoothingQuality = 'high'
  c.drawImage(ctx.canvas, left, top, w, h, 0, 0, temp.width, temp.height)
  ctx.save()
  ctx.beginPath()
  ctx.roundRect(box.x, box.y, box.w, box.h, radii)
  ctx.clip()
  ctx.setTransform(1, 0, 0, 1, 0, 0)
  ctx.globalAlpha = 1
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(temp, left, top, w, h)
  ctx.restore()
}

/** 底色、背景图、边框与阴影。 */
function paintBox(ctx: Ctx, style: CSSStyleDeclaration, box: Box, radii: number[], options: Options, bounds = box) {
  const blur = /blur\(([\d.]+)px\)/.exec(style.backdropFilter || style.getPropertyValue('-webkit-backdrop-filter'))
  if (blur) blurBehind(ctx, box, radii, +blur[1])
  if (style.boxShadow !== 'none') paintShadow(ctx, style.boxShadow, box, radii, options.density)
  if (style.backgroundClip !== 'text') {
    if (isVisible(style.backgroundColor)) {
      ctx.beginPath()
      ctx.roundRect(box.x, box.y, box.w, box.h, radii)
      ctx.fillStyle = style.backgroundColor
      ctx.fill()
    }
    if (style.backgroundImage !== 'none') {
      ctx.save()
      ctx.beginPath()
      ctx.roundRect(box.x, box.y, box.w, box.h, radii)
      ctx.clip()
      paintBackgrounds(ctx, style, box, bounds, options.onStale)
      ctx.restore()
    }
  }
  paintBorders(ctx, style, box, radii)
}

/** translate、rotate、scale 与 transform 合起来的矩阵，以左上角为原点；没有时为 null。 */
function matrixOf(style: CSSStyleDeclaration, w: number, h: number) {
  const { transform, rotate, scale, translate } = style
  if (transform === 'none' && (rotate || 'none') === 'none' && (scale || 'none') === 'none' && (translate || 'none') === 'none') return null
  const [ox, oy] = style.transformOrigin.split(' ').map(px)
  const m = new DOMMatrix()
  if (translate && translate !== 'none') {
    const [x, y = '0'] = split(translate, ' ')
    m.translateSelf(lengthOf(x, w), lengthOf(y, h))
  }
  m.translateSelf(ox, oy)
  if (rotate && /^-?[\d.]+deg$/.test(rotate)) m.rotateSelf(parseFloat(rotate))
  if (scale && scale !== 'none') {
    const [x, y = x] = scale.split(' ')
    m.scaleSelf(+x, +y)
  }
  if (transform !== 'none') m.multiplySelf(new DOMMatrix(transform))
  return m.translateSelf(-ox, -oy)
}
const turns = (m: DOMMatrix | null) => !!m && (Math.abs(m.b) > 1e-3 || Math.abs(m.c) > 1e-3)

/** 伪元素只画绝对定位与固定的（分隔线、色块、背景）：其余的在哪里无从得知。 */
export function pseudoOf(element: Element, pseudo: '::before' | '::after') {
  const style = getComputedStyle(element, pseudo)
  if (!style.content || style.content === 'none' || style.content === 'normal' || style.display === 'none') return null
  return style.position === 'absolute' || style.position === 'fixed' ? style : null
}
export function paintPseudo(ctx: Ctx, element: Element, style: CSSStyleDeclaration, options: Options) {
  let left = 0
  let top = 0
  if (style.position === 'absolute') {
    // 相对最近的定位祖先的内边距框
    let base: Element | null = element
    while (base && base !== document.documentElement && getComputedStyle(base).position === 'static') base = base.parentElement
    if (base) {
      const r = base.getBoundingClientRect()
      left = r.left + base.clientLeft
      top = r.top + base.clientTop
    }
  }
  const outer = style.boxSizing === 'border-box' ? 0 : 1
  const w = px(style.width) + outer * (px(style.paddingLeft) + px(style.paddingRight) + px(style.borderLeftWidth) + px(style.borderRightWidth))
  const h = px(style.height) + outer * (px(style.paddingTop) + px(style.paddingBottom) + px(style.borderTopWidth) + px(style.borderBottomWidth))
  if (!(w > 0 && h > 0)) return
  const x = left + px(style.left) + px(style.marginLeft) - options.origin.left
  const y = top + px(style.top) + px(style.marginTop) - options.origin.top
  const alpha = ctx.globalAlpha
  ctx.save()
  ctx.globalAlpha = alpha * Number(style.opacity)
  ctx.translate(x, y)
  const m = matrixOf(style, w, h)
  if (m) ctx.transform(m.a, m.b, m.c, m.d, m.e, m.f)
  paintBox(ctx, style, { x: 0, y: 0, w, h }, radiiOf(style, w, h), options)
  ctx.restore()
}

// ── 遍历 ──

/** 同级之间的先后：0 负的层级，1 常规内容，2 定位与自成层叠的，3 正的层级。 */
function layerOf(style: CSSStyleDeclaration, inFlex: boolean): [layer: number, z: number] {
  const positioned = style.position !== 'static'
  const z = (positioned || inFlex) && style.zIndex !== 'auto' ? parseInt(style.zIndex, 10) || 0 : 0
  if (z) return [z < 0 ? 0 : 3, z]
  const stacks = positioned || style.opacity !== '1' || style.transform !== 'none' || style.filter !== 'none' || style.isolation === 'isolate' || (style.backdropFilter || 'none') !== 'none'
  return [stacks ? 2 : 1, 0]
}
const isEmpty = (r: DOMRect) => r.width <= 0 || r.height <= 0 || (r.width <= 1 && r.height <= 1)
/** 只供朗读、裁去不显示的内容（clip-path: inset(50%) 之类）。表格会撑开所定的 1 像素，单凭尺寸看不出。 */
function isClipped(style: CSSStyleDeclaration, r: DOMRect) {
  if (/^rect\((?:0|1)px,? (?:0|1)px,? (?:0|1)px,? (?:0|1)px\)$/.test(style.clip)) return true
  const inset = /^inset\(([^)]*?)(?: round [^)]*)?\)$/.exec(style.clipPath)
  if (!inset) return false
  const [top, right = top, bottom = top, left = right] = split(inset[1], ' ')
  return lengthOf(top, r.height) + lengthOf(bottom, r.height) >= r.height || lengthOf(left, r.width) + lengthOf(right, r.width) >= r.width
}

/** 把 root 及其内容画进 ctx；ctx 已按 density 缩放。`bare`：root 自己的底色不画。 */
export function drawDom(ctx: Ctx, root: Element, options: Options, bare = false) {
  const { origin, skip, found } = options
  let { region } = options
  /** 实际画过的次数：固定的外框若什么也没画，就不妨碍图的沿用。 */
  let strokes = 0
  const deferred: { element: Element; opacity: number; style: CSSStyleDeclaration }[] = []
  const meets = (r: Rect) => r.right > region.left && r.left < region.right && r.bottom > region.top && r.top < region.bottom
  const range = document.createRange()

  const walk = (element: Element, above: number, style: CSSStyleDeclaration, pinned = false, measured?: DOMRect) => {
    if (skip?.(element, style) || style.display === 'none' || style.visibility === 'hidden') return
    const opacity = above * Number(style.opacity)
    if (opacity < 0.01) return
    if (!pinned && element !== root && (style.position === 'fixed' || style.position === 'sticky')) {
      if (style.position === 'fixed' && parseInt(style.zIndex, 10) < 0) found?.far.push({ element })
      else deferred.push({ element, opacity: above, style })
      return
    }
    const contents = style.display === 'contents'
    const rect = contents ? null : (measured ?? element.getBoundingClientRect())
    if (rect && (isEmpty(rect) || !meets(rect) || isClipped(style, rect))) return
    ctx.globalAlpha = opacity
    const leaf = !element.firstElementChild
    let box: Box = { x: 0, y: 0, w: 0, h: 0 }
    let radii = [0]
    let restore = false
    if (rect) {
      box = { x: rect.left - origin.left, y: rect.top - origin.top, w: rect.width, h: rect.height }
      const m = leaf && (style.transform !== 'none' || (style.rotate || 'none') !== 'none') ? matrixOf(style, px(style.width), px(style.height)) : null
      if (m && turns(m)) {
        // 转过角度的小图形（展开的箭头）：绕中心转回来画
        const w = (element as HTMLElement).offsetWidth || px(style.width)
        const h = (element as HTMLElement).offsetHeight || px(style.height)
        ctx.save()
        restore = true
        ctx.translate(box.x + box.w / 2, box.y + box.h / 2)
        ctx.transform(m.a, m.b, m.c, m.d, 0, 0)
        box = { x: -w / 2, y: -h / 2, w, h }
      }
      radii = radiiOf(style, box.w, box.h)
      if (!(bare && element === root)) {
        const x = Math.max(box.x, region.left - origin.left)
        const y = Math.max(box.y, region.top - origin.top)
        const bounds = restore ? box : { x, y, w: Math.min(box.x + box.w, region.right - origin.left) - x, h: Math.min(box.y + box.h, region.bottom - origin.top) - y }
        if (isVisible(style.backgroundColor) || style.backgroundImage !== 'none' || bordersOf(style).some((s) => s.w)) strokes++
        paintBox(ctx, style, box, radii, options, bounds)
      }
    }
    if (element instanceof SVGSVGElement || element instanceof HTMLImageElement) strokes++
    if (element instanceof SVGSVGElement) drawSvg(ctx, element, style, box, options)
    else if (element instanceof HTMLImageElement) {
      if (isLoaded(element, options.onStale)) isClean(element, element.currentSrc) && drawImage(ctx, element, box, radii, style, options.density)
      else if (found) found.missing = true
    } else if (element instanceof HTMLCanvasElement) {
      if (element.width && element.height && isCleanCanvas(element)) ctx.drawImage(element, box.x, box.y, box.w, box.h)
    } else {
      const clips = !!rect && element !== root && style.overflow !== 'visible' && element !== document.body
      if (clips) {
        ctx.save()
        ctx.beginPath()
        ctx.roundRect(box.x, box.y, box.w, box.h, radii)
        ctx.clip()
      }
      children(element, opacity, style)
      if (clips) ctx.restore()
    }
    if (restore) ctx.restore()
  }

  const children = (element: Element, opacity: number, style: CSSStyleDeclaration) => {
    const inFlex = /flex|grid/.test(style.display)
    const list: { node: Node | null; style: CSSStyleDeclaration | null; pseudo?: '::before' | '::after'; layer: number; z: number; rect?: DOMRect }[] = []
    const addPseudo = (pseudo: '::before' | '::after') => {
      const own = pseudoOf(element, pseudo)
      if (!own) return
      if (own.position === 'fixed') return void found?.far.push({ element, pseudo })
      const [layer, z] = layerOf(own, inFlex)
      list.push({ node: null, style: own, pseudo, layer, z })
    }
    addPseudo('::before')
    for (const node of element.childNodes) {
      if (node.nodeType === 3) {
        list.push({ node, style: null, layer: 1, z: 0 })
        continue
      }
      if (!(node instanceof Element)) continue
      const own = getComputedStyle(node)
      let rect: DOMRect | undefined
      if (own.position !== 'fixed' && own.position !== 'sticky' && own.display !== 'contents') {
        rect = node.getBoundingClientRect()
        if (isEmpty(rect)) {
          // 载入之前没有尺寸的图片：载入后再画
          if (node instanceof HTMLImageElement) isLoaded(node, options.onStale)
          continue
        }
        if (!meets(rect)) continue
      }
      const [layer, z] = layerOf(own, inFlex)
      list.push({ node, style: own, layer, z, rect })
    }
    addPseudo('::after')
    list.sort((a, b) => a.layer - b.layer || a.z - b.z)
    for (const item of list) {
      ctx.globalAlpha = opacity
      if (item.pseudo) paintPseudo(ctx, element, item.style!, options)
      else if (item.style) walk(item.node as Element, opacity, item.style, false, item.rect)
      else if (drawText(ctx, item.node as Text, element, style, range, options, region)) strokes++
    }
  }
  walk(root, 1, getComputedStyle(root))
  for (const { element, opacity, style } of deferred) {
    region = style.position === 'fixed' && options.pinnedIn ? options.pinnedIn : options.region
    strokes = 0
    walk(element, opacity, style, true)
    if (strokes) found?.pinned.push(element)
  }
  ctx.globalAlpha = 1
}

/** 画一项固定的背景。 */
export function drawFar(ctx: Ctx, far: Far, options: Options) {
  if (far.pseudo) {
    const style = pseudoOf(far.element, far.pseudo)
    if (style) paintPseudo(ctx, far.element, style, options)
  } else drawDom(ctx, far.element, options)
}
