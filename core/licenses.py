#!/usr/bin/env python3
"""汇总编入应用的 Rust 依赖及其许可文本，写入 LICENSES.txt。更新 Cargo.lock 后重新运行。"""
import json, os, re, subprocess

DIR = os.path.dirname(os.path.abspath(__file__))
TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin"]


def linked(target):
    """编入静态库的依赖，不含只在编译时使用的。"""
    out = subprocess.run(["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target],
                         cwd=DIR, check=True, capture_output=True).stdout
    data = json.loads(out)
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    root, seen, stack = data["resolve"]["root"], set(), [data["resolve"]["root"]]
    while stack:
        node = stack.pop()
        if node in seen or any(t["kind"] == ["proc-macro"] for t in packages[node]["targets"]):
            continue
        seen.add(node)
        stack += [d["pkg"] for d in nodes[node]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return {(p["name"], p["version"]): p for p in (packages[i] for i in seen - {root})}


def texts(package):
    """双许可的依赖选用 MIT。"""
    folder = os.path.dirname(package["manifest_path"])
    names = sorted(n for n in os.listdir(folder)
                   if re.match(r"(licen[sc]e|copying|notice|unlicense)", n, re.I) and os.path.isfile(os.path.join(folder, n)))
    mit = [n for n in names if "mit" in n.lower()]
    if mit and "MIT" in (package["license"] or "") and " AND " not in package["license"]:
        names = mit
    if not names:
        raise SystemExit(f"{package['name']} 没有附带许可文本")
    return [open(os.path.join(folder, n), encoding="utf-8").read().strip() for n in names]


packages = {}
for target in TARGETS:
    packages.update(linked(target))
groups = {}
for key, package in sorted(packages.items()):
    for text in texts(package):
        groups.setdefault(text, []).append(key)

lines = ["SessionHelper 编入了下列 Rust 依赖。由 core/licenses.py 生成。", ""]
for (name, version), package in sorted(packages.items()):
    lines.append(f"{name} {version}  {package['license']}  {package['repository'] or 'https://crates.io/crates/' + name}")
lines += ["", "另含 Rust 标准库（MIT OR Apache-2.0，Copyright (c) The Rust Project Contributors，https://github.com/rust-lang/rust）。"]
for text, users in groups.items():
    lines += ["", "=" * 78, "、".join(f"{n} {v}" for n, v in users), "=" * 78, "", text]
open(os.path.join(DIR, "LICENSES.txt"), "w", encoding="utf-8").write("\n".join(lines) + "\n")
print(f"{len(packages)} 个依赖，{len(groups)} 份许可文本")
