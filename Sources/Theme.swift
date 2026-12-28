import SwiftUI

/// 当前主题下可直接使用的颜色。
struct Tones: Equatable {
    var ground, surface, text, secondary, tertiary, line, track, selection, accent, accentText, running, background, waiting, idle: Color
    /// 浮起的选中块；控件的底色；极淡的描边
    var raised, fill, hairline: Color
    /// 卡片的圆角
    var corner: CGFloat
    /// 是否使用液态玻璃，以及玻璃之下底色的浓度
    var glass = false
    var tint = 1.0
    /// 工具图标的选择，见 AppSettings.Appearance.icons
    var icons: [String: String] = [:]

    // 圆角自外向内递减：内层约为外层的圆角减去其间的距离，弧线因此同心。同类部件的圆角一致。
    /// 主窗口中的卡片
    var card: RoundedRectangle { Self.rounded(corner) }
    /// 面板中的卡片：面板自身的圆角较小，且四周只留 12 点
    var panelCard: RoundedRectangle { Self.rounded(corner * 2 / 3) }
    /// 内容中的按钮、输入框、分段选择的槽、可点按的行
    var inner: RoundedRectangle { Self.rounded(corner * 0.45) }
    /// 槽中浮起的一块，四周留 2 点
    var thumb: RoundedRectangle { Self.rounded(max(0, corner * 0.45 - 2)) }
    /// 计数与短标签
    var tag: RoundedRectangle { Self.rounded(corner * 0.28) }
    /// 只用于浮在内容之上的玻璃控件：与系统的工具栏一致，为胶囊形
    var pill: RoundedRectangle { Self.rounded(corner >= 10 ? 999 : corner * 0.7) }

    private static func rounded(_ radius: CGFloat) -> RoundedRectangle { .init(cornerRadius: radius.rounded(), style: .continuous) }
    /// 区分模型的一组颜色
    var palette: [Color]

    /// 每种颜色都随系统外观在浅色与深色之间切换。
    init(_ theme: Theme) {
        func color(_ path: KeyPath<Palette, String>) -> Color {
            let light = NSColor(hex: theme.light[keyPath: path]), dark = NSColor(hex: theme.dark[keyPath: path])
            return Color(nsColor: NSColor(name: nil) { $0.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? dark : light })
        }
        ground = color(\.ground); surface = color(\.surface)
        text = color(\.text); secondary = color(\.secondary); tertiary = color(\.tertiary)
        line = color(\.line); track = color(\.track); selection = color(\.selection)
        accent = color(\.accent); accentText = color(\.accentText)
        running = color(\.running); background = color(\.background); waiting = color(\.waiting); idle = color(\.idle)
        corner = CGFloat(theme.corner)
        func pair(_ light: NSColor, _ dark: NSColor) -> Color { Color(nsColor: NSColor(name: nil) { $0.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? dark : light }) }
        let (day, night) = (theme.light, theme.dark)
        raised = pair(NSColor(hex: day.surface), NSColor(hex: night.text).withAlphaComponent(0.17))
        fill = pair(NSColor(hex: day.text).withAlphaComponent(0.06), NSColor(hex: night.text).withAlphaComponent(0.10))
        hairline = pair(NSColor(hex: day.text).withAlphaComponent(0.05), NSColor(hex: night.text).withAlphaComponent(0.08))
        let light = theme.light.series(dark: false), dark = theme.dark.series(dark: true)
        palette = zip(light, dark).map { pair in
            let (a, b) = (NSColor(hex: pair.0), NSColor(hex: pair.1))
            return Color(nsColor: NSColor(name: nil) { $0.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? b : a })
        }
    }

    static let standard = Tones(Theme.builtIn[0])
}

extension NSColor {
    convenience init(hex: String) {
        let c = Colors.components(hex) ?? (0.5, 0.5, 0.5, 1)
        self.init(srgbRed: c.r, green: c.g, blue: c.b, alpha: c.a)
    }

    var hexText: String {
        let c = usingColorSpace(.sRGB) ?? self
        return Colors.hex((Double(c.redComponent), Double(c.greenComponent), Double(c.blueComponent)), alpha: Double(c.alphaComponent))
    }
}

extension EnvironmentValues {
    /// 当前的字号。字号另存于 Layout，视图读取此值，字号改变时才会重新排版
    @Entry var textSizes = AppSettings.Fonts()
}

