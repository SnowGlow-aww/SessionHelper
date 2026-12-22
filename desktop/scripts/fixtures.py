#!/usr/bin/env python3
"""编译 scripts/fixtures.swift 与 macOS 版的源码，写出 fixtures/ 中的数据。须在 macOS 上运行，且已编译核心库。

    python3 desktop/scripts/fixtures.py <libusage_core.a 所在的文件夹>     例如 .build/core-arm64

demo/form.json 与 demo/themes.json 由桌面版自己的代码写出，在此之后于 src-tauri/ 中运行：UPDATE_FIXTURES=1 cargo test --lib current
"""
import glob, os, platform, shutil, subprocess, sys, tempfile

DESKTOP = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ROOT, OUT = os.path.dirname(DESKTOP), os.path.join(DESKTOP, "fixtures")
if len(sys.argv) != 2:
    sys.exit(__doc__)
for folder in ("settings", "phone", "demo"):
    os.makedirs(os.path.join(OUT, folder), exist_ok=True)
build = tempfile.mkdtemp(prefix="sessions-helper-fixtures-")
try:
    sources = [os.path.join(DESKTOP, "scripts", "fixtures.swift")] + glob.glob(ROOT + "/Sources/**/*.swift", recursive=True)
    # 不含应用自己的入口
    subprocess.run(["swiftc", "-Onone", "-swift-version", "5", "-D", "TESTING", "-parse-as-library", "-target", platform.machine() + "-apple-macos15", "-module-cache-path", build + "/cache",
                    "-import-objc-header", ROOT + "/core/include/usage_core.h", "-L", os.path.abspath(sys.argv[1]), "-lusage_core", "-o", build + "/fixtures", *sources], check=True)
    # 固定的时区，与运行者所在的地区无关；取其中正在使用的钟点，使“当天”有足够的数据
    from datetime import datetime, timezone
    offset = (17 - datetime.now(timezone.utc).hour + 12) % 24 - 12
    zone = f"Etc/GMT{-offset:+d}" if offset else "UTC"
    subprocess.run([build + "/fixtures", OUT], check=True, env={"PATH": "/usr/bin:/bin", "HOME": build, "TZ": zone, "SESSIONHELPER_PHONE_PAGES": ROOT + "/phone"})
finally:
    shutil.rmtree(build)
