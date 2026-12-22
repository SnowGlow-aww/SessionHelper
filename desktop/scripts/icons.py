#!/usr/bin/env python3
"""由 macOS 版的 Sources/ToolIcons.swift 取出内置图标，存为 src-tauri/assets/icons/ 中的 SVG（ZCode 为 PNG），
并写出界面演示所用的 fixtures/demo/icons.json。增减图标时，另改 src-tauri/src/icons/mod.rs 的名单。

应用图标另以 `npx tauri icon <由 AppIcon.icns 取出的 1024 像素 PNG>` 生成，见 src-tauri/icons/。
"""
import base64, json, os, re

DESKTOP = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(DESKTOP, "src-tauri", "assets", "icons")
source = open(os.path.join(DESKTOP, "..", "Sources", "ToolIcons.swift"), encoding="utf-8").read()
os.makedirs(OUT, exist_ok=True)
found = re.findall(r'^\s*"(\w+)": ##"(<svg.*?</svg>)"##', source, re.M | re.S)
for name, svg in found:
    with open(os.path.join(OUT, name + ".svg"), "w", encoding="utf-8") as file:
        file.write(svg + "\n")
zcode = base64.b64decode(re.search(r'static let zcode = "([^"]+)"', source)[1])
with open(os.path.join(OUT, "zcode.png"), "wb") as file:
    file.write(zcode)

mono = re.findall(r'"(\w+)"', re.search(r"static let monochrome: Set<String> = \[(.*?)\]", source)[1])
icons = [{"key": name, "look": "mono" if name in mono else "color", "src": "data:image/svg+xml;base64," + base64.b64encode((svg + "\n").encode()).decode()} for name, svg in found]
icons.append({"key": "zcode", "look": "color", "src": "data:image/png;base64," + base64.b64encode(zcode).decode()})
with open(os.path.join(DESKTOP, "fixtures", "demo", "icons.json"), "w", encoding="utf-8") as file:
    json.dump(icons, file, indent=1)
    file.write("\n")
print(f"{len(icons)} 个图标：{'、'.join(icon['key'] for icon in icons)}")
