// 手机页面的液态玻璃：window.Glass。用法见 README.md，由 build.sh 打包为 ../glass.js。

import { attach, type LayerOptions } from './layer'
import { lens, type LensOptions } from './lens'
import { refresh, stats, supported } from './stage'

const nothing = () => {}
const Glass = {
  /** WebGL2 可用、未开启“降低透明度”，且本次没有因过慢而停用。 */
  get supported() {
    return supported()
  },
  /** 使 host 成为玻璃。再次调用同一元素只更新选项。 */
  attach(host: HTMLElement, options: LayerOptions = {}) {
    if (!supported()) return { update: nothing, pulse: nothing, detach: nothing }
    const { update, pulse, detach } = attach(host, options)
    return { update, pulse, detach }
  },
  /** 标签栏或分段控件中表示当前项的透镜。 */
  lens(host: HTMLElement, options: LensOptions = {}) {
    if (!supported()) return { update: nothing, select: nothing, detach: nothing }
    const { update, select, detach } = lens(host, options)
    return { update, select, detach }
  },
  /** 玻璃背后有观察不到的变化时调用。 */
  refresh,
  stats,
}
declare global {
  interface Window {
    Glass: typeof Glass
  }
}
window.Glass = Glass
