import AppKit
@testable import SessionHelper

// 工具图标与菜单栏图标：裁切、选择与回退。图片均在此绘制，不显示窗口。

/// 以左上角为原点绘制的位图。
private func bitmap(_ width: Int, _ height: Int, _ fills: [(NSColor, CGRect)]) -> NSImage {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    defer { NSGraphicsContext.restoreGraphicsState() }
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    for (color, rect) in fills {
        color.setFill()
        CGRect(x: rect.minX, y: CGFloat(height) - rect.maxY, width: rect.width, height: rect.height).fill(using: .copy)
    }
    let image = NSImage(size: NSSize(width: width, height: height))
    image.addRepresentation(rep)
    return image
}

private struct Seen {
    let rep: NSBitmapImageRep
    init?(_ picture: ToolIcons.Picture?) {
        guard let picture, let rep = NSBitmapImageRep(data: picture.png) else { return nil }
        self.rep = rep
    }
    var size: [Int] { [rep.pixelsWide, rep.pixelsHigh] }
    /// 左上角为原点
    func color(_ x: Int, _ y: Int) -> (red: CGFloat, blue: CGFloat, alpha: CGFloat) { rep.colorAt(x: x, y: y).map { ($0.redComponent, $0.blueComponent, $0.alphaComponent) } ?? (0, 0, 0) }
    /// 不透明部分的范围：左、上、右、下
    var bounds: [Int] {
        var (left, top, right, bottom) = (rep.pixelsWide, rep.pixelsHigh, -1, -1)
        for y in 0..<rep.pixelsHigh { for x in 0..<rep.pixelsWide where color(x, y).alpha > 0.5 { left = min(left, x); right = max(right, x); top = min(top, y); bottom = max(bottom, y) } }
        return [left, top, right, bottom]
    }
}

private func near(_ found: [Int]?, _ expected: [Int], _ slack: Int = 1) -> Bool { found.map { $0.count == expected.count && zip($0, expected).allSatisfy { abs($0 - $1) <= slack } } ?? false }

@MainActor func testIcons() {
    testTrimming()
    testIconChoices()
    testIconSettings()
    testMenuBarSymbols()
}

