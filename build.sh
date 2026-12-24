#!/bin/zsh
# 编译 Sessions Helper。
#   ./build.sh            编译、签名，安装到 /Applications 并打开
#   ./build.sh --package  打包出 SessionHelper.zip，不安装；默认临时签名，不含开发者信息
#   ./build.sh --test     运行测试
#
# 需要 Xcode 与 Rust（https://rustup.rs）。
#
# 环境变量：
#   SESSIONHELPER_BUILD_DIR      编译产物目录，默认是仓库里的 .build
#   SESSIONHELPER_SIGN_IDENTITY  签名身份。安装到本机时默认使用钥匙串里第一张 Apple Development 证书，没有则临时签名。
#                                打包时给出的须为 Developer ID Application 证书，且须同时给出下一项
#   SESSIONHELPER_NOTARY         公证所用的凭据，为传给 xcrun notarytool 的参数，如 "--keychain-profile 名称"
#   SESSIONHELPER_ARCHS          要编译的架构，默认为本机架构；"arm64 x86_64" 为通用二进制
set -e
setopt extended_glob
DIR="${0:A:h}"
BUILD="${SESSIONHELPER_BUILD_DIR:-$DIR/.build}"
APP="/Applications/Sessions Helper.app"
# 更名之前的位置
FORMER=/Applications/SessionHelper.app
MODE="${1:-}"
mkdir -p "$BUILD"
FLAGS=(-O -whole-module-optimization -swift-version 5 -module-cache-path "$BUILD/module-cache")

if [[ "$MODE" == "--test" ]]; then
  arch="$(uname -m)"
  CARGO_TARGET_DIR="$BUILD/cargo" "$DIR/core/build.sh" "$BUILD/core-$arch" "${arch/arm64/aarch64}-apple-darwin"
  COMMON=(-target "$arch-apple-macos15" -import-objc-header "$DIR/core/include/usage_core.h")
  LIB="$BUILD/testing"
  mkdir -p "$LIB"
  # 应用源码编译为一个模块，各组测试共用；没有改动时不重新编译
  if [[ ! -f "$LIB/libSessionHelper.a" || -n "$(find "$DIR/Sources" "$DIR/core/include" "$DIR/build.sh" -newer "$LIB/libSessionHelper.a" -print -quit)" ]]; then
    rm -f "$LIB/libSessionHelper.a"
    swiftc $FLAGS $COMMON -D TESTING -enable-testing -parse-as-library -emit-library -static -emit-module -module-name SessionHelper \
      -emit-module-path "$LIB/SessionHelper.swiftmodule" -o "$LIB/libSessionHelper.a" "$DIR"/Sources/**/*.swift
  fi
  LINK=($COMMON -I "$LIB" -L "$LIB" -lSessionHelper -L "$BUILD/core-$arch" -lusage_core)
  swiftc $FLAGS $LINK -o "$BUILD/tests" "$DIR"/tests/*.swift & main=$!
  swiftc $FLAGS $LINK -o "$BUILD/tests-usage" "$DIR"/tests/usage/*.swift & usage=$!
  wait $main
  wait $usage
  # 测试以中文界面核对，不随系统的语言与地区改变
  CHINESE=(-AppleLanguages '(zh-Hans)' -AppleLocale zh_CN)
  # 各组互不相关，同时运行；任一失败即为失败
  "$BUILD/tests-usage" $CHINESE > "$BUILD/tests-usage.log" 2>&1 & usage=$!
  "$BUILD/tests" --processes $CHINESE > "$BUILD/tests-processes.log" 2>&1 & processes=$!
  failed=0
  "$BUILD/tests" $CHINESE || failed=1
  wait $processes || failed=1
  wait $usage || failed=1
  cat "$BUILD/tests-processes.log" "$BUILD/tests-usage.log"
  exit $failed
fi

IDENTITY="${SESSIONHELPER_SIGN_IDENTITY:-}"
NOTARY=(${=SESSIONHELPER_NOTARY:-})
if [[ "$MODE" == "--package" && -n "$IDENTITY" && ${#NOTARY} -eq 0 ]]; then
  echo "以开发者证书打包须经公证，请给出 SESSIONHELPER_NOTARY" >&2
  exit 1
fi

ARCHS=(${=SESSIONHELPER_ARCHS:-$(uname -m)})
binaries=()
for arch in $ARCHS; do
  CARGO_TARGET_DIR="$BUILD/cargo" "$DIR/core/build.sh" "$BUILD/core-$arch" "${arch/arm64/aarch64}-apple-darwin"
  swiftc $FLAGS -parse-as-library -target "$arch-apple-macos15" -import-objc-header "$DIR/core/include/usage_core.h" \
    -L "$BUILD/core-$arch" -lusage_core -Xlinker -S -o "$BUILD/SessionHelper-$arch" "$DIR"/Sources/**/*.swift
  binaries+=("$BUILD/SessionHelper-$arch")
done