private struct TonesKey: EnvironmentKey { static let defaultValue = Tones.standard }

extension EnvironmentValues {
    var tones: Tones {
        get { self[TonesKey.self] }
        set { self[TonesKey.self] = newValue }
    }
}

/// 主题的次要文字色。不改写系统的 .secondary：系统控件的底色也取自它。
struct MutedStyle: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color { environment.tones.secondary }
}

/// 主题的辅助文字色。
struct FaintStyle: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color { environment.tones.tertiary }
}

/// 主题的控件凹槽色。
struct TrackStyle: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color { environment.tones.track }
}

extension ShapeStyle where Self == MutedStyle { static var muted: MutedStyle { MutedStyle() } }
extension ShapeStyle where Self == FaintStyle { static var faint: FaintStyle { FaintStyle() } }

/// 主题的分隔线。
struct Rule: View {
    var vertical = false
    @Environment(\.tones) private var tones

    var body: some View {
        Rectangle().fill(tones.line).frame(width: vertical ? 1 : nil, height: vertical ? nil : 1).accessibilityHidden(true)
    }
}

/// 设置页的正文：每节一个标题与一张卡片，行间以细线分隔，左为名称，右为控件。
/// 有标题的节，其脚注收进标题旁的问号；没有标题的，脚注直接写在卡片之下，用于必须让人看到的后果。
struct ThemedForm<Content: View>: View {
    @ViewBuilder var content: () -> Content
    @Environment(\.tones) private var tones

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                ForEach(sections: content()) { section in
                    VStack(alignment: .leading, spacing: 8) {
                        if !section.header.isEmpty {
                            HStack(spacing: 4) {
                                section.header.font(Layout.font(14, .semibold)).accessibilityAddTraits(.isHeader)
                                if !section.footer.isEmpty { HelpTip { section.footer } }
                            }
                        }
                        VStack(alignment: .leading, spacing: 0) {
                            ForEach(section.content) { row in
                                row.frame(maxWidth: .infinity, minHeight: Layout.size(26), alignment: .leading)
                                    .padding(.horizontal, 16).padding(.vertical, 8)
                                if row.id != section.content.last?.id { Rule().padding(.horizontal, 16) }
                            }
                        }
                        .card(tones)
                        if section.header.isEmpty, !section.footer.isEmpty { section.footer.foregroundStyle(.muted).padding(.horizontal, 16) }
                    }
                }
            }
            .padding(.horizontal, Layout.page).padding(.top, 8).padding(.bottom, 32)
            // 与页面的标题左对齐；再宽则名称与控件相距过远
            .frame(maxWidth: Layout.size(760), alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .labeledContentStyle(RowContentStyle())
        .toggleStyle(RowToggleStyle())
        .textFieldStyle(FieldStyle())
        .font(Layout.font(12))
    }
}

/// 输入框：与下拉框同样的浅色底。
struct FieldStyle: TextFieldStyle {
    func _body(configuration: TextField<Self._Label>) -> some View { Face(field: configuration) }

    private struct Face<Field: View>: View {
        var field: Field
        @Environment(\.tones) private var tones
        @Environment(\.isEnabled) private var enabled
        var body: some View {
            field.textFieldStyle(.plain).font(Layout.font(12)).padding(.horizontal, 12).frame(height: Layout.size(26)).background(tones.inner.fill(tones.fill)).opacity(enabled ? 1 : 0.45)
        }
    }
}

extension ContainerValues {
    /// 说明中须始终可见的部分，例如随设置变化的状态
    @Entry var staysVisible = false
}

/// 行标题：第一段为名称，其后各段为说明，收进问号；标明须始终可见的，写在名称之下。
struct RowTitle<Label: View>: View {
    var label: Label
    @Environment(\.isEnabled) private var enabled
    @Environment(\.textSizes) private var sizes

    var body: some View {
        let _ = sizes
        Group(subviews: label) { parts in
            let notes = parts.dropFirst()
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    if let first = parts.first { first }
                    if notes.contains(where: { !$0.containerValues.staysVisible }) {
                        HelpTip { VStack(alignment: .leading, spacing: 6) { ForEach(notes.filter { !$0.containerValues.staysVisible }) { $0 } } }
                    }
                }
                ForEach(notes.filter(\.containerValues.staysVisible)) { $0.font(Layout.font(11)).foregroundStyle(.muted) }
            }
        }
        .opacity(enabled ? 1 : 0.45)
    }
}

