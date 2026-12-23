# 液态玻璃

手机页面中的玻璃：标签栏、圆形按钮与分段控件会折射其后的内容。网页不能使用系统的材质，因此用 WebGL2 自绘。成品为 `../glass.js` 与 `../glass.css`，此目录为其源码。

## 来源

改自 [Liquid Glass UI](https://github.com/bilalgursen/liquid-glass)，版本 `d70724586b42ff349881d3a8241c6545422a9d5c`（2026-12-07），MIT 许可。许可全文见仓库根目录的 `THIRD-PARTY.md`。

| 文件 | 出处与改动 |
| --- | --- |
| `dom-snapshot.ts` | 原 `dom-snapshot.ts`。背景与渐变的解析、遍历的次序沿用；补上：中文的断行、省略号、各边不同的边框、四角不同的圆角、外投阴影、绝对定位与固定的伪元素、旋转的小图形、深色下反相的图标、SVG 中由样式表给出的外观与 `<use>`；模糊不再依赖 Safari 没有的 `ctx.filter`；SVG 的外观写成属性，不受内容安全策略限制 |
| `engine.ts` | 原 `engine.ts` 的精简重写。保留斜边折射、分色、模糊取样、弹簧与按压的光；去掉水滴、融合、弹出面板、径向弯曲等用不到的部分。页面的图可以比玻璃大，滚动时只移动取样位置，不再逐帧重画与上传，过渡与滚动期间也沿用原来的图；各块合在一起复制，减少 WebKit 的等待 |
| `layer.ts` | 按 `glass-layer.ts` 重写：按压时胀大与拖拽的手感沿用原来的做法 |
| `lens.ts` | 思路取自 `glass-lens.ts`，手势与绘制为重写：透镜可伸出标签栏之外，并折射标签栏自身与其后的页面 |
| `stage.ts`、`look.ts`、`index.ts` | 自行编写：帧循环、对页面变化的观察、停用的条件、外观的数值与接口 |

## 用法

```html
<link rel="stylesheet" href="/app.css">
<link rel="stylesheet" href="/glass.css">
<script src="/glass.js" defer></script>
```

```js
Glass.attach(nav);                       // 标签栏，position: fixed
Glass.lens(nav);                         // 当前项的水滴；随 aria-current / aria-selected / aria-pressed / aria-checked 移动
Glass.attach(button);                    // 圆形按钮：按下时胀大并受光
Glass.attach(nav, { blur: 6, dark: { cover: .45 } });      // 调整外观，见 look.ts
Glass.lens(nav, { onSelect: (index, item) => show(index) });
```

- `Glass.supported`：WebGL2 可用、未开启“降低透明度”，且本次没有因过慢而停用（连续 1.5 秒每帧超过 24 毫秒，且试停几帧后确实变快；低电量模式限为 30 帧时不算）。为 `false` 时各接口都不起作用，元素保持 CSS 外观。
- `Glass.attach(host, options)` → `{ update, pulse, detach }`。对同一元素再次调用只更新选项。
- `Glass.lens(host, options)` → `{ select(index, animate), update, detach }`。`items` 为各项的选择器，默认取 `role=tab`、`role=radio` 的后代，没有则取直属的 `a` 与 `button`。未给 `onSelect` 时触发该项的 `click`；`onSelect` 返回 `false` 时退回原处。宿主不是玻璃也可以单独使用。
- `Glass.refresh()`：玻璃背后有观察不到的变化时调用，一般不需要。

宿主须有自己的 CSS 外观（底色、边框、阴影），玻璃画出之后由玻璃代替；`border-radius` 决定玻璃的形状。标签栏的节点应保持不变，不要每次重画都新建。暂时离开页面的宿主放回后自行恢复，不必重新接入。玻璃加进宿主的节点（画布与高亮）都在最后，页面自己的子节点次序不变，但不要用 `:last-child` 选取其中的项。静止时高亮的颜色取 `--glass-pill`。不应出现在折射中的元素加上 `data-glass-skip`。

固定不动的背景用 `position: fixed; z-index: -1` 的元素或伪元素（例如 `body::before`），它会单独成层，滚动时不必重画。

## 重新生成

```sh
ROLLDOWN=/path/to/rolldown TSC=/path/to/tsc ./build.sh
```

省略 `ROLLDOWN` 时经 `npx` 取用固定版本（1.2.15）；给出 `TSC` 时先作类型检查。
