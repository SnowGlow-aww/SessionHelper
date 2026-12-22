// 玻璃的外观。数值是对照 iOS 的液态玻璃逐项看图调出的：中间通透而略带磨砂，边缘折射明显并有亮边，底色不发灰。


export type Look = {
  /** 底色（任意 CSS 颜色，可用 var()）与它遮住背景的程度，0–1。 */
  tint: string
  cover: number
  /** 中间与边缘的模糊，CSS 像素。 */
  blur: number
  edgeBlur: number
  /** 斜边的宽度（占短边一半的比例，0–1）与折射的强弱（边缘内拉的距离 ÷ 斜边宽度 × 2）。 */
  depth: number
  refraction: number
  /** 中间放大的倍数。 */
  zoom: number
  /** 边缘的分色，0–1。 */
  dispersion: number
  saturation: number
  /** 边缘的亮线、斜边上的柔光、内侧的暗影，0–1。 */
  shine: number
  sheen: number
  shade: number
  /** 外缘的细暗线。 */
  line: number
  /** 投影的浓度、范围与下移。 */
  shadow: number
  shadowBlur: number
  shadowOffset: number
  /** 按压时叠加的白。 */
  press: number
}
export type Looks = Partial<Look> & { dark?: Partial<Look> }

export const LIGHT: Look = {
  tint: '#ffffff', cover: 0.42, blur: 5.5, edgeBlur: 0.7, depth: 0.55, refraction: 2.2, zoom: 1.04, dispersion: 0.32, saturation: 1.6,
  shine: 0.95, sheen: 0.35, shade: 0.07, line: 0.08, shadow: 0.12, shadowBlur: 22, shadowOffset: 7, press: 0.35,
}
export const DARK: Look = {
  ...LIGHT, tint: '#1a1a1e', cover: 0.38, saturation: 1.35, shine: 0.55, sheen: 0.12, shade: 0.12, line: 0.25, shadow: 0.4, press: 0.12,
}
/** 透镜抬起时：几乎无色，放大而边缘折射更强。 */
export const LENS_LIGHT: Look = {
  tint: '#ffffff', cover: 0.06, blur: 0, edgeBlur: 0, depth: 0.5, refraction: 1.7, zoom: 1.1, dispersion: 0.45, saturation: 1.15,
  shine: 1, sheen: 0.4, shade: 0.06, line: 0.1, shadow: 0.2, shadowBlur: 14, shadowOffset: 5, press: 0,
}
export const LENS_DARK: Look = { ...LENS_LIGHT, cover: 0.05, shine: 0.75, sheen: 0.18, shade: 0.1, line: 0.3, shadow: 0.45 }

export const resolve = (base: { light: Look; dark: Look }, own: Looks | undefined, dark: boolean): Look => {
  const { dark: night, ...rest } = own ?? {}
  return { ...(dark ? base.dark : base.light), ...rest, ...(dark ? night : undefined) }
}
