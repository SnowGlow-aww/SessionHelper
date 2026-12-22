#!/bin/sh
# 由此目录的 TypeScript 生成 ../glass.js（单个文件，已压缩）。平时不必运行：成品已随仓库保存。
#   ROLLDOWN=/path/to/rolldown ./build.sh        省略则经 npx 取用固定版本
#   TSC=/path/to/tsc                             给出时先作类型检查
set -e
cd "$(dirname "$0")"
OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT
if [ -n "$TSC" ]; then
  "$TSC" --noEmit --strict --target es2022 --module esnext --moduleResolution bundler --lib es2023,dom,dom.iterable index.ts
fi
${ROLLDOWN:-npx --yes rolldown@1.2.15} index.ts --file "$OUT/glass.js" --format iife --platform browser --minify --transform.target safari17
{ cat banner.txt; cat "$OUT/glass.js"; } > ../glass.js
wc -c ../glass.js
gzip -c ../glass.js | wc -c
