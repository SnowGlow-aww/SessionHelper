#!/bin/zsh
# 编译 Sessions Helper。
#   ./build.sh            编译、签名，安装到 /Applications 并打开
#   ./build.sh --package  打包出 SessionHelper.zip，不安装；临时签名，不含开发者信息
#   ./build.sh --test     运行测试
#
# 需要 Xcode 与 Rust（https://rustup.rs）。
#
# 环境变量：
#   SESSIONHELPER_BUILD_DIR      编译产物目录，默认是仓库里的 .build
#   SESSIONHELPER_SIGN_IDENTITY  签名身份。安装到本机时默认使用钥匙串里第一张 Apple Development 证书，没有则临时签名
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
  # 各组互不相关，同时运行；任一失败即为失败
  "$BUILD/tests-usage" > "$BUILD/tests-usage.log" 2>&1 & usage=$!
  "$BUILD/tests" --processes > "$BUILD/tests-processes.log" 2>&1 & processes=$!
  failed=0
  "$BUILD/tests" || failed=1
  wait $processes || failed=1
  wait $usage || failed=1
  cat "$BUILD/tests-processes.log" "$BUILD/tests-usage.log"
  exit $failed
fi

# 图标已提交在仓库里；删掉 AppIcon.icns 再运行会重新生成
if [[ ! -f "$DIR/AppIcon.icns" ]]; then
  swiftc $FLAGS -o "$BUILD/make-icon" "$DIR/make-icon.swift"
  "$BUILD/make-icon" "$BUILD/icon-1024.png"
  iconset="$BUILD/AppIcon.iconset"
  rm -rf "$iconset" && mkdir "$iconset"
  for s in 16 32 128 256 512; do
    sips -z $s $s "$BUILD/icon-1024.png" --out "$iconset/icon_${s}x${s}.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) "$BUILD/icon-1024.png" --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null
  done
  iconutil -c icns -o "$DIR/AppIcon.icns" "$iconset"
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
cp "$DIR/AppIcon.icns" "$DIR/LICENSE" "$DIR/NOTICE" "$DIR/THIRD-PARTY.md" "$DIR/core/LICENSES.txt" "$STAGE/Contents/Resources/"
cp -R "$DIR/phone" "$STAGE/Contents/Resources/"

# 自动更新只替换公开的安装包，自行构建的只提醒（见 UpdateInstaller.published）
if [[ "$MODE" == "--package" ]]; then plutil -insert SessionHelperPackage -bool true "$STAGE/Contents/Info.plist"; fi

IDENTITY="${SESSIONHELPER_SIGN_IDENTITY:-}"
# Apple Development 证书的名称含开发者邮箱，只用于安装到本机，不用于对外分发的安装包。
if [[ -z "$IDENTITY" && "$MODE" != "--package" ]]; then
  IDENTITY="$(security find-identity -v -p codesigning 2>/dev/null | awk '/Apple Development/ { print $2; exit }')"
fi
codesign --force --sign "${IDENTITY:--}" "$STAGE"

if [[ "$MODE" == "--package" ]]; then
  if strings -a "$STAGE/Contents/MacOS/SessionHelper" | grep -F -m 3 -e "$HOME" -e "$DIR"; then
    echo "可执行文件中含有本机路径，已停止打包" >&2
    exit 1
  fi
  rm -f "$BUILD/SessionHelper.zip"
  # 不写入 ._ 文件：以 unzip 解压时，它们会使签名失效
  ditto -c -k --norsrc --noextattr --keepParent "$STAGE" "$BUILD/SessionHelper.zip"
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
