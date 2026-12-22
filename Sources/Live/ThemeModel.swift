import Foundation

/// 一种外观（浅色或深色）下的全部颜色，均为 #rrggbb 或 #rrggbbaa。
struct Palette: Codable, Equatable {
    /// 底色：面板与窗口的背景
    var ground: String
    /// 内容底色：列表、表格与卡片
    var surface: String
    var text: String
    var secondary: String
    var tertiary: String
    var line: String
    /// 分段条、输入框一类的凹槽
    var track: String
    /// 选中项的底色
    var selection: String
    /// 图表、进度条与开关
    var accent: String
    /// 用作文字与图标的强调色
    var accentText: String
    var running: String
    var background: String
    var waiting: String
    var idle: String

    enum Slot: String, CaseIterable, Identifiable {
        case ground, surface, text, secondary, tertiary, line, track, selection, accent, accentText, running, background, waiting, idle
        var id: String { rawValue }

        var title: String {
            switch self {
            case .ground: return L("底色")
            case .surface: return L("内容底色")
            case .text: return L("主要文字")
            case .secondary: return L("次要文字")
            case .tertiary: return L("辅助文字")
            case .line: return L("分隔线")
            case .track: return L("控件凹槽")
            case .selection: return L("选中底色")
            case .accent: return L("图表与进度")
            case .accentText: return L("强调文字")
            case .running: return L("运行中")
            case .background: return L("后台运行")
            case .waiting: return L("等待与预警")
            case .idle: return L("空闲")
            }
        }

        var path: WritableKeyPath<Palette, String> {
            switch self {
            case .ground: return \.ground
            case .surface: return \.surface
            case .text: return \.text
            case .secondary: return \.secondary
            case .tertiary: return \.tertiary
            case .line: return \.line
            case .track: return \.track
            case .selection: return \.selection
            case .accent: return \.accent
            case .accentText: return \.accentText
            case .running: return \.running
            case .background: return \.background
            case .waiting: return \.waiting
            case .idle: return \.idle
            }
        }
    }

    /// 区分模型的一组颜色：首个为强调色，其余取固定色相，明暗与强调色相当；与强调色相近的色相略去，以免混淆。
    func series(dark: Bool) -> [String] {
        guard let base = OKLCH(hex: accent) else { return [accent] }
        let light = min(max(base.l, dark ? 0.70 : 0.58), dark ? 0.82 : 0.72)
        // 紫、青、琥珀、灰蓝、珊瑚、草绿、桃红；灰蓝彩度低，与各色都能区分。与强调色相近的略去，至多两种，仍有六色可用
        let hues: [(h: Double, c: Double)] = [(290, 0.12), (178, 0.09), (75, 0.11), (250, 0.035), (28, 0.12), (130, 0.10), (330, 0.12)]
        func distance(_ h: Double) -> Double {
            let d = abs(h * .pi / 180 - base.h).truncatingRemainder(dividingBy: 2 * .pi)
            return min(d, 2 * .pi - d)
        }
        let rest = hues.filter { base.c < 0.03 || $0.c < 0.05 || distance($0.h) >= 0.6 }
        return [accent] + rest.map { OKLCH(l: light, c: $0.c, h: $0.h * .pi / 180).hex }
    }

    /// 换用另一种强调色：图表、选中底色与强调文字随之推算，深浅按当前底色取得足够的对比度。
    func accented(_ color: String, dark: Bool) -> Palette {
        guard let base = OKLCH(hex: color), let backdrop = Colors.rgb(ground), let sheet = Colors.rgb(surface) else { return self }
        var copy = self
        if dark {
            copy.accent = OKLCH(l: max(base.l, 0.74), c: base.c * 1.1, h: base.h).hex
            copy.selection = OKLCH(l: 0.40, c: min(base.c * 0.7, 0.09), h: base.h).hex
        } else {
            copy.accent = OKLCH(l: min(base.l, 0.72), c: base.l > 0.72 ? base.c * 1.35 : base.c, h: base.h).hex
            copy.selection = OKLCH(l: 0.93, c: min(base.c * 0.55, 0.055), h: base.h).hex
        }
        var ink = OKLCH(l: dark ? 0.72 : 0.62, c: base.c < 0.02 ? base.c : max(base.c * 1.5, 0.09), h: base.h)
        while ink.l > 0.1, ink.l < 0.98, min(Colors.contrast(ink.rgb, backdrop), Colors.contrast(ink.rgb, sheet)) < 4.6 { ink.l += dark ? 0.01 : -0.01 }
        copy.accentText = ink.hex
        return copy
    }
}

