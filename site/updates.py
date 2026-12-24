#!/usr/bin/env python3
"""由安装包生成自动更新的清单：python3 site/updates.py <安装包所在的文件夹> <输出文件夹> <密钥文件夹> [--any-key]

写出 <输出文件夹>/updates/mac.json 与 desktop.json，随后以公钥核对。输出文件夹与 site/build.py 相同，须在它之后运行：它会清空该文件夹。
更新内容取自 changes.json，其中须有各安装包的版本。

密钥文件夹中有 update.key（Ed25519 私钥，base64 的 32 字节）与 update.pub，tauri.key 与 tauri.key.pub（由 tauri signer generate 建立）；
后者设有密码的，以环境变量 TAURI_SIGNING_PRIVATE_KEY_PASSWORD 给出。公钥须与两版源码中的一致，--any-key 不作此项核对，供试用。
写出之后、上传前后各以应用本身的代码核对一次，见 tests/main.swift 的 --released 与 desktop/src-tauri/src/updates/package.rs 的 released_packages_are_accepted。
须在 macOS 上运行，并已在 desktop/ 中执行 npm ci：签名以 Swift 的 CryptoKit 计算，minisign 签名由其中的 Tauri 命令行工具写出。
"""
import base64, datetime, hashlib, json, os, pathlib, plistlib, re, shutil, subprocess, sys, tempfile, zipfile

SITE = "https://sakimizuki.accr.cc/web"
# 备用的下载处：网站过慢或取不到时，应用同时从 GitHub Release 下载同一文件。标签取 Mac 版的版本号
MIRROR = "https://github.com/SnowGlow-aww/SessionHelper/releases/download"
# 桌面版：清单中的平台键与安装包名称的结尾。先为区分安装方式的，后为通用的；须与 desktop/src-tauri/src/updates/ 所查找的一致
DESKTOP = {
    "windows-x86_64-nsis": "-windows-x64-setup.exe",
    "windows-x86_64-msi": "-windows-x64.msi",
    "linux-x86_64-appimage": "-linux-x86_64.AppImage",
    "linux-x86_64-deb": "-linux-amd64.deb",
    "windows-x86_64": "-windows-x64-setup.exe",
    "linux-x86_64": "-linux-x86_64.AppImage",
}
MAC, MAC_ARCH, MAC_IDENTIFIER = "-mac-arm64.zip", ["arm64"], "com.amia.sessionhelper"
LANGUAGES = ("zh-Hans", "en")
# 两版源码中写有公钥的文件
KEYED = {"update.pub": ("Sources/Update/UpdateFeed.swift", "desktop/src-tauri/src/updates/manifest.rs"), "tauri.key.pub": ("desktop/src-tauri/src/updates/manifest.rs",)}

here = pathlib.Path(__file__).resolve().parent
root = here.parent

# 每行一项，均为 base64；私钥只由它读取
HELPER = """
import CryptoKit
import Foundation
func data(_ text: some StringProtocol) -> Data { Data(base64Encoded: text.trimmingCharacters(in: .whitespacesAndNewlines)) ?? Data() }
let arguments = CommandLine.arguments
switch arguments[1] {
case "verify":
    while let line = readLine() {
        let parts = line.split(separator: " ").map(data)
        print(parts.count == 3 && (try? Curve25519.Signing.PublicKey(rawRepresentation: parts[0]))?.isValidSignature(parts[1], for: parts[2]) == true ? "ok" : "bad")
    }
default:
    let key = try Curve25519.Signing.PrivateKey(rawRepresentation: data(String(contentsOfFile: arguments[2], encoding: .utf8)))
    print(key.publicKey.rawRepresentation.base64EncodedString())
    while let line = readLine() { print(try key.signature(for: data(line)).base64EncodedString()) }
}
"""


def encode(data):
    return base64.b64encode(data).decode()


def statement(target, version, sha256, size):
    return f"sessionshelper-update\n{target}\n{version}\n{sha256}\n{size}\n".encode()


