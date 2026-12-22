# 第三方代码与素材

## cc-switch

以下部分移植自 [cc-switch](https://github.com/farion1231/cc-switch) 4.0.60（6c5f88a）：

- `core/` 中的用量统计核心库，按会话的统计查询除外
- `Sources/Usage/` 中的数据类型与显示格式，以及 `Sources/Usage/Settings/` 中的用量设置、汇率、模型定价与价格目录同步
- `desktop/` 中与之相应的部分（`src-tauri/src/usage/`、`src/lib/format.ts`），由以上改写为 Rust 与 TypeScript；其中的工具图标取自 cc-switch 的 `src/icons`，标志归各自的权利人所有

界面为本项目自行编写，版式的层次参考了 cc-switch 的用量页、设置页与托盘面板；走势图纵轴刻度的取法移植自 cc-switch。

```
MIT License

Copyright (c) 2025 Jason Young

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Liquid Glass UI

`phone/glass.js`（源码在 `phone/glass/`）改自 [Liquid Glass UI](https://github.com/bilalgursen/liquid-glass) d707245，各文件的出处与改动见 [phone/glass/README.md](phone/glass/README.md)。其中斜边的折射出自 [Glisse](https://github.com/0kzh/glisse)，拖拽按钮的手感出自 Glass HQ 的 [liquid-glass](https://github.com/Glass-HQ/liquid-glass) 0.0.2，二者均为 MIT 许可，经由 Liquid Glass UI 取得。

`desktop/src/glass/kit/` 中的文件原样复制自同一项目的 eb79ea7（3.4.26），没有改动，清单与摘要见其中的 `files.json`；另使用其所依据的 `@ui-sdk/core` 与 `@ui-sdk/react`（Apache-2.0）。

```
MIT License

Copyright (c) 2026 Bilal Abdullah Gürşen

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## 工具图标

`Sources/ToolIcons.swift` 中的图标经由 cc-switch 取得，其中 Claude、OpenAI、Gemini、Grok、MiniMax、Kimi、DeepSeek、Antigravity、GitHub Copilot、WorkBuddy、CodeBuddy 与 Qoder 的图标出自 [Lobe Icons](https://github.com/lobehub/lobe-icons)。

各工具的名称与标志归各自的权利人所有，此处仅用于指明对应的工具，不表示与其存在关联或获得其认可。

```
MIT License

Copyright (c) 2023 LobeHub

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Rust 依赖

编入应用的 Rust 依赖及其许可文本见 [core/LICENSES.txt](core/LICENSES.txt)，由 `core/licenses.py` 根据 `Cargo.lock` 生成。
