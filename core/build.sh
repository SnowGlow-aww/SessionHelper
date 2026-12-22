#!/bin/zsh
# 编译用量统计核心库，得到供 swiftc 链接的 libusage_core.a。
#   ./build.sh <输出目录> [<目标三元组>]
# 目标默认为本机架构；例：./build.sh out x86_64-apple-darwin（须先 rustup target add）。
#
# 环境变量 CARGO_TARGET_DIR 指定中间产物目录，默认是 <输出目录>/target。
set -e
DIR="${0:A:h}"
if [[ -z "${1:-}" ]]; then
  echo "用法：$0 <输出目录> [<目标三元组>]" >&2
  exit 1
fi
mkdir -p "$1"
OUT="${1:A}"
TARGET="${2:-$(rustc -vV | sed -n 's/^host: //p')}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$OUT/target}"
# 与应用的最低系统版本一致，否则 C 依赖会按当前系统版本编译，链接时出现警告
export MACOSX_DEPLOYMENT_TARGET=15.0
# panic 信息含依赖库源码的路径，其中有当前用户的主目录；改写为与机器无关的名称
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=crates"
if [[ ! -d "$(rustc --print sysroot)/lib/rustlib/$TARGET" ]]; then
  echo "缺少目标 $TARGET，请先运行：rustup target add $TARGET" >&2
  exit 1
fi
cd "$DIR" # 读取 .cargo/config.toml 里的编译选项
cargo rustc --release --locked --lib --crate-type staticlib --target "$TARGET"
cp "$CARGO_TARGET_DIR/$TARGET/release/libusage_core.a" "$OUT/libusage_core.a"
echo "已生成 $OUT/libusage_core.a（$TARGET）"