class Package:
    def __init__(self, path, end):
        self.path, self.name = path, path.name
        self.version = path.name[: -len(end)].split("-")[-1]
        if not re.fullmatch(r"\d{1,9}(\.\d{1,9}){2}", self.version):
            sys.exit(f"名称中的版本号无法识别：{path.name}")
        data = path.read_bytes()
        self.size, self.sha256, self.blake = len(data), hashlib.sha256(data).hexdigest(), hashlib.blake2b(data).digest()

    def entry(self, tag):
        return {"url": f"{SITE}/files/{self.name}", "mirror": f"{MIRROR}/{tag}/{self.name}", "sha256": self.sha256, "size": self.size}


def find(source, end):
    found = [path for path in sorted(source.iterdir()) if path.name.endswith(end)]
    if len(found) != 1:
        sys.exit(f"应恰有一个名称以 {end} 结尾的安装包，实有 {len(found)} 个")
    return Package(found[0], end)


def changes(system, version):
    lines = json.loads((here / "changes.json").read_text(encoding="utf-8")).get(system, {}).get(version, {})
    if any(not lines.get(language) for language in LANGUAGES):
        sys.exit(f"changes.json 中缺少 {system} {version} 的更新内容")
    return {language: lines[language] for language in LANGUAGES}


def inspect(package):
    """应用的说明文件，与名称中的版本核对"""
    with zipfile.ZipFile(package.path) as archive:
        names = [name for name in archive.namelist() if re.fullmatch(r"[^/]+\.app/Contents/Info\.plist", name)]
        info = plistlib.loads(archive.read(names[0])) if len(names) == 1 else {}
    if (info.get("CFBundleIdentifier"), info.get("CFBundleShortVersionString")) != (MAC_IDENTIFIER, package.version):
        sys.exit(f"{package.name} 中的应用与名称不符")
    # 没有此标记的，安装之后不再自动更新
    if info.get("SessionHelperPackage") is not True:
        sys.exit(f"{package.name} 不是以 ./build.sh --package 打包的")
    return info