private struct RowContentStyle: LabeledContentStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 12) {
            RowTitle(label: configuration.label)
            Spacer(minLength: 12)
            configuration.content
        }
    }
}

private struct RowToggleStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 12) {
            RowTitle(label: configuration.label)
            Spacer(minLength: 12)
            Toggle(isOn: configuration.$isOn) { configuration.label }.labelsHidden().toggleStyle(.switch).controlSize(.small)
        }
    }
}

extension Layout {
    /// 设置中各行右侧控件的宽度，使其左右对齐；英文较长
    static var control: CGFloat { Language.current == .english ? 196 : 150 }
}

/// 一行下拉选择。
struct ChoiceRow<Value: Hashable>: View {
    var title: String
    @Binding var selection: Value
    var choices: [Choice<Value>]

    init(_ title: String, selection: Binding<Value>, _ choices: [Choice<Value>]) {
        self.title = title
        _selection = selection
        self.choices = choices
    }

    /// 各项的文字取自同一个属性
    init(_ title: String, selection: Binding<Value>, _ values: [Value], _ name: (Value) -> String) {
        self.init(title, selection: selection, values.map { Choice(value: $0, title: name($0)) })
    }

    var body: some View { LabeledContent(title) { Select(title: title, selection: $selection, width: Layout.control, choices: choices) } }
}

/// 为面板或窗口的全部内容应用主题。
struct Themed<Content: View>: View {
    @ObservedObject var settings: SettingsStore
    @Environment(\.accessibilityReduceTransparency) private var opaque
    /// 字号改变后整体重建。设置窗口自身会随设置更新，不重建，以免调整时回到页首
    var rebuilds = true
    /// 面板由系统提供玻璃底，其上铺一层底色；窗口与弹窗的底不透明
    var translucent = false
    @ViewBuilder var content: () -> Content
    /// 内容所用的语言。窗口中有弹窗时暂不更换，以免弹窗随之关闭而丢失其中未保存的内容
    @State private var language: Language?

    var body: some View {
        let appearance = settings.value.appearance, wanted = appearance.language.resolve()
        let tones: Tones = {
            var tones = Tones(appearance.current)
            tones.icons = appearance.icons
            if appearance.glass, !opaque, #available(macOS 26, *) { (tones.glass, tones.tint) = (true, Double(appearance.tint) / 100) }
            return tones
        }()
        // 字号由设置决定，在排版之前更新。
        let size = settings.value.panel.fonts
        let _ = { Layout.fonts = size }()
        // 语言改变后，设置窗口同样须重建
        content()
            .id(Rebuild(size: rebuilds ? size : nil, language: language ?? wanted))
            .onAppear { language = wanted }
            .onChange(of: wanted) { if rebuilds || !Windows.hasSheet() { language = wanted } }
            // 通知发出时弹窗可能尚未取下
            .onReceive(NotificationCenter.default.publisher(for: NSWindow.didEndSheetNotification).receive(on: RunLoop.main)) { _ in if !Windows.hasSheet() { language = settings.value.appearance.language.resolve() } }
            .font(Layout.font(13))
            .environment(\.tones, tones)
            .environment(\.textSizes, size)
            .environment(\.locale, Language.current.locale)
            .foregroundStyle(tones.text)
            .tint(tones.accent)
            .buttonStyle(ThemedButtonStyle())
            .background(tones.ground.opacity(translucent && tones.glass ? tones.tint : 1).ignoresSafeArea())
            .background(AppearanceSetter(mode: appearance.mode))
    }
}

private struct Rebuild: Hashable {
    var size: AppSettings.Fonts?
    var language: Language
}

/// 使所在窗口固定为浅色或深色，或跟随系统。
private struct AppearanceSetter: NSViewRepresentable {
    var mode: AppSettings.AppearanceMode

    final class Probe: NSView {
        var wanted: NSAppearance? { didSet { apply() } }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            apply()
        }
        private func apply() {
            guard let window, window.appearance?.name != wanted?.name else { return }
            window.appearance = wanted
        }
    }

    func makeNSView(context: Context) -> Probe { Probe() }
    func updateNSView(_ view: Probe, context: Context) {
        view.wanted = mode == .system ? nil : NSAppearance(named: mode == .dark ? .darkAqua : .aqua)
    }
}