struct Theme: Codable, Equatable, Identifiable {
    var id: String
    var name: String
    var light: Palette
    var dark: Palette
    /// 控件与卡片的圆角
    var corner = 18

    static let standard = "cool"

    /// 显示的名称。内置主题的 name 会随主题保存，不翻译
    var title: String {
        switch id {
        case "cool": return L("冷灰")
        case "graphite": return L("石墨")
        case "paper": return L("暖纸")
        case "mint": return L("薄荷")
        case "contrast": return L("高对比")
        default: return name
        }
    }

    static let builtIn: [Theme] = [
        Theme(id: "cool", name: "冷灰", light: light, dark: night), // 不译
        Theme(id: "graphite", name: "石墨", // 不译
              light: tone(light, ground: "#eeeeee", surface: "#ffffff", text: "#1b1b1b", secondary: "#4e4e4e", tertiary: "#636363", tint: "#1b1b1b").accented("#6b6b70", dark: false),
              dark: tone(night, ground: "#161616", surface: "#242424", text: "#f0f0f0", secondary: "#b6b6b6", tertiary: "#979797", tint: "#ffffff").accented("#a9a9ae", dark: true)),
        Theme(id: "paper", name: "暖纸", // 不译
              light: tone(light, ground: "#f1ece3", surface: "#fdfaf4", text: "#2a231a", secondary: "#574c3e", tertiary: "#6e6252", tint: "#4a3413").accented("#c9824a", dark: false),
              dark: tone(night, ground: "#1a1612", surface: "#28221c", text: "#f4ede3", secondary: "#c4b8a7", tertiary: "#a39785", tint: "#ffe9c9").accented("#d99a63", dark: true)),
        Theme(id: "mint", name: "薄荷", // 不译
              light: tone(light, ground: "#e9f1ee", surface: "#ffffff", text: "#12201c", secondary: "#3c4f49", tertiary: "#546760", tint: "#103a2e").accented("#33ccbb", dark: false),
              dark: tone(night, ground: "#0f1715", surface: "#1b2623", text: "#e9f5f1", secondary: "#aac1ba", tertiary: "#8aa39b", tint: "#c9fff0").accented("#4fd0bf", dark: true)),
        Theme(id: "contrast", name: "高对比", // 不译
              light: tone(light, ground: "#ffffff", surface: "#ffffff", text: "#000000", secondary: "#262626", tertiary: "#404040", tint: "#000000").accented("#7a2f66", dark: false),
              dark: tone(night, ground: "#000000", surface: "#0d0d0d", text: "#ffffff", secondary: "#e0e0e0", tertiary: "#c4c4c4", tint: "#ffffff").accented("#f0a9d6", dark: true)),
    ]

    private static let light = Palette(ground: "#edf0f4", surface: "#ffffff", text: "#14181f", secondary: "#414954", tertiary: "#59626e", line: "#1b2a4224", track: "#1b2a4214",
                                       selection: "#fde2f3", accent: "#ce8cb9", accentText: "#a04e89", running: "#19b981", background: "#8f7fd0", waiting: "#b04400", idle: "#9aa3af")
    private static let night = Palette(ground: "#141119", surface: "#26202d", text: "#f1edf7", secondary: "#b9b1c7", tertiary: "#9d95ad", line: "#e2d6ff1f", track: "#e2d6ff17",
                                       selection: "#533b4b", accent: "#d69cc3", accentText: "#e3abd1", running: "#2cc08c", background: "#a99be6", waiting: "#ffab4a", idle: "#7b7389")

