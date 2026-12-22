// 全页共用一个 WebGL2 上下文：逐块画出玻璃，再复制到各自的 2D 画布上，因此不受上下文数量的限制。
//
// 改自 liquid-glass 的 engine.ts（MIT，https://github.com/bilalgursen/liquid-glass，版本 d707245）：
// 斜边的折射与分色（原出自 Glisse，MIT，https://github.com/0kzh/glisse）、模糊的取样、受光的边缘、按压的光、弹簧与橡皮筋。
// 与原文最大的不同：页面的图只在内容变化时上传一次，滚动时仅移动取样的位置（见 README.md）。

export type Rgba = [number, number, number, number]
export type Tex = { tex: WebGLTexture | null; w: number; h: number; version: number }
export const newTex = (): Tex => ({ tex: null, w: 0, h: 0, version: 0 })

export const lerp = (a: number, b: number, t: number) => a + (b - a) * t
export const clamp = (v: number, a = 0, b = 1) => Math.max(a, Math.min(b, v))

/** 阻尼弹簧：omega 为快慢，zeta 为阻尼（小于 1 会回弹）。仍在动时返回 true。 */
export type Spring = { x: number; v: number }
export function spring(s: Spring, target: number, omega: number, zeta: number, dt: number, rest = 5e-4) {
  const d = s.x - target
  if (zeta > 0.9995) {
    const b = s.v + omega * d
    const e = Math.exp(-omega * dt)
    s.x = target + (d + b * dt) * e
    s.v = (s.v - omega * b * dt) * e
  } else {
    const wd = omega * Math.sqrt(1 - zeta * zeta)
    const b = (s.v + zeta * omega * d) / wd
    const e = Math.exp(-zeta * omega * dt)
    const cos = Math.cos(wd * dt)
    const sin = Math.sin(wd * dt)
    const x = (d * cos + b * sin) * e
    s.x = target + x
    s.v = e * wd * (b * cos - d * sin) - zeta * omega * x
  }
  if (Math.abs(s.x - target) >= rest || Math.abs(s.v) >= rest * 10) return true
  s.x = target
  s.v = 0
  return false
}
/** 橡皮筋：短拉几乎一比一，长拉趋近 limit。 */
export const rubber = (offset: number, limit: number) => (limit > 0 ? Math.sign(offset) * limit * (1 - 1 / ((Math.abs(offset) * 0.55) / limit + 1)) : 0)

/** 一帧玻璃。长度均为 CSS 像素，原点为画布左上角。 */
export type Frame = {
  w: number
  h: number
  dpr: number
  /** 玻璃的中心与半宽半高、圆角。 */
  body: [number, number, number, number]
  radius: number
  /** 斜边的宽度、边缘处内拉的距离、放大倍数、分色（占内拉距离的比例）。 */
  bezel: [number, number, number, number]
  /** 中间与边缘的模糊（标准差）、饱和度。 */
  frost: [number, number, number]
  tint: Rgba
  /** 边缘的亮线、内侧的暗影、斜边上的柔光、外缘的细暗线。 */
  rim: [number, number, number, number]
  /** 投影的浓度、柔和的范围、下移。 */
  shadow: [number, number, number]
  /** 按压的光：中心、半径、强度；末项为叠加的白。 */
  glow: [number, number, number, number]
  white: number
  /** 页面的图、固定的背景与标签层；map 为 [偏移 x, 偏移 y, 倍率 x, 倍率 y]，由画布坐标得到取样坐标。 */
  page: Tex
  pageMap: Rgba
  /** 页面的图每 CSS 像素的点数。 */
  density: number
  far: Tex
  farMap: Rgba
  front?: Tex
  frontMap?: Rgba
  /** 标签层之下的底（静止时的高亮）。 */
  pill?: Rgba
}

const VERTEX = `#version 300 es
in vec2 a;
void main() { gl_Position = vec4(a, 0.0, 1.0); }`

