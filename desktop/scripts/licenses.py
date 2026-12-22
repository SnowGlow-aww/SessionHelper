#!/usr/bin/env python3
"""汇总编入桌面版的依赖及其许可文本，写入 desktop/LICENSES.txt，随安装包附上。更新 Cargo.lock 或 package-lock.json 后重新运行。

    python3 desktop/scripts/licenses.py           写出
    python3 desktop/scripts/licenses.py --check   只核对，与现有的不同时返回 1

Rust 的依赖由 cargo metadata 得出，两个系统的合在一起；前端的依赖取自 node_modules，须先 npm ci。不含只在编译时使用的。
另行改写或原样复制的代码见仓库根目录的 THIRD-PARTY.md。
"""
import json, os, re, subprocess, sys

DESKTOP = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TARGETS = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"]
OUT = os.path.join(DESKTOP, "LICENSES.txt")
# 列在 devDependencies 中，但其内容编入样式表
BUNDLED = ["tailwindcss"]
# 没有随附许可文本而声明为 MIT 的，按标准文本写出
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def linked(target):
    """编入应用的 crate，不含本仓库的与只在编译时使用的"""
    command = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target]
    data = json.loads(subprocess.run(command, cwd=os.path.join(DESKTOP, "src-tauri"), check=True, capture_output=True).stdout)
    packages, nodes = {p["id"]: p for p in data["packages"]}, {n["id"]: n for n in data["resolve"]["nodes"]}
    seen, stack = set(), [data["resolve"]["root"]]
    while stack:
        node = stack.pop()
        if node in seen or any(t["kind"] == ["proc-macro"] for t in packages[node]["targets"]):
            continue
        seen.add(node)
        stack += [d["pkg"] for d in nodes[node]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return [packages[node] for node in seen if packages[node]["source"]]


def installed():
    """编入页面的 npm 包"""
    lock = json.load(open(os.path.join(DESKTOP, "package-lock.json"), encoding="utf-8"))["packages"]
    for path, entry in lock.items():
        name = path.split("node_modules/")[-1]
        folder = os.path.join(DESKTOP, path)
        # 只随 TypeScript 使用的类型声明不进入页面；其他系统的可选依赖没有安装
        if not path or (entry.get("dev") and name not in BUNDLED) or name.startswith("@types/") or not os.path.isdir(folder):
            continue
        manifest = json.load(open(os.path.join(folder, "package.json"), encoding="utf-8"))
        repository = manifest.get("repository") or ""
        address = repository.get("url", "") if isinstance(repository, dict) else repository
        author = manifest.get("author") or ""
        author = author.get("name", "") if isinstance(author, dict) else author
        yield {"name": name, "version": entry["version"], "license": manifest.get("license") or entry.get("license"), "folder": folder, "authors": [author] if author else [],
               "repository": re.sub(r"^(git\+)?(https?://|ssh://git@|git://)", "https://", address).removesuffix(".git") or f"https://www.npmjs.com/package/{name}"}


def texts(package):
    """双许可的依赖选用 MIT"""
    names = sorted(n for n in os.listdir(package["folder"]) if re.match(r"(licen[sc]e|copying|copyright|notice|unlicense)", n, re.I))
    paths = [os.path.join(package["folder"], n) for n in names]
    # 有的放在名为 LICENSES 的文件夹中
    paths = sorted(p for path in paths for p in ([os.path.join(path, n) for n in os.listdir(path)] if os.path.isdir(path) else [path]))
    mit = [p for p in paths if "mit" in os.path.basename(p).lower()]
    if mit and "MIT" in (package["license"] or "") and " AND " not in package["license"]:
        paths = mit
    found = [open(p, encoding="utf-8", errors="replace").read().replace("\r\n", "\n").strip() for p in paths if os.path.isfile(p)]
    if found:
        return found
    if "MIT" not in (package["license"] or ""):
        return []
    holders = ", ".join(re.sub(r"\s*<[^>]*>", "", author) for author in package["authors"]) or f"the {package['name']} authors"
    return [f"MIT License\n\nCopyright (c) {holders}\n\n{MIT}"]


def crates():
    found = {}
    for target in TARGETS:
        for p in linked(target):
            found[p["name"], p["version"]] = {"name": p["name"], "version": p["version"], "license": (p["license"] or "").replace("/", " OR "), "folder": os.path.dirname(p["manifest_path"]), "authors": p["authors"],
                                              "repository": p["repository"] or f"https://crates.io/crates/{p['name']}"}
    return [found[key] for key in sorted(found)]


def compose():
    parts = [("Rust", crates()), ("npm", sorted(installed(), key=lambda p: p["name"]))]
    lines, groups, bare = ["Sessions Helper 桌面版（Windows 与 Linux）编入了下列依赖。由 desktop/scripts/licenses.py 生成。"], {}, []
    for title, packages in parts:
        lines += ["", f"── {title} ──", ""]
        for p in packages:
            lines.append(f"{p['name']} {p['version']}  {p['license']}  {p['repository']}")
            found = texts(p)
            if not found:
                bare.append(f"{p['name']} {p['version']}（{p['license']}）")
            for text in found:
                groups.setdefault(text, []).append(f"{p['name']} {p['version']}")
    lines += ["", "另含 Rust 标准库（MIT OR Apache-2.0，Copyright (c) The Rust Project Contributors，https://github.com/rust-lang/rust）。",
              "以 MPL-2.0 许可的依赖没有改动，源码可由上列地址取得。"]
    if bare:
        lines += ["", "下列依赖的发布包中没有许可文本，其许可以所列名称为准，文本见 https://spdx.org/licenses/ ：", *bare]
    for text, users in groups.items():
        lines += ["", "=" * 78, "、".join(users), "=" * 78, "", text]
    return "\n".join(lines) + "\n", [len(packages) for _, packages in parts], len(groups), bare


if __name__ == "__main__":
    text, counts, groups, bare = compose()
    if "--check" in sys.argv:
        same = os.path.exists(OUT) and open(OUT, encoding="utf-8").read() == text
        print("LICENSES.txt 与依赖一致" if same else "LICENSES.txt 已过时，请重新运行 desktop/scripts/licenses.py")
        sys.exit(0 if same else 1)
    with open(OUT, "w", encoding="utf-8") as file:
        file.write(text)
    print(f"Rust {counts[0]} 个、npm {counts[1]} 个依赖，{groups} 份许可文本；没有文本的 {len(bare)} 个：{'、'.join(bare)}")