    private static func tone(_ base: Palette, ground: String, surface: String, text: String, secondary: String, tertiary: String, tint: String) -> Palette {
        var p = base
        (p.ground, p.surface, p.text, p.secondary, p.tertiary) = (ground, surface, text, secondary, tertiary)
        (p.line, p.track) = (tint + "24", tint + "14")
        return p
    }
}

/// 颜色换算与对比度。
enum Colors {
    typealias RGB = (r: Double, g: Double, b: Double)

    /// 解析 #rgb、#rrggbb、#rrggbbaa，返回 0–1 的分量。
    static func components(_ hex: String) -> (r: Double, g: Double, b: Double, a: Double)? {
        var text = hex.trimmingCharacters(in: .whitespaces)
        if text.hasPrefix("#") { text.removeFirst() }
        if text.count == 3 { text = text.map { "\($0)\($0)" }.joined() }
        guard [6, 8].contains(text.count), text.allSatisfy(\.isHexDigit), let value = UInt64(text, radix: 16) else { return nil }
        let v = text.count == 6 ? value << 8 | 0xff : value
        return (Double(v >> 24 & 0xff) / 255, Double(v >> 16 & 0xff) / 255, Double(v >> 8 & 0xff) / 255, Double(v & 0xff) / 255)
    }

    static func rgb(_ hex: String) -> RGB? { components(hex).map { ($0.r, $0.g, $0.b) } }

    static func hex(_ c: RGB, alpha: Double = 1) -> String {
        func byte(_ x: Double) -> Int { Int((min(max(x, 0), 1) * 255).rounded()) }
        let text = String(format: "#%02x%02x%02x", byte(c.r), byte(c.g), byte(c.b))
        return alpha >= 0.999 ? text : text + String(format: "%02x", byte(alpha))
    }

    static func linear(_ c: Double) -> Double { c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
    static func encoded(_ c: Double) -> Double { c <= 0.0031308 ? 12.92 * c : 1.055 * pow(c, 1 / 2.4) - 0.055 }

    static func contrast(_ a: RGB, _ b: RGB) -> Double {
        func luminance(_ c: RGB) -> Double { 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b) }
        let (x, y) = (luminance(a), luminance(b))
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }
}

/// OKLCH 色彩空间：调整明度与彩度时色相保持不变。
struct OKLCH: Equatable {
    var l: Double, c: Double, h: Double

    init(l: Double, c: Double, h: Double) { (self.l, self.c, self.h) = (l, c, h) }

    init?(hex: String) {
        guard let rgb = Colors.rgb(hex) else { return nil }
        let (r, g, b) = (Colors.linear(rgb.r), Colors.linear(rgb.g), Colors.linear(rgb.b))
        let x = cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
        let y = cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
        let z = cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
        let a = 1.9779984951 * x - 2.4285922050 * y + 0.4505937099 * z
        let bb = 0.0259040371 * x + 0.7827717662 * y - 0.8086757660 * z
        self.init(l: 0.2104542553 * x + 0.7936177850 * y - 0.0040720468 * z, c: hypot(a, bb), h: atan2(bb, a))
    }

    /// 超出 sRGB 范围时逐步降低彩度。
    var rgb: Colors.RGB {
        var chroma = c
        while true {
            let a = chroma * cos(h), b = chroma * sin(h)
            let x = pow(l + 0.3963377774 * a + 0.2158037573 * b, 3), y = pow(l - 0.1055613458 * a - 0.0638541728 * b, 3), z = pow(l - 0.0894841775 * a - 1.2914855480 * b, 3)
            let r = 4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z
            let g = -1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z
            let u = -0.0041960863 * x - 0.7034186147 * y + 1.7076147010 * z
            if chroma < 0.002 || [r, g, u].allSatisfy({ $0 >= -0.0001 && $0 <= 1.0001 }) {
                return (Colors.encoded(min(max(r, 0), 1)), Colors.encoded(min(max(g, 0), 1)), Colors.encoded(min(max(u, 0), 1)))
            }
            chroma *= 0.97
        }
    }

    var hex: String { Colors.hex(rgb) }
}
