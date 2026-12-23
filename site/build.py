#!/usr/bin/env python3
"""由安装包生成下载页：python3 site/build.py <安装包所在的文件夹> <输出文件夹>

文件夹中的安装包按名称识别系统；页面写明各自的大小与 SHA-256。输出的文件夹整个上传即可。
"""
import hashlib, html, pathlib, shutil, sys

here = pathlib.Path(__file__).resolve().parent
source, target = map(pathlib.Path, sys.argv[1:3])
REPO = "https://github.com/SnowGlow-aww/SessionHelper"

# 系统、识别所用的结尾、按钮上的文字；每个系统的第一项为主要的
KINDS = [("mac", "-mac-arm64.zip", "zip"), ("windows", "-setup.exe", "exe"), ("windows", ".msi", "msi"), ("linux", ".deb", "deb"), ("linux", ".AppImage", "AppImage")]
WORDS = {
    "zh-Hans": {
        "file": "index.html", "swap": ("en.html", "English"), "source": "源代码", "title": "下载 Sessions Helper", "lead": "看清 Claude Code、Codex 与 Antigravity 开着哪些会话、占用多少、用了多少。",
        "systems": {"mac": ("macOS", "macOS 15 及以上，Apple 芯片"), "windows": ("Windows", "Windows 10 22H2 及以上，x64"), "linux": ("Linux", "WebKitGTK 4.1，x86_64")},
        "get": "下载", "other": {"msi": "安装包（.msi）", "AppImage": "其他发行版（.AppImage）"}, "main": {"exe": "安装程序", "deb": "Debian、Ubuntu", "zip": "应用"},
        "docs": "docs", "alt": {"usage": "Mac 版的用量统计", "desktop": "Windows 版的用量统计与面板", "phone": "手机页面：会话、性能、用量与提醒设置"},
        "notes": [
            ("安装包没有代码签名", ["系统会提示来源未知，请只从本页下载。", "<b>macOS</b>：首次打开被拦下后，在“系统设置 › 隐私与安全性”中选择“仍要打开”。", "<b>Windows</b>：出现“Windows 已保护你的电脑”时，点按“更多信息”，再选“仍要运行”。开启了“智能应用控制”的电脑不能运行。"]),
            ("Windows 与 Linux 版刚刚发布", ["只在测试机器上核对过，日常使用中若有问题，请在 <a href=\"%s/issues\">GitHub</a> 上告知。" % REPO, "默认只提醒，不操作任何进程；自动干预须自行在设置中开启。"]),
        ],
        "sums": "SHA-256",
    },
    "en": {
        "file": "en.html", "swap": ("index.html", "简体中文"), "source": "Source code", "title": "Download Sessions Helper", "lead": "See which Claude Code, Codex, and Antigravity sessions are open, what they’re using, and what they’ve cost.",
        "systems": {"mac": ("macOS", "macOS 15 or later, Apple silicon"), "windows": ("Windows", "Windows 10 22H2 or later, x64"), "linux": ("Linux", "WebKitGTK 4.1, x86_64")},
        "get": "Download", "other": {"msi": "Installer package (.msi)", "AppImage": "Any distro (.AppImage)"}, "main": {"exe": "Installer", "deb": "Debian, Ubuntu", "zip": "App"},
        "docs": "docs/en", "alt": {"usage": "Usage statistics on the Mac", "desktop": "Usage statistics and the panel on Windows", "phone": "The phone page: sessions, performance, usage, and alert settings"},
        "notes": [
            ("The installers aren’t code-signed", ["Your system will warn about an unknown source. Download only from this page.", "<b>macOS</b>: after the first attempt is blocked, choose Open Anyway in System Settings › Privacy &amp; Security.", "<b>Windows</b>: when “Windows protected your PC” appears, choose More info, then Run anyway. It can’t run on PCs with Smart App Control turned on."]),
            ("The Windows and Linux versions are new", ["They’ve only been checked on test machines. If something goes wrong in everyday use, please report it on <a href=\"%s/issues\">GitHub</a>." % REPO, "By default the app only alerts you and never touches a process. Automatic actions have to be turned on in Settings."]),
        ],
        "sums": "SHA-256",
    },
}


