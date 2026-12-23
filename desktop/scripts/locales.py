#!/usr/bin/env python3
"""界面文字的译文。

    python3 desktop/scripts/locales.py           由 macOS 版的 English*.swift 生成 locales/en.json 与 recorded.json
    python3 desktop/scripts/locales.py --check   列出未经 t 的中文、缺少的译文、插入处不一致与没有用到的译文；有前三种时返回 1

en.json 不可手改；桌面版另有的文字写入 locales/<部分>.en.json，优先于它。键为中文原文，另写明场合的为“原文#场合”（tc）；
会存盘的文字（recorded!）在该文件中以“记录:”开头。行尾注释写有“不译”的一行略过。
"""
import glob, json, os, re, sys

DESKTOP = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SOURCES = os.path.join(os.path.dirname(DESKTOP), "Sources")
LOCALES = os.path.join(DESKTOP, "locales")
CJK = re.compile("[\u3400-\u9fff\u3001-\u303f\uff00-\uffef]")
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0"}


def unescape(text):
    text = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda m: chr(int(m[1], 16)), text)
    return re.sub(r"\\(.)", lambda m: ESCAPES.get(m[1], m[1]), text, flags=re.S)


def generate():
    """与原版 English.text 相同：先列出的为准。桌面版不限于 Mac，因此其中的“this Mac”改称 computer。"""
    tables = {}
    for path in glob.glob(SOURCES + "/**/*.swift", recursive=True):
        source = open(path, encoding="utf-8").read()
        for name, body in re.findall(r"static let (\w+): \[String: String\] = \[\n(.*?)\n    \]", source, re.S):
            if "extension English" in source or "enum English" in source:
                tables[name] = {unescape(k): unescape(v) for k, v in re.findall(r'^\s*"((?:[^"\\]|\\.)*)"\s*:\s*"((?:[^"\\]|\\.)*)"\s*,', body, re.M)}
    order = re.search(r"private static let parts = \[(.*?)\]", open(SOURCES + "/Live/Language.swift", encoding="utf-8").read())[1].split(", ")
    assert set(order) == set(tables), (order, list(tables))
    text = {}
    for name in order:
        for key, value in tables[name].items():
            text.setdefault(key, re.sub(r"\b([Tt])his Mac\b", r"\1his computer", value))
    write("en.json", text)
    write("recorded.json", tables["recorded"])
    print(f"en.json {len(text)} 条，recorded.json {len(tables['recorded'])} 条")


def write(name, table):
    with open(os.path.join(LOCALES, name), "w", encoding="utf-8") as file:
        file.write(json.dumps(dict(sorted(table.items())), ensure_ascii=False, indent=1) + "\n")


def literals(source):
    """给出 (位置, 文字, 起始的引号)。注释略去；Rust 的原始字符串与 TypeScript 的模板同样列出。"""
    out, i, n = [], 0, len(source)
    while i < n:
        c = source[i]
        if source.startswith("//", i):
            i = source.find("\n", i) if "\n" in source[i:] else n
        elif source.startswith("/*", i):
            i = source.index("*/", i) + 2
        elif m := re.compile(r'r(#*)"').match(source, i) if c == "r" and not re.match(r"\w", source[i - 1 : i]) else None:
            end = source.index('"' + m[1], m.end())
            out.append((i, source[m.end() : end], '"'))
            i = end + 1 + len(m[1])
        elif c == "'" and re.compile(r"'(\\.[^']*|[^'\\])'").match(source, i):
            m = re.compile(r"'(\\.[^']*|[^'\\])'").match(source, i)
            out.append((i, unescape(m[1]), "'"))
            i = m.end()
        elif c in "\"`" or c == "'" and re.compile(r"'(?:[^'\\\n]|\\.)*'").match(source, i) and not re.match(r"[<&\w]", source[i - 1 : i]):
            j = i + 1
            while j < n and source[j] != c:
                j += 2 if source[j] == "\\" else 1
            out.append((i, unescape(source[i + 1 : j]), c))
            i = j + 1
        else:
            i += 1
    return out


def jsx(source):
    """标签之间直接写出的文字。注释换为空白，位置不变"""
    source = re.sub(r"(?m)(?:^|(?<=\s))//.*$|/\*.*?\*/", lambda m: re.sub(r"[^\n]", " ", m[0]), source)
    return [(m.start(1), m[1]) for m in re.finditer(r">([^<>{}]*[\u3400-\u9fff][^<>{}]*)<", source)]


def holes(text):
    return set(re.findall(r"\{(\d+)", text))


def check():
    names = sorted(os.path.basename(path) for path in glob.glob(LOCALES + "/*.en.json"))
    own = {name: json.load(open(os.path.join(LOCALES, name), encoding="utf-8")) for name in names}
    text = json.load(open(os.path.join(LOCALES, "en.json"), encoding="utf-8"))
    saved = json.load(open(os.path.join(LOCALES, "recorded.json"), encoding="utf-8"))
    for table in own.values():
        text.update(table)
    saved.update({key[3:]: value for key, value in text.items() if key.startswith("记录:")})
    problems, used = [], set()
    files = [p for pattern in ("src/**/*.ts", "src/**/*.tsx", "src-tauri/src/**/*.rs") for p in glob.glob(os.path.join(DESKTOP, pattern), recursive=True)]
    for path in sorted(files):
        if "/glass/kit/" in path or "/ui/gallery/" in path or path.endswith(("types.ts", ".test.ts", ".test.tsx")) or path.endswith("/tests.rs"):
            continue
        source = open(path, encoding="utf-8").read()
        lines, name = source.split("\n"), os.path.relpath(path, DESKTOP)
        # 测试放在文件末尾，其中的文字不必译
        end = source.find("#[cfg(test)]\nmod tests") if path.endswith(".rs") else -1
        end = len(source) if end < 0 else end
        found = literals(source) + ([(at, words, None) for at, words in jsx(source)] if path.endswith(".tsx") else [])
        for at, words, quote in found:
            if at >= end:
                continue
            before = source[max(0, at - 40) : at]
            call = re.search(r"(?<![\w.])(t|tc|recorded)!?\(\s*$", before)
            number = source.count("\n", 0, at) + 1
            if quote and call:
                key = words
                if call[1] == "tc":
                    scene = re.compile(r'"\s*,\s*"([^"]+)"').search(source, source.index(quote, at + 1))
                    key = f"{words}#{scene[1]}" if scene and f"{words}#{scene[1]}" in text else words
                table = saved if call[1] == "recorded" else text
                used.add("记录:" + key if call[1] == "recorded" and "记录:" + key in text else key)
                if CJK.search(key) and key not in table:
                    problems.append(f"{name}:{number}: 缺少译文：{key}")
                elif key in table and holes(key.split("#")[0]) != holes(table[key]):
                    problems.append(f"{name}:{number}: 插入处不一致：{key} → {table[key]}")
            elif CJK.search(words) and "不译" not in lines[number - 1] and not re.search(r'tc!?\(\s*"(?:[^"\\]|\\.)*"\s*,\s*$', source[max(0, at - 200) : at]):
                problems.append(f"{name}:{number}: 未经 t：{words.strip()[:60]}")
    for problem in problems:
        print(problem)
    for name, table in own.items():
        for key in table.keys() - used:
            print(f"locales/{name}: 没有用到：{key}")
    print(f"共 {len(problems)} 处须处理")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(check() if "--check" in sys.argv else generate())
