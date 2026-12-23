// 玻璃的外观参数：近于白的薄层（深色为主题的面色），边缘有折射而不发灰。各值以截图核对过，改动后须在浅色、深色与各主题下再看一遍。
import { useMemo } from "react";
import { useTheme } from "@/app/store";
import { useSide } from "@/app/theme";
import { GLOW, GLOW_SMALL, MORPH_GLOW, MORPH_GLOW_SMALL, setGlassTempo } from "./kit/engine";
import type { GlassOptics } from "./kit/glass-layer";
import { SURFACE_CARD } from "./kit/glass-popup";

setGlassTempo("quick");
// 按下时透入的光：原来的强度在深色下会使整块玻璃发白，打开下拉时尤其刺眼
for (const glow of [GLOW, GLOW_SMALL, MORPH_GLOW, MORPH_GLOW_SMALL]) Object.assign(glow, { amount: 0.7, halo: 0.1 });

const light: GlassOptics = { bendMode: "bezel", bendDepth: 0.3, refraction: 2.4, dispersion: 0.3, rimShine: 0.9, zoom: 1.08, clearBlur: 0.1, mirror: 0, inner: 0.12, reflection: 0.2, shadow: 0.5, outlineColor: "#000000", outlineAlpha: 0.13, outlineWidth: 0.8 };
const dark: GlassOptics = { bendMode: "bezel", bendDepth: 0.55, refraction: 2.4, dispersion: 0.35, rimShine: 0.16, rim: 0.4, zoom: 1.08, clearBlur: 0.1, mirror: 0, inner: 0.2, reflection: 0.25, shadow: 0.6 };
/** 以自身颜色上色的（主要按钮）：只留边缘的光 */
const painted: GlassOptics = { inner: 0, reflection: 0, fresnel: 0.25, caustic: 0, bevel: 0.7, rim: 0.45, shadow: 0.4 };
/** 板：平整的磨砂，只在边缘折射，不加光影；阴影为 CSS。与组件的 GlassCard 相同 */
const flat: GlassOptics = { ...SURFACE_CARD.optics, bendMode: "radial", refraction: 1, dispersion: 0, magnify: 0, light: 0, cursorLight: false, shadow: 0 };

export interface Look { tint: number; optics: GlassOptics; painted: GlassOptics; pane: { tint: number; blur: number; optics: GlassOptics } }

/** 按当前主题与明暗得出：tint 为设置中的“底色浓度” */
export function useLook(): Look {
  const theme = useTheme(), side = useSide(), surface = theme[side].surface ?? "#ffffff", { tint } = theme.glass;
  return useMemo(() => {
    const base = side === "dark" ? dark : light, cover = tint / 100;
    return {
      tint: cover,
      optics: { ...base, tintColor: surface, dark: { tint: cover, tintColor: surface } },
      painted,
      // 浮层与对话框须压得住其下的文字，因此浓度另有下限
      pane: { tint: 0.72 + 0.2 * cover, blur: SURFACE_CARD.blur, optics: { ...flat, tintColor: surface, dark: { ...flat.dark, tint: 0.72 + 0.2 * cover, tintColor: surface, borderAlpha: 0.26 } } },
    };
  }, [side, surface, tint]);
}