const FRAGMENT = `#version 300 es
precision highp float;
uniform vec4 U[13];
uniform float uFloor;
uniform sampler2D uPage, uFar, uFront;
out vec4 outColor;
#define SIZE U[0].xy
#define DPR U[0].z
#define RADIUS U[0].w
#define CENTER U[1].xy
#define HALF U[1].zw
#define BEZEL U[2]
#define FROST U[3]
#define TINT U[4]
#define RIM U[5]
#define SHADOW U[6]
#define GLOW U[7]
#define PAGE U[8]
#define FAR U[9]
#define FRONT U[10]
#define PILL U[11]
#define HAS_FRONT U[12].x
#define FIELD U[12].y
#define DENSITY U[12].z
#define WHITE U[12].w

vec3 behind(vec2 p, float lod) {
  vec4 c = textureLod(uPage, (p + PAGE.xy) * PAGE.zw, lod);
  vec3 b = c.rgb + (1.0 - c.a) * textureLod(uFar, (p + FAR.xy) * FAR.zw, 0.0).rgb;
  if (HAS_FRONT > 0.5) {
    b = mix(b, PILL.rgb, PILL.a);
    vec4 f = textureLod(uFront, (p + FRONT.xy) * FRONT.zw, lod);
    b = f.rgb + (1.0 - f.a) * b;
  }
  return b;
}
// 高斯模糊：沿黄金角螺旋取样，每处读取与间距相当的一级缩图，滚动时不闪烁。
vec3 frosted(vec2 p, float sigma) {
  if (sigma < 0.25) return behind(p, 0.0);
  float lod = max(log2(sigma * 0.95 * DENSITY) - 0.4, 0.0);
  vec3 sum = vec3(0.0);
  float total = 0.0;
  for (int i = 0; i < 24; i++) {
    float f = float(i) + 0.5;
    float r = sqrt(f / 24.0) * 2.3 * sigma;
    float a = f * 2.39996323;
    float w = exp(-0.5 * r * r / (sigma * sigma));
    sum += behind(p + r * vec2(cos(a), sin(a)), lod) * w;
    total += w;
  }
  return sum / total;
}
float box(vec2 p, vec2 b, float r) {
  vec2 q = abs(p) - b + r;
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
// 由边缘指向外的方向。
vec2 outward(vec2 p, vec2 b, float r) {
  vec2 q = abs(p) - b + r;
  vec2 s = vec2(p.x < 0.0 ? -1.0 : 1.0, p.y < 0.0 ? -1.0 : 1.0);
  if (q.x > 0.0 && q.y > 0.0) return s * normalize(q);
  return q.x > q.y ? vec2(s.x, 0.0) : vec2(0.0, s.y);
}

void main() {
  vec2 px = vec2(gl_FragCoord.x, SIZE.y * DPR - (gl_FragCoord.y - uFloor)) / DPR;
  vec2 local = px - CENTER;
  float d = box(local, HALF, RADIUS);

  // 投影：一近一远，靠外渐隐；贴着边缘另有一条极细的暗线，浅色页面上据此看得出边界。
  float near = clamp(1.0 - (box(local - vec2(0.0, SHADOW.z * 0.4), HALF, RADIUS) + 2.0) / (SHADOW.y * 0.45 + 2.0), 0.0, 1.0);
  float wide = clamp(1.0 - (box(local - vec2(0.0, SHADOW.z), HALF, RADIUS) + SHADOW.y * 0.35) / (SHADOW.y * 1.35), 0.0, 1.0);
  float shade = SHADOW.x * (0.35 * near * near + wide * wide) + RIM.w * exp(-max(d, 0.0) * 1.6);
  vec4 outside = vec4(0.0, 0.0, 0.0, clamp(shade, 0.0, 0.8));

  float mask = clamp(0.5 - d * DPR, 0.0, 1.0);
  if (mask <= 0.0) {
    outColor = outside;
    return;
  }

  // 斜边的折射：离边缘占斜边宽度 x 处，看到的是再往里 bend × (1 − √((2 − x) x)) 的内容。
  vec2 way = outward(local, HALF, FIELD);
  float x = clamp(-d / max(BEZEL.x, 0.01), 0.0, 1.0);
  float pull = BEZEL.y * (1.0 - sqrt((2.0 - x) * x));
  vec2 base = CENTER + local / BEZEL.z - way * pull;
  vec2 spread = way * pull * BEZEL.w;
  float sigma = mix(FROST.y, FROST.x, smoothstep(0.1, 1.0, x));
  vec3 glass;
  if (dot(spread, spread) * DPR * DPR > 0.06) {
    // 分色：红取远处，蓝取近处；不模糊时多取几处，使颜色连续
    if (sigma < 0.25) {
      // 越近边缘内容压得越紧：读取相应的一级缩图，否则会有彩色的杂点
      float tight = 1.0 + BEZEL.y / BEZEL.x * (1.0 - x) / sqrt(max((2.0 - x) * x, 1e-3));
      float lod = max(log2(max(length(spread) / 2.5, tight * 0.75 / DPR) * DENSITY), 0.0);
      vec3 a = behind(base + spread, lod), b = behind(base + spread * 0.5, lod), c = behind(base, lod);
      vec3 e = behind(base - spread * 0.5, lod), f = behind(base - spread, lod);
      glass = vec3((a.r + b.r) * 0.5, (b.g * 0.5 + c.g + e.g * 0.5) * 0.5, (e.b + f.b) * 0.5);
    } else glass = vec3(frosted(base + spread * 0.75, sigma).r, frosted(base, sigma).g, frosted(base - spread * 0.75, sigma).b);
  } else glass = frosted(base, sigma);

  if (FROST.z != 1.0) glass = clamp(mix(vec3(dot(glass, vec3(0.2126, 0.7152, 0.0722))), glass, FROST.z), 0.0, 1.0);
  glass = mix(glass, TINT.rgb, TINT.a);

  // 光自左上来：受光的两侧（左上与右下的回光）亮，其余两侧略暗。
  float facing = pow(min(abs(way.x * 0.62 + way.y * 0.78), 1.0), 1.4);
  float lit = way.x * 0.62 + way.y * 0.78 < 0.0 ? 1.0 : 0.72;
  float depth = -d;
  glass *= 1.0 - RIM.y * (1.0 - facing * 0.6) * exp(-depth * 0.45);
  glass += RIM.z * facing * lit * exp(-depth * 0.32) * (1.0 - glass);
  float line = clamp(1.0 - pow(max(depth, 0.0) / 1.35, 1.5), 0.0, 1.0);
  glass = mix(glass, min(glass * 0.45 + 0.75, 1.0), clamp(RIM.x * line * (0.22 + 0.78 * facing * lit), 0.0, 1.0));

  // 按压的光：提亮原有的颜色，再叠一层白。
  if (GLOW.w > 0.0) {
    vec2 g = (local - GLOW.xy) / max(GLOW.z, 1.0);
    float at = GLOW.w * exp(-dot(g, g));
    float l = max(dot(glass, vec3(0.2126, 0.7152, 0.0722)), 1e-3);
    glass *= pow(l, 1.0 / (1.0 + at)) / l;
    glass = mix(glass, vec3(1.0), clamp(at * WHITE, 0.0, 0.6));
  }
  outColor = mix(outside, vec4(clamp(glass, 0.0, 1.0), 1.0), mask);
}`

