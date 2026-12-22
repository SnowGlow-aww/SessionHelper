import AppKit

// 绘制应用图标：一个会话分出三个代理。用法：make-icon <输出.png>

let side: CGFloat = 1024
let image = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(side), pixelsHigh: Int(side), bitsPerSample: 8, samplesPerPixel: 4,
                             hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)

let plate = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 185, yRadius: 185)
NSGradient(starting: NSColor(srgbRed: 0.20, green: 0.22, blue: 0.26, alpha: 1), ending: NSColor(srgbRed: 0.10, green: 0.11, blue: 0.13, alpha: 1))!
    .draw(in: plate, angle: -90)

let origin = NSPoint(x: 318, y: 512)
let ends: [(NSPoint, NSColor)] = [
    (NSPoint(x: 706, y: 712), NSColor(srgbRed: 0.35, green: 0.80, blue: 0.47, alpha: 1)),
    (NSPoint(x: 706, y: 512), NSColor(srgbRed: 0.36, green: 0.63, blue: 0.98, alpha: 1)),
    (NSPoint(x: 706, y: 312), NSColor(srgbRed: 0.98, green: 0.66, blue: 0.30, alpha: 1)),
]
for (end, _) in ends {
    let line = NSBezierPath()
    line.move(to: origin)
    line.curve(to: end, controlPoint1: NSPoint(x: 520, y: origin.y), controlPoint2: NSPoint(x: 500, y: end.y))
    line.lineWidth = 30
    NSColor(srgbRed: 0.55, green: 0.57, blue: 0.61, alpha: 1).setStroke()
    line.stroke()
}
func dot(_ center: NSPoint, _ radius: CGFloat, _ color: NSColor) {
    color.setFill()
    NSBezierPath(ovalIn: NSRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2)).fill()
}
dot(origin, 84, .white)
for (end, color) in ends { dot(end, 58, color) }

NSGraphicsContext.restoreGraphicsState()
try! image.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