private func testTrimming() {
    func trim(_ image: NSImage) -> Seen? { Seen(ToolIcons.trimmed(image)) }
    let whole = trim(bitmap(100, 100, [(.red, CGRect(x: 0, y: 0, width: 100, height: 100))]))
    check(whole?.size == [160, 160] && whole?.bounds == [0, 0, 159, 159], "没有空白的图片缩至 160 像素见方")
    let inset = trim(bitmap(200, 200, [(.red, CGRect(x: 20, y: 90, width: 60, height: 30)), (.blue, CGRect(x: 20, y: 120, width: 60, height: 30))]))
    check(near(inset?.bounds, [0, 0, 159, 159]), "四周的透明边已裁去，内容偏在一侧时亦然：\(inset?.bounds ?? [])")
    check(inset.map { $0.color(80, 20).red > 0.8 && $0.color(80, 140).blue > 0.8 && $0.color(80, 20).blue < 0.3 } == true, "裁切后上下不颠倒")
    let sides = trim(bitmap(200, 200, [(.red, CGRect(x: 100, y: 10, width: 40, height: 80)), (.blue, CGRect(x: 140, y: 10, width: 40, height: 80))]))
    check(sides.map { $0.color(20, 80).red > 0.8 && $0.color(140, 80).blue > 0.8 } == true, "裁切后左右不颠倒")
    let halo = trim(bitmap(200, 200, [(NSColor(white: 0, alpha: 0.2), CGRect(x: 10, y: 10, width: 180, height: 180)), (.red, CGRect(x: 50, y: 50, width: 100, height: 100))]))
    check(near(halo?.bounds, [0, 0, 159, 159]), "淡影不计入图标的大小：\(halo?.bounds ?? [])")
    let wide = trim(bitmap(300, 100, [(.red, CGRect(x: 0, y: 0, width: 300, height: 100))])), tall = trim(bitmap(50, 100, [(.red, CGRect(x: 0, y: 0, width: 50, height: 100))]))
    check(wide?.size == [160, 160] && near(wide?.bounds, [0, 53, 159, 106]) && tall?.size == [160, 160] && near(tall?.bounds, [40, 0, 119, 159]), "非正方形的图片居中而不拉伸：\(wide?.bounds ?? []) \(tall?.bounds ?? [])")
    let margin = trim(bitmap(400, 100, [(.red, CGRect(x: 300, y: 20, width: 60, height: 60))]))
    check(near(margin?.bounds, [0, 0, 159, 159]), "非正方形且有透明边：\(margin?.bounds ?? [])")
    check(ToolIcons.trimmed(bitmap(64, 64, [])) == nil && ToolIcons.trimmed(bitmap(1, 1, [])) == nil && ToolIcons.trimmed(NSImage()) == nil, "全透明与空的图片不采用")
    let tiny = trim(bitmap(1, 1, [(.red, CGRect(x: 0, y: 0, width: 1, height: 1))])), few = trim(bitmap(2, 3, [(.red, CGRect(x: 0, y: 0, width: 2, height: 3))]))
    check(tiny?.size == [160, 160] && near(tiny?.bounds, [0, 0, 159, 159]) && few?.size == [160, 160] && near(few?.bounds, [27, 0, 132, 159], 2), "极小的图片：\(tiny?.bounds ?? []) \(few?.bounds ?? [])")
    let dot = trim(bitmap(256, 256, [(.red, CGRect(x: 200, y: 7, width: 1, height: 1))]))
    check(dot?.size == [160, 160], "只有一个像素不透明的图片")
    let faint = trim(bitmap(64, 64, [(NSColor(white: 0, alpha: 0.4), CGRect(x: 8, y: 40, width: 16, height: 16))]))
    check(faint.map { seen in [(80, 80), (3, 3), (156, 156)].allSatisfy { abs(seen.color($0.0, $0.1).alpha - 0.4) < 0.05 } } == true, "整体半透明的图片同样采用")
    _ = ToolIcons.trimmed(bitmap(3000, 1, [(.red, CGRect(x: 0, y: 0, width: 3000, height: 1))]))
    check(ToolIcons.trimmed(bitmap(64, 64, [(NSColor(white: 0, alpha: 0.02), CGRect(x: 8, y: 8, width: 40, height: 40))])) == nil, "几乎看不见的图片不采用")
}

@MainActor private func testIconChoices() {
    func encoded(_ color: NSColor) -> String { ToolIcons.trimmed(bitmap(20, 20, [(color, CGRect(x: 0, y: 0, width: 20, height: 20))]))!.png.base64EncodedString() }
    let red = encoded(.red), blue = encoded(.blue)
    check(ToolIcons.picture("claude", ["claude": ToolIcons.builtIn]) == nil && ToolIcons.image("claude") != nil, "选择内置图标")
    let first = ToolIcons.picture("claude", ["claude": red]), again = ToolIcons.picture("claude", ["claude": red]), changed = ToolIcons.picture("claude", ["claude": blue])
    check(first != nil && first?.mark == again?.mark && first?.image === again?.image && changed != nil && changed?.mark != first?.mark, "自选图片只解码一次，更换后随之改变")
    check(ToolIcons.picture("claude-desktop", ["claude": red])?.mark == first?.mark && ToolIcons.picture("antigravity", ["agy": red]) != nil && ToolIcons.picture("codex", ["claude": red, "codex": ToolIcons.builtIn]) == nil, "以图标名称对应各应用标识")
    let broken = ["不是 base64 @@", "", "AAAA", red.dropLast(9).description, String(red.prefix(60)) + "===="]
    check(broken.prefix(3).allSatisfy { ToolIcons.picture("claude", ["claude": $0]) == nil }, "损坏的图片回退到内置图标")
    for text in broken { _ = ToolIcons.picture("codex", ["codex": text]) }
    check(ToolIcons.picture("claude", ["claude": red]) != nil, "损坏后重新选择即恢复")
    // 是否安装因机而异，以系统的登记为准
    for (key, bundle) in ToolIcons.desktop {
        let installed = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle) != nil
        check((ToolIcons.picture(key, [:]) != nil) == installed && ToolIcons.hasDesktopApp(key) == installed && ToolIcons.image(key) != nil, "\(key)：\(installed ? "取自桌面应用" : "未安装桌面应用，用内置图标")")
    }
    check(ToolIcons.picture("opencode", [:]) == nil && !ToolIcons.hasDesktopApp("opencode") && ToolIcons.image("opencode")?.isTemplate == true, "没有桌面应用的工具用内置图标")
    check(ToolIcons.picture("unknown", [:]) == nil && ToolIcons.image("unknown") == nil, "未知的应用没有图标")
}

