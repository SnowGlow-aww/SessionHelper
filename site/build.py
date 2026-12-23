#!/usr/bin/env python3
"""由安装包生成介绍页：python3 site/build.py <安装包所在的文件夹> <输出文件夹>

文件夹中的安装包按名称识别系统；页面写明各自的大小与 SHA-256。输出的文件夹整个上传即可。
文字在 zh.json 与 en.json，结构在 page.html，演示在 demo.js（node site/demo.js 核对其判定）。图片转为 WebP，需要 cwebp。
"""
import base64, hashlib, html, json, pathlib, re, shutil, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
root = here.parent
source, target = map(pathlib.Path, sys.argv[1:3])
REPO = "https://github.com/SnowGlow-aww/SessionHelper"

# 系统、识别所用的结尾、类别；每个系统的第一项为主要的
KINDS = [("mac", "-mac-arm64.zip", "zip"), ("windows", "-setup.exe", "exe"), ("windows", ".msi", "msi"), ("linux", ".deb", "deb"), ("linux", ".AppImage", "AppImage")]
# 用量统计所支持的工具，次序与应用相同；LIVE 为能显示打开着的会话的
TOOLS = {"claude": "Claude Code", "codex": "Codex", "agy": "Antigravity", "opencode": "OpenCode", "pi": "Pi", "dsh": "DeepSeek Harness", "grokbuild": "Grok Build", "gemini": "Gemini CLI", "copilot": "GitHub Copilot CLI",
         "kimi": "Kimi Code", "omp": "Oh My Pi", "mcode": "MiniMax Code", "qoder": "Qoder CLI", "codebuddy": "CodeBuddy", "workbuddy": "WorkBuddy", "zcode": "ZCode"}
LIVE = ["claude", "codex", "agy", "opencode", "pi", "dsh", "grokbuild"]


def size(path):
    n = path.stat().st_size / 1e6
    return f"{n:.0f} MB" if n >= 10 else f"{n:.1f} MB"


def publish(data, stem, suffix):
    """以内容命名，换图后不会取到旧的缓存"""
    name = f"assets/{stem}.{hashlib.sha256(data).hexdigest()[:10]}{suffix}"
    (target / name).write_bytes(data)
    return name


def shot(folder, name, alt):
    path = root / folder / f"{name}.png"
    head = path.read_bytes()[16:24]
    width, height = int.from_bytes(head[:4], "big"), int.from_bytes(head[4:], "big")
    data = subprocess.run(["cwebp", "-quiet", "-q", "88", "-m", "6", "-sharp_yuv", str(path), "-o", "-"], check=True, capture_output=True).stdout
    return f'<img class="shot" src="{publish(data, name, ".webp")}" alt="{html.escape(alt)}" width="{width}" height="{height}" loading="lazy">'


def icons():
    """工具图标取自应用的源码。同一页中的渐变等编号不能相同，逐个加上前缀"""
    text = (root / "Sources/ToolIcons.swift").read_text()
    found = {}
    for key, svg in re.findall(r'"(\w+)": ##"(<svg.*?</svg>)"##', text):
        svg = re.sub(r'\b(id="|url\(#|href="#)', lambda match: match[1] + key + "-", svg)
        mono = re.search(r"monochrome: Set<String> = \[(.*?)\]", text)[1]
        if f'"{key}"' in mono:
            svg = svg.replace('"#000"', '"currentColor"')
        found[key] = re.sub(r'<svg width="[^"]*" height="[^"]*"', '<svg aria-hidden="true"', svg, count=1)
    found["zcode"] = f'<img src="data:image/png;base64,{re.search(r"zcode = .([A-Za-z0-9+/=]+)", text)[1]}" alt="">'
    return found


files = {}
for path in sorted(source.iterdir()):
    kind = next(((system, name) for system, end, name in KINDS if path.name.endswith(end)), None)
    if kind:
        files[kind] = path
if missing := [name for system, _, name in KINDS if (system, name) not in files]:
    sys.exit(f"缺少安装包：{missing}")

shutil.rmtree(target, ignore_errors=True)
for folder in ("files", "assets"):
    (target / folder).mkdir(parents=True)
for path in files.values():
    shutil.copy2(path, target / "files" / path.name)
sums = {path.name: hashlib.sha256(path.read_bytes()).hexdigest() for path in files.values()}
(target / "files/SHA256.txt").write_text("".join(f"{value}  {name}\n" for name, value in sums.items()))

ICON, ICONS = publish((root / "phone/apple-touch-icon.png").read_bytes(), "icon", ".png"), icons()
template, style, script = ((here / name).read_text() for name in ("page.html", "style.css", "demo.js"))

for language, docs in (("zh", "docs"), ("en", "docs/en")):
    w = json.loads((here / f"{language}.json").read_text())
    systems = ""
    for system, (name, needs) in w["systems"].items():
        main, *others = [(kind, files[system, kind]) for each, _, kind in KINDS if each == system]
        systems += f'<section class="system" data-system="{system}"><h3>{name}<small>{main[1].name.split("-")[1]}</small></h3><p>{needs}</p><a class="file get" href="files/{main[1].name}" download><span>{w["get"]}</span><small>{w["main"][main[0]]}&ensp;{size(main[1])}</small></a>'
        systems += "".join(f'<a class="other" href="files/{path.name}" download><span>{w["other"][kind]}</span><small>{size(path)}</small></a>' for kind, path in others) + "</section>"
    head, rows = w["checksHead"], w["checksRows"]
    quiet = {rows[0][2], rows[-1][2]}
    table = "<thead><tr>" + "".join(f'<th scope="col">{cell}</th>' for cell in head) + "</tr></thead><tbody>"
    for first, trigger, *acts in rows:
        table += f'<tr><th scope="row">{first}</th><td>{trigger}</td>' + "".join(f'<td data-mode-name="{name}"{"" if act in quiet else " class=stop"}>{act}</td>' for name, act in zip(head[2:], acts)) + "</tr>"
    tools = lambda keys: "".join(f"<li>{ICONS[key]}{TOOLS[key]}</li>" for key in keys)
    parts = {
        **{key: value for key, value in w.items() if isinstance(value, str)},
        "icon": ICON, "repo": REPO, "style": style, "script": script,
        "curves": "".join(f'<li data-curve="{key}" class="{key}"><b>{name}</b><span>{note}</span><em>{verdict}</em></li>' for key, name, note, verdict in w["curves"]),
        "checksTable": table + "</tbody>",
        "touch": "".join(f"<li>{line}</li>" for line in w["touch"]),
        "tree": "".join(f'<li class="{kind}" style="--depth:{depth}">{name}<span>{note}</span></li>' for depth, name, note, kind in w["tree"]),
        "toolsLive": tools(LIVE), "toolsAll": tools(TOOLS),
        **{f"shot{name.capitalize()}": shot(docs, name, w["alt"][name]) for name in ("sessions", "performance", "usage", "desktop", "phone")},
        "systems": systems, "notes": "".join(f"<p>{line.replace('{repo}', REPO)}</p>" for line in w["notes"]),
        "sumRows": "".join(f"<li>{name}<code>{value}</code></li>" for name, value in sums.items()),
        "json": json.dumps(w, ensure_ascii=False).replace("<", "\\u003c"),
    }
    (target / w["file"]).write_text(re.sub(r"\{(\w+)\}", lambda match: parts[match[1]], template))
print(f"已生成 {target}，共 {sum(p.stat().st_size for p in target.rglob('*') if p.is_file()) / 1e6:.0f} MB")
