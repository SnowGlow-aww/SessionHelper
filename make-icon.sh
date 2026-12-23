#!/bin/zsh
# 由 AppIcon.icon（Icon Composer 的格式，可用它打开编辑）生成各处的图标：
#   AppIcon.icns                    macOS；较新的系统另由 build.sh 编译 AppIcon.icon，随明暗与着色变化
#   phone/apple-touch-icon.png 等   手机主屏幕：铺满且不透明，圆角由手机系统裁切
#   desktop/src-tauri/icons/        Windows 与 Linux：去掉四周的留白。需要 desktop/node_modules
#   site/images/icon.png            介绍页
# 需要 Xcode 26 及以上。
set -e
cd "${0:A:h}"
TOOL="$(xcode-select -p)/../Applications/Icon Composer.app/Contents/Executables/ictool"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
render() { "$TOOL" AppIcon.icon --export-image --output-file "$2" --platform "$1" --rendition Default --width $3 --height $3 --scale $4 > /dev/null }

# 渲染的结果铺满画布，没有留白
for size in 16 32 64 128 256 512 1024; do render macOS "$WORK/mac-$size.png" $size 1; done
render iOS "$WORK/phone.png" 1024 1
cat > "$WORK/compose.swift" <<'SWIFT'
import AppKit
/// 在 size 见方的画布上作画；opaque 为不带透明通道
func save(_ path: String, _ size: Int, opaque: Bool, _ draw: (CGRect) -> Void) {
    let info = opaque ? CGImageAlphaInfo.noneSkipLast : .premultipliedLast
    let context = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: info.rawValue)!
    context.interpolationQuality = .high
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
    draw(CGRect(x: 0, y: 0, width: size, height: size))
    try! NSBitmapImageRep(cgImage: context.makeImage()!).representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
}
let work = CommandLine.arguments[1]
func image(_ path: String) -> NSImage { NSImage(contentsOfFile: path)! }
let wall = image("AppIcon.icon/Assets/wall.svg"), phone = image(work + "/phone.png"), mac = image(work + "/mac-1024.png")
// 略微放大，使玻璃的边缘落在裁切线之外
for (path, size) in [("phone/apple-touch-icon.png", 180), ("phone/icon-512.png", 512)] {
    save(path, size, opaque: true) { wall.draw(in: $0); phone.draw(in: $0.insetBy(dx: -$0.width * 0.045, dy: -$0.width * 0.045)) }
}
save(work + "/desktop.png", 1024, opaque: false) { mac.draw(in: $0.insetBy(dx: 20, dy: 20)) }
save("site/images/icon.png", 512, opaque: false) { mac.draw(in: $0) }
// macOS 的图标四周按规范各留白 100/1024；小尺寸取大小最接近的渲染，不由大图缩小
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let side = size * scale, inner = CGFloat(side) * 824 / 1024, nearest = [16, 32, 64, 128, 256, 512, 1024].first { CGFloat($0) >= inner }!
        save(work + "/AppIcon.iconset/icon_\(size)x\(size)\(scale == 2 ? "@2x" : "").png", side, opaque: false) { image(work + "/mac-\(nearest).png").draw(in: $0.insetBy(dx: ($0.width - inner) / 2, dy: ($0.width - inner) / 2)) }
    }
}
SWIFT
swiftc -O -o "$WORK/compose" "$WORK/compose.swift"
mkdir "$WORK/AppIcon.iconset"
"$WORK/compose" "$WORK"
iconutil -c icns -o AppIcon.icns "$WORK/AppIcon.iconset"

if [[ -d desktop/node_modules ]]; then
  (cd desktop && npx tauri icon "$WORK/desktop.png" -o "$WORK/desktop" > /dev/null 2>&1)
  for name in 32x32.png 128x128.png 128x128@2x.png icon.png icon.ico; do cp "$WORK/desktop/$name" desktop/src-tauri/icons/; done
fi
echo "已生成各处的图标"