STAGE="$BUILD/stage/Sessions Helper.app"
rm -rf "$BUILD/stage"
mkdir -p "$STAGE/Contents/MacOS" "$STAGE/Contents/Resources"
lipo -create -output "$STAGE/Contents/MacOS/SessionHelper" $binaries
cp "$DIR/Info.plist" "$STAGE/Contents/"
# macOS 26 起的图标资源，随明暗与着色变化；Xcode 较旧而不能编译时，只用 AppIcon.icns（由 make-icon.sh 生成）
xcrun actool "$DIR/AppIcon.icon" --compile "$STAGE/Contents/Resources" --app-icon AppIcon --platform macosx --minimum-deployment-target 15.0 \
  --output-partial-info-plist "$BUILD/icon.plist" > "$BUILD/icon.log" 2>&1 || echo "未能编译图标资源，改用 AppIcon.icns" >&2
cp "$DIR/AppIcon.icns" "$DIR/LICENSE" "$DIR/NOTICE" "$DIR/THIRD-PARTY.md" "$DIR/core/LICENSES.txt" "$STAGE/Contents/Resources/"
cp -R "$DIR/phone" "$STAGE/Contents/Resources/"

# 自动更新只替换公开的安装包，自行构建的只提醒（见 UpdateInstaller.published）
if [[ "$MODE" == "--package" ]]; then plutil -insert SessionHelperPackage -bool true "$STAGE/Contents/Info.plist"; fi

# Apple Development 证书的名称含开发者邮箱，只用于安装到本机，不用于对外分发的安装包。
if [[ -z "$IDENTITY" && "$MODE" != "--package" ]]; then
  IDENTITY="$(security find-identity -v -p codesigning 2>/dev/null | awk '/Apple Development/ { print $2; exit }')"
fi
if [[ "$MODE" == "--package" && -n "$IDENTITY" ]]; then
  # 公证要求强化运行时与时间戳
  codesign --force --options runtime --timestamp --sign "$IDENTITY" "$STAGE"
else
  codesign --force --sign "${IDENTITY:--}" "$STAGE"
fi

if [[ "$MODE" == "--package" ]]; then
  if strings -a "$STAGE/Contents/MacOS/SessionHelper" | grep -F -m 3 -e "$HOME" -e "$DIR"; then
    echo "可执行文件中含有本机路径，已停止打包" >&2
    exit 1
  fi
  rm -f "$BUILD/SessionHelper.zip" "$BUILD/notary.zip"
  # 不写入 ._ 文件：以 unzip 解压时，它们会使签名失效
  pack() { ditto -c -k --norsrc --noextattr --keepParent "$STAGE" "$1"; }
  if [[ -n "$IDENTITY" ]]; then
    # 自动更新只接受源码中写明的团队，以其他证书签名的安装包会使已安装的应用不再更新
    TEAM="$(sed -n 's/.*static let publisher = "\(.*\)"$/\1/p' "$DIR/Sources/Update/UpdateInstaller.swift")"
    codesign --verify --strict -R="anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] and certificate leaf[field.1.2.840.113635.100.6.1.13] and certificate leaf[subject.OU] = \"$TEAM\"" "$STAGE"
    pack "$BUILD/notary.zip"
    # 是否通过以写出的状态为准，不看退出码
    xcrun notarytool submit "$BUILD/notary.zip" $NOTARY --wait --timeout 30m --output-format plist > "$BUILD/notary.plist" || true
    rm -f "$BUILD/notary.zip"
    if [[ "$(plutil -extract status raw "$BUILD/notary.plist" 2>/dev/null)" != Accepted ]]; then
      echo "未通过公证，已停止打包" >&2
      cat "$BUILD/notary.plist" >&2
      if id="$(plutil -extract id raw "$BUILD/notary.plist" 2>/dev/null)"; then xcrun notarytool log "$id" $NOTARY >&2; fi
      exit 1
    fi
    # 票据随应用一起分发，没有网络时也能通过系统的核对
    xcrun stapler staple -q "$STAGE"
    xcrun stapler validate -q "$STAGE"
    spctl --assess --type execute "$STAGE"
  fi
  pack "$BUILD/SessionHelper.zip"
  echo "已打包 $BUILD/SessionHelper.zip"
  exit 0
fi

# 等旧进程退出后再替换
if pkill -x SessionHelper; then
  for _ in {1..50}; do pgrep -xq SessionHelper || break; sleep 0.1; done
fi
rm -rf "$APP"
ditto "$STAGE" "$APP"
if [[ "$(plutil -extract CFBundleIdentifier raw "$FORMER/Contents/Info.plist" 2>/dev/null)" == com.amia.sessionhelper ]]; then rm -rf "$FORMER"; fi
# 不把当前终端的环境变量带给应用，也不抢占前台
# 旧进程刚退出时系统可能尚未登记，打开会失败，因此重试数次
for _ in {1..10}; do
  if /usr/bin/env -i HOME="$HOME" USER="$USER" LOGNAME="$USER" PATH=/usr/bin:/bin:/usr/sbin:/sbin /usr/bin/open -g "$APP" 2>/dev/null; then
    echo "已安装并打开 $APP"
    exit 0
  fi
  sleep 0.5
done
echo "已安装 $APP，但未能打开，请手动打开" >&2
exit 1
