#!/usr/bin/env bash
# Linux 的截图与启动检查，在 CI 中运行：dbus-run-session -- xvfb-run … bash desktop/scripts/shots.sh <文件夹>
#
# 截图：以演示数据依次拍下 scenes.json 中的各场景。
# 启动检查：.deb 安装后与 .AppImage 各启动一次，不带参数；二十秒后须仍在运行，再以 --quit 退出。会安装与卸载系统的软件包，因此只应在用后即弃的机器上运行。
set -euo pipefail
out=$(mkdir -p "${1:?用法：shots.sh <文件夹>}" && cd "$1" && pwd)
cd "$(dirname "$0")/.."
bundle=src-tauri/target/release/bundle
failed=0

# 真实的数据文件夹不受影响，也不受先前内容的影响
home=$(mktemp -d)
# apt 以另一用户读取软件包
chmod 755 "$home"
trap 'rm -rf "$home"' EXIT
export XDG_DATA_HOME="$home/data" XDG_CONFIG_HOME="$home/config" XDG_CACHE_HOME="$home/cache"

echo "── 截图 ──"
timeout 900 src-tauri/target/release/sessions-helper --shot "$out" --scenes scripts/scenes.json || failed=1
expected=$(python3 -c 'import json; print(len(json.load(open("scripts/scenes.json"))))')
found=$(find "$out" -maxdepth 1 -name '*.png' -size +2k | wc -l)
echo "$found / $expected 张"
[[ $found -eq $expected ]] || failed=1

# start <名称> <命令…>
start() {
  local name=$1 log; shift
  log="$out/start-$name.log"
  echo "── 启动：$name ──"
  "$@" > "$log" 2>&1 &
  local pid=$!
  sleep 20
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "$name 已退出"; cat "$log"; failed=1; return
  fi
  # 标题栏由窗口管理器画出，这里没有；只供查看窗口是否出现
  import -window root "$out/start-$name.png" || true
  if ! timeout 40 "$@" --quit; then echo "$name 没有应答 --quit"; failed=1; fi
  for _ in {1..50}; do kill -0 "$pid" 2>/dev/null || break; sleep 0.2; done
  if kill -0 "$pid" 2>/dev/null; then echo "$name 没有退出"; kill -9 "$pid"; failed=1; fi
  wait "$pid" || { echo "$name 的退出码为 $?"; failed=1; }
  if grep -E "panicked|SIGSEGV" "$log"; then failed=1; fi
}

# 文件名中有空格，换一个名称再交给 apt
cp "$(find "$bundle/deb" -name '*.deb' | head -1)" "$home/package.deb"
sudo apt-get install -y --no-install-recommends "$home/package.deb"
start deb sessions-helper
sudo apt-get remove -y "$(dpkg-deb -f "$home/package.deb" Package)"
if command -v sessions-helper; then echo "卸载后仍有残留"; failed=1; fi

image=$(find "$bundle/appimage" -name '*.AppImage' | head -1)
chmod +x "$image"
export APPIMAGE_EXTRACT_AND_RUN=1
# 打包所用的工具也是 AppImage，解出的文件夹同名而没有删去，留着会被误用
rm -rf /tmp/appimage_extracted_*
start appimage "$PWD/$image"

exit $failed