def minisign(package, key, folder):
    """Tauri 的签名工具把结果写在文件旁边，因此在临时文件夹中进行"""
    copy = folder / package.name
    shutil.copyfile(package.path, copy)
    environment = {"TAURI_SIGNING_PRIVATE_KEY_PASSWORD": "", **{name: value for name, value in os.environ.items() if not name.startswith("TAURI_SIGNING_PRIVATE_KEY") or name.endswith("PASSWORD")}, "CI": "true"}
    done = subprocess.run(["npx", "--no", "--", "tauri", "signer", "sign", "--private-key-path", str(key), "--app-version", package.version, str(copy)], cwd=root / "desktop", env=environment, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    signature = folder / (package.name + ".sig")
    if done.returncode or not signature.exists():
        sys.exit(f"未能签名 {package.name}：\n{done.stdout}")
    copy.unlink()
    return signature.read_text().strip()


def opened(signature, public, package):
    """minisign 签名所含的两项签名，以 (公钥, 签名, 内容) 列出，由 HELPER 核对"""
    key = base64.b64decode(base64.b64decode(public).decode().splitlines()[1])
    _, first, comment, second = base64.b64decode(signature).decode().splitlines()[:4]
    first, trusted = base64.b64decode(first), comment[len("trusted comment: "):]
    if first[:2] != b"ED" or first[2:10] != key[2:10]:
        sys.exit(f"{package.name} 的 minisign 签名与公钥不符")
    return [(key[10:], first[10:], package.blake), (key[10:], base64.b64decode(second), first[10:] + trusted.encode())]


def main():
    given = [argument for argument in sys.argv[1:] if not argument.startswith("--")]
    if len(given) != 3 or set(sys.argv[1:]) - set(given) - {"--any-key"}:
        sys.exit(__doc__)
    source, target, keys = map(pathlib.Path, given)
    public = {name: (keys / name).read_text().strip() for name in KEYED}
    if "--any-key" not in sys.argv:
        for name, files in KEYED.items():
            if missing := [file for file in files if not (root / file).exists() or public[name] not in (root / file).read_text(encoding="utf-8")]:
                sys.exit(f"{name} 与源码中的公钥不一致：{'、'.join(missing)}")

    mac, desktop = find(source, MAC), {key: find(source, end) for key, end in DESKTOP.items()}
    versions = {package.version for package in desktop.values()}
    if len(versions) != 1:
        sys.exit(f"桌面版各安装包的版本不同：{'、'.join(sorted(versions))}")
    version, info = versions.pop(), inspect(mac)
    for package in (mac, *desktop.values()):
        copy = target / "files" / package.name
        if copy.exists() and hashlib.sha256(copy.read_bytes()).hexdigest() != package.sha256:
            sys.exit(f"{copy} 与 {package.path} 内容不同，请先运行 site/build.py")
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    tag = f"v{mac.version}"
    notes = {"mac": changes("mac", mac.version), "desktop": changes("desktop", version)}

    with tempfile.TemporaryDirectory(prefix="sessions-helper-updates-") as folder:
        folder = pathlib.Path(folder)
        (folder / "helper.swift").write_text(HELPER)
        subprocess.run(["swiftc", "-module-cache-path", str(folder / "cache"), "-o", str(folder / "helper"), str(folder / "helper.swift")], check=True)
        run = lambda lines, *arguments: subprocess.run([str(folder / "helper"), *arguments], input="".join(line + "\n" for line in lines), check=True, stdout=subprocess.PIPE, text=True).stdout.split()

        targets = {"mac": mac, **desktop}
        signer, *proofs = run([encode(statement(key, package.version, package.sha256, package.size)) for key, package in targets.items()], "sign", str(keys / "update.key"))
        if signer != public["update.pub"]:
            sys.exit("update.pub 与 update.key 不是一对")
        proofs = dict(zip(targets, proofs))
        signatures = {package.name: minisign(package, (keys / "tauri.key").resolve(), folder) for package in {package.name: package for package in desktop.values()}.values()}

        feeds = {
            "mac.json": {"version": mac.version, "minimum": info["LSMinimumSystemVersion"], "arch": MAC_ARCH, **mac.entry(tag), "date": now, "notes": notes["mac"], "proof": proofs["mac"]},
            "desktop.json": {"version": version, "notes": "\n".join(notes["desktop"]["en"]), "pub_date": now, "changes": notes["desktop"],
                             "platforms": {key: {"signature": signatures[package.name], **package.entry(tag), "proof": proofs[key]} for key, package in desktop.items()}},
        }
        (target / "updates").mkdir(parents=True, exist_ok=True)
        for name, feed in feeds.items():
            (target / "updates" / name).write_text(json.dumps(feed, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")

        # 重新读取写出的文件，以公钥逐项核对
        written = {name: json.loads((target / "updates" / name).read_text(encoding="utf-8")) for name in feeds}
        claims = [("mac", written["mac.json"]["version"], written["mac.json"])] + [(key, written["desktop.json"]["version"], entry) for key, entry in written["desktop.json"]["platforms"].items()]
        checks, trusted = [], base64.b64decode(public["update.pub"])
        for key, version, entry in claims:
            package = targets[key]
            if (entry["url"], entry["mirror"]) != (f"{SITE}/files/{package.name}", f"{MIRROR}/{tag}/{package.name}") or (entry["sha256"], entry["size"]) != (package.sha256, package.path.stat().st_size):
                sys.exit(f"{key} 的内容与安装包不符")
            checks.append((trusted, base64.b64decode(entry["proof"]), statement(key, version, entry["sha256"], entry["size"])))
            if "signature" in entry:
                checks += opened(entry["signature"], public["tauri.key.pub"], package)
        answers = run([" ".join(map(encode, check)) for check in checks], "verify")
        if answers != ["ok"] * len(checks):
            shutil.rmtree(target / "updates")
            sys.exit("写出的清单未通过核对，已删去")
    for name in feeds:
        size = (target / "updates" / name).stat().st_size
        if size > 256 << 10:
            sys.exit(f"{name} 超过 256 KB")
        print(f"已写出 updates/{name}：{written[name]['version']}，{size} 字节")
    print(f"{len(checks)} 项签名均已核对")


main()