private func testIconSettings() {
    func merge(_ text: String) -> AppSettings? { AppSettings.merge(Data(text.utf8)) }
    var chosen = AppSettings(); chosen.appearance.icons = ["claude": "builtin", "codex": "AAAA"]; chosen.menuBar.symbols = ["cpu": "flame"]
    check(AppSettings.merge(try! JSONEncoder().encode(chosen)) == chosen, "图标的选择导出后可原样导入")
    let mixed = merge("{\"appearance\":{\"icons\":{\"claude\":\"builtin\",\"codex\":5,\"agy\":null,\"zcode\":[\"x\"]},\"mode\":\"dark\",\"tint\":30},\"menuBar\":{\"symbols\":{\"cpu\":\"flame\",\"memory\":true,\"gpu\":{}},\"style\":\"valueOnly\"}}")
    check(mixed?.appearance.icons == ["claude": "builtin"] && mixed?.menuBar.symbols == ["cpu": "flame"], "图标中无法识别的略去，其余的保留：\(mixed?.appearance.icons.keys.sorted() ?? []) \(mixed?.menuBar.symbols.keys.sorted() ?? [])")
    check(mixed?.appearance.mode == .dark && mixed?.appearance.tint == 30 && mixed?.menuBar.style == .valueOnly, "图标中无法识别的类型不影响其他项")
    let wrong = merge("{\"appearance\":{\"icons\":[1],\"mode\":\"light\"},\"menuBar\":{\"symbols\":\"cpu\",\"hideZero\":false},\"panel\":{\"width\":600}}")
    check(wrong?.appearance.icons == [:] && wrong?.menuBar.symbols == [:] && wrong?.appearance.mode == .light && wrong?.menuBar.hideZero == false && wrong?.panel.width == 600, "整项类型不符时采用默认值")
}

private func testMenuBarSymbols() {
    var options = AppSettings.MenuBar()
    check(AppSettings.MenuItem.allCases.allSatisfy { MenuBarImage.symbol(of: $0, options) == $0.symbol && ($0.symbol.isEmpty || MenuBarImage.exists($0.symbol)) }, "默认的菜单栏图标均存在")
    options.symbols = ["cpu": "flame", "memory": "no.such.symbol", "gpu": "", "todayCost": "no.such.symbol", "todayTokens": "图标", "unknown": "flame"]
    check([.cpu, .memory, .gpu, .todayCost, .todayTokens, .agents].map { MenuBarImage.symbol(of: $0, options) } == ["flame", "memorychip", "cube", "", "sum", "arrow.triangle.branch"], "图标名称不存在时回退到默认")
    let image = MenuBarImage.draw([.init(symbol: MenuBarImage.symbol(of: .memory, options), text: "1"), .init(symbol: "", text: "2")], style: .iconAndValue)
    check(image.isTemplate && image.size.width > 20 && image.size.height == 18, "绘制菜单栏图标")
}