def size(path):
    n = path.stat().st_size / 1e6
    return f"{n:.0f} MB" if n >= 10 else f"{n:.1f} MB"


files = {}
for path in sorted(source.iterdir()):
    kind = next(((system, name) for system, end, name in KINDS if path.name.endswith(end)), None)
    if kind:
        files[kind] = path
missing = [name for system, _, name in KINDS if (system, name) not in files]
if missing:
    sys.exit(f"缺少安装包：{missing}")

shutil.rmtree(target, ignore_errors=True)
(target / "files").mkdir(parents=True)
for path in files.values():
    shutil.copy2(path, target / "files" / path.name)


def asset(path):
    """图片以内容命名，换图后不会取到旧的缓存"""
    name = f"assets/{path.stem}.{hashlib.sha256(path.read_bytes()).hexdigest()[:10]}{path.suffix}"
    (target / "assets").mkdir(exist_ok=True)
    shutil.copy2(path, target / name)
    return name


def dimensions(path):
    head = path.read_bytes()[16:24]
    return int.from_bytes(head[:4], "big"), int.from_bytes(head[4:], "big")


STYLE = (here / "style.css").read_text()
ICON = asset(here.parent / "phone/apple-touch-icon.png")
sums = {path.name: hashlib.sha256(path.read_bytes()).hexdigest() for path in files.values()}
(target / "files/SHA256.txt").write_text("".join(f"{value}  {name}\n" for name, value in sums.items()))

for language, w in WORDS.items():
    shots = ""
    for name, alt in w["alt"].items():
        path = here.parent / w["docs"] / f"{name}.png"
        width, height = dimensions(path)
        shots += f'<div class="{"mac" if name == "usage" else name}"><img src="{asset(path)}" alt="{alt}" width="{width}" height="{height}" loading="lazy"></div>'
    cards = ""
    for system, (name, needs) in w["systems"].items():
        kinds = [k for s, _, k in KINDS if s == system]
        main, *others = [(k, files[(system, k)]) for k in kinds]
        version = main[1].name.split("-")[1]
        cards += f'<section class="system" data-system="{system}"><h2>{name}<small>{version}</small></h2><p>{needs}</p><a class="get" href="files/{main[1].name}" download><span>{w["get"]}</span><small>{w["main"][main[0]]}&ensp;{size(main[1])}</small></a>'
        cards += "".join(f'<a class="other" href="files/{path.name}" download><span>{w["other"][k]}</span><small>{size(path)}</small></a>' for k, path in others) + "</section>"
    notes = "".join(f"<section><h2>{title}</h2>{''.join(f'<p>{line}</p>' for line in lines)}</section>" for title, lines in w["notes"])
    rows = "".join(f"<li><span>{html.escape(name)}</span><code>{value}</code></li>" for name, value in sums.items())
    (target / w["file"]).write_text(f"""<!doctype html>
<html lang="{language}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{w["title"]}</title>
<meta name="description" content="{w["lead"]}">
<link rel="icon" href="{ICON}">
<style>
{STYLE}</style>
</head>
<body>
<main>
<header><img src="{ICON}" alt=""><h1>Sessions Helper</h1><nav><a href="{w["swap"][0]}">{w["swap"][1]}</a><a href="{REPO}">{w["source"]}</a></nav><p>{w["lead"]}</p></header>
<div class="systems">{cards}</div>
<div class="shots">{shots}</div>
<div class="notes">{notes}</div>
<section class="sums"><h2>{w["sums"]}</h2><ul>{rows}</ul></section>
</main>
<script>
const system = /Windows/.test(navigator.userAgent) ? "windows" : /Mac OS X|Macintosh/.test(navigator.userAgent) && !/iPhone|iPad/.test(navigator.userAgent) ? "mac" : /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent) ? "linux" : "";
document.querySelector(`[data-system="${{system}}"]`)?.classList.add("mine");
document.body.classList.toggle("pc", system === "windows" || system === "linux");
</script>
</body>
</html>
""")
print(f"已生成 {target}，共 {sum(p.stat().st_size for p in target.rglob('*') if p.is_file()) / 1e6:.0f} MB")
