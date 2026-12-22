#!/usr/bin/env python3
"""液态玻璃的源文件：由 bilalgursen/liquid-glass 原样复制，不作改动。

    python3 desktop/scripts/kit.py <仓库的本地副本>   复制所需文件，并写下摘要 src/glass/kit/files.json
    python3 desktop/scripts/kit.py                    只核对摘要；不符时返回 1

仓库须位于下列提交；文件清单与参数见 DESIGN.md 第 1.4 节。
"""
import hashlib, json, os, shutil, subprocess, sys

COMMIT = "eb79ea775ff7f099145a2731c4468dc756337fbf"
FILES = """engine.ts dom-snapshot.ts glass-layer.tsx glass-lens.tsx glass-popup.tsx glass-button.tsx glass-card.tsx glass-dialog.tsx glass-menu.tsx glass-popover.tsx
controls/Switch.tsx controls/shared.ts controls/glass/draw.ts controls/glass/physics.ts controls/glass/refractionMap.ts controls/glass/runtime.ts controls/glass/tokens.ts
controls/glass/useGlassCanvas.ts""".split()
KIT = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "src", "glass", "kit")
LIST = os.path.join(KIT, "files.json")


def digest(path):
    return hashlib.sha256(open(path, "rb").read()).hexdigest()


if len(sys.argv) > 1:
    repository = sys.argv[1]
    head = subprocess.run(["git", "-C", repository, "rev-parse", "HEAD"], check=True, capture_output=True, text=True).stdout.strip()
    if head != COMMIT:
        sys.exit(f"仓库位于 {head}，须为 {COMMIT}")
    tracked = subprocess.run(["git", "-C", repository, "ls-files"], check=True, capture_output=True, text=True).stdout.split()
    # 各文件同在一个文件夹中，以 engine.ts 与 glass-layer.tsx 找出它
    roots = [os.path.dirname(path) for path in tracked if path.endswith("glass-layer.tsx") and os.path.join(os.path.dirname(path), "engine.ts") in tracked]
    if len(roots) != 1:
        sys.exit(f"未能确定源文件的位置：{roots}")
    for name in FILES:
        os.makedirs(os.path.dirname(os.path.join(KIT, name)), exist_ok=True)
        shutil.copyfile(os.path.join(repository, roots[0], name), os.path.join(KIT, name))
    with open(LIST, "w", encoding="utf-8") as file:
        json.dump({"commit": COMMIT, "files": {name: digest(os.path.join(KIT, name)) for name in FILES}}, file, indent=1)
        file.write("\n")
if not os.path.exists(LIST):
    sys.exit("尚未复制，见本文件开头的说明")
known = json.load(open(LIST, encoding="utf-8"))["files"]
changed = [name for name in FILES if digest(os.path.join(KIT, name)) != known.get(name)]
if changed:
    sys.exit("与原文件不符：" + "、".join(changed))
print(f"{len(FILES)} 个文件与原文件一致")