const COUNT = 13 * 4

export type Engine = {
  readonly lost: boolean
  upload: (to: Tex, from: HTMLCanvasElement, mipmapped: boolean) => void
  free: (tex: Tex) => void
  /** 画一帧，待 flush 时复制到 to；与上一帧完全相同时什么也不做，返回 false。 */
  draw: (to: CanvasRenderingContext2D, frame: Frame, last: Last) => boolean
  /** 把画好的各块一并复制出去：WebKit 每次从 WebGL 画布取图都要等它画完，合在一起只等一次。 */
  flush: () => void
}
export type Last = { u: Float32Array; key: string }
export const newLast = (): Last => ({ u: new Float32Array(COUNT), key: '' })

export function createEngine(onLost: () => void): Engine | null {
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = 2
  const gl = canvas.getContext('webgl2', { alpha: true, premultipliedAlpha: true, antialias: false, depth: false, stencil: false })
  if (!gl) return null
  const program = gl.createProgram()!
  for (const [type, source] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, FRAGMENT]] as const) {
    const shader = gl.createShader(type)!
    gl.shaderSource(shader, source)
    gl.compileShader(shader)
    gl.attachShader(program, shader)
  }
  gl.linkProgram(program)
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    if (!gl.isContextLost()) console.warn('[glass]', gl.getProgramInfoLog(program), ...(gl.getAttachedShaders(program) ?? []).map((s) => gl.getShaderInfoLog(s)))
    return null
  }
  gl.useProgram(program)
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW)
  const a = gl.getAttribLocation(program, 'a')
  gl.enableVertexAttribArray(a)
  gl.vertexAttribPointer(a, 2, gl.FLOAT, false, 0, 0)
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true)
  ;['uPage', 'uFar', 'uFront'].forEach((name, i) => gl.uniform1i(gl.getUniformLocation(program, name), i))
  const U = gl.getUniformLocation(program, 'U')
  const uFloor = gl.getUniformLocation(program, 'uFloor')

  let lost = false
  canvas.addEventListener('webglcontextlost', (e) => {
    e.preventDefault()
    lost = true
    onLost()
  })

  const upload = (to: Tex, from: HTMLCanvasElement, mipmapped: boolean) => {
    if (lost) return
    gl.activeTexture(gl.TEXTURE0)
    const { width: w, height: h } = from
    if (!to.tex || to.w !== w || to.h !== h) {
      if (to.tex) gl.deleteTexture(to.tex)
      to.tex = gl.createTexture()
      gl.bindTexture(gl.TEXTURE_2D, to.tex)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, mipmapped ? gl.LINEAR_MIPMAP_LINEAR : gl.LINEAR)
      gl.texStorage2D(gl.TEXTURE_2D, mipmapped ? Math.floor(Math.log2(Math.max(w, h))) + 1 : 1, gl.RGBA8, w, h)
      to.w = w
      to.h = h
    } else gl.bindTexture(gl.TEXTURE_2D, to.tex)
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, from)
    if (mipmapped) gl.generateMipmap(gl.TEXTURE_2D)
    to.version++
  }

  const u = new Float32Array(COUNT)
  let pending: { to: CanvasRenderingContext2D; w: number; h: number; y: number }[] = []
  let used = 0
  const flush = () => {
    if (!lost)
      for (const { to, w, h, y } of pending) {
        to.clearRect(0, 0, w, h)
        to.drawImage(canvas, 0, canvas.height - y - h, w, h, 0, 0, w, h)
      }
    pending = []
    used = 0
  }
  const bind = (unit: number, tex: Tex | undefined) => {
    gl.activeTexture(gl.TEXTURE0 + unit)
    gl.bindTexture(gl.TEXTURE_2D, tex?.tex ?? null)
  }
  return {
    get lost() {
      return lost
    },
    upload,
    free: (tex) => {
      gl.deleteTexture(tex.tex)
      tex.tex = null
      tex.w = tex.h = 0
    },
    draw: (to, f, last) => {
      if (lost || !f.page.tex || !f.far.tex || (f.front && !f.front.tex)) return false
      const W = Math.round(f.w * f.dpr)
      const H = Math.round(f.h * f.dpr)
      if (W < 2 || H < 2) return false
      const field = Math.min(Math.max(f.radius, f.bezel[0]), Math.min(f.body[2], f.body[3]))
      const put = (row: number, ...values: number[]) => u.set(values, row * 4)
      put(0, f.w, H / f.dpr, f.dpr, f.radius)
      put(1, ...f.body)
      put(2, ...f.bezel)
      put(3, ...f.frost, 0)
      put(4, ...f.tint)
      put(5, ...f.rim)
      put(6, ...f.shadow, 0)
      put(7, ...f.glow)
      put(8, ...f.pageMap)
      put(9, ...f.farMap)
      put(10, ...(f.frontMap ?? [0, 0, 1, 1]))
      put(11, ...(f.pill ?? [0, 0, 0, 0]))
      put(12, f.front ? 1 : 0, field, f.density, f.white)
      const key = `${W}x${H}|${f.page.version}|${f.far.version}|${f.front?.version}`
      if (key === last.key && u.every((v, i) => v === last.u[i])) return false
      last.key = key
      last.u.set(u)
      if (to.canvas.width !== W || to.canvas.height !== H) {
        to.canvas.width = W
        to.canvas.height = H
      }
      // 共用的画布只增不减，各块自下而上叠放；改变大小会清空它，先把已画的取走
      if (canvas.width < W || canvas.height < used + H) {
        const h = used + H
        flush()
        canvas.width = Math.max(canvas.width, W)
        canvas.height = Math.max(canvas.height, h)
      }
      gl.viewport(0, used, W, H)
      bind(0, f.page)
      bind(1, f.far)
      bind(2, f.front ?? f.far)
      gl.uniform4fv(U, u)
      gl.uniform1f(uFloor, used)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      pending.push({ to, w: W, h: H, y: used })
      used += H
      return true
    },
    flush,
  }
}
