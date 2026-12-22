import SwiftUI

/// 当前主题下可直接使用的颜色。
struct Tones: Equatable {
    var ground, surface, text, secondary, tertiary, line, track, selection, accent, accentText, running, background, waiting, idle: Color
    var corner: CGFloat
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

/// 设置表单：每组一张内容卡片，行间以细线分隔。系统的分组表单不能改变底色，因此自行排版。
struct ThemedForm<Content: View>: View {
    @ViewBuilder var content: () -> Content
    @Environment(\.tones) private var tones

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                ForEach(sections: content()) { section in
                    VStack(alignment: .leading, spacing: 7) {
                        if !section.header.isEmpty { section.header.font(Layout.font(12, .semibold)).padding(.horizontal, 12) }
                        VStack(alignment: .leading, spacing: 0) {
                            ForEach(section.content) { row in
                                row.frame(maxWidth: .infinity, minHeight: Layout.size(22), alignment: .leading)
                                    .padding(.horizontal, 12).padding(.vertical, 7)
                                if row.id != section.content.last?.id { Rule().padding(.leading, 12) }
                            }
                        }
                        .card(tones)
                        if !section.footer.isEmpty { section.footer.padding(.horizontal, 12) }
                    }
                }
            }
            .padding(20)
            .frame(maxWidth: Layout.size(640))
            .frame(maxWidth: .infinity)
        }
        .labeledContentStyle(RowContentStyle())
        .toggleStyle(RowToggleStyle())
        .font(Layout.font(13))
        // 下拉菜单的字号由系统按控件大小决定
        .controlSize(Layout.fonts.body >= 15 ? .large : .regular)
    }
}

/// 行标题：第一段为标题，其后各段为说明。
private struct RowTitle<Label: View>: View {
    var label: Label
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Group(subviews: label) { parts in
                ForEach(parts) { part in
                    if part.id == parts.first?.id { part } else { part.font(Layout.font(11)).foregroundStyle(.muted) }
                }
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

/// 一行下拉选择。
struct ChoiceRow<Value: Hashable, Options: View>: View {
    var title: String
    @Binding var selection: Value
    @ViewBuilder var options: () -> Options

    init(_ title: String, selection: Binding<Value>, @ViewBuilder options: @escaping () -> Options) {
        self.title = title
        _selection = selection
        self.options = options
    }

    var body: some View {
        LabeledContent(title) { Picker(title, selection: $selection, content: options).labelsHidden().pickerStyle(.menu).fixedSize() }
    }
}

/// 为面板或窗口的全部内容应用主题。
struct Themed<Content: View>: View {
    @ObservedObject var settings: SettingsStore
    /// 字号改变后整体重建。设置窗口自身会随设置更新，不重建，以免调整时回到页首
    var rebuilds = true
    @ViewBuilder var content: () -> Content

    var body: some View {
        let appearance = settings.value.appearance
        let tones = Tones(appearance.current)
        // 字号由设置决定，在排版之前更新。
        let size = settings.value.panel.fonts
        let _ = { Layout.fonts = size }()
        content()
            .id(rebuilds ? size : nil)
            .font(Layout.font(13))
            .environment(\.tones, tones)
            .foregroundStyle(tones.text)
            .tint(tones.accent)
            .buttonStyle(ThemedButtonStyle())
            .background(tones.ground.ignoresSafeArea())
            .background(AppearanceSetter(mode: appearance.mode))
    }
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

/// 普通按钮：内容底色加细边。危险操作的文字为红色。
struct ThemedButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { Face(configuration: configuration) }

    private struct Face: View {
        var configuration: ButtonStyleConfiguration
        @Environment(\.tones) private var tones
        @Environment(\.isEnabled) private var enabled
        @Environment(\.controlSize) private var size
        @State private var hovering = false

        var body: some View {
            let small = size == .small || size == .mini
            let shape = RoundedRectangle(cornerRadius: max(3, tones.corner - 2), style: .continuous)
            configuration.label
                .font(Layout.font(small ? 11 : 12, .medium))
                .foregroundStyle(configuration.role == .destructive ? AnyShapeStyle(.red) : AnyShapeStyle(tones.text))
                .lineLimit(1)
                .padding(.horizontal, small ? 9 : 11)
                .frame(minHeight: Layout.size(small ? 19 : 23))
                .background { shape.fill(tones.surface).overlay(shape.fill(tones.track).opacity(configuration.isPressed ? 1.6 : hovering ? 0.8 : 0)) }
                .overlay { shape.strokeBorder(tones.line, lineWidth: 1) }
                .opacity(enabled ? 1 : 0.45)
                .contentShape(shape)
                .onHover { hovering = $0 }
        }
    }
}

/// 分段选择：浅色凹槽，选中项为强调色的淡底，切换时滑动。
struct Segments<Value: Hashable>: View {
    struct Item {
        var value: Value
        var title: String
        /// 只显示图标时，title 用作提示与读屏文字
        var icon: AnyView?
        var showsTitle = true
        var badge: String?
    }

    var label: String
    var items: [Item]
    @Binding var selection: Value
    var compact = false
    @Environment(\.tones) private var tones
    @Namespace private var space

    var body: some View {
        HStack(spacing: 2) {
            ForEach(items, id: \.value) { item in
                let chosen = item.value == selection
                Button { selection = item.value } label: {
                    HStack(spacing: 5) {
                        if let icon = item.icon { icon }
                        if item.showsTitle { Text(item.title).lineLimit(1) }
                        if let badge = item.badge { Text(badge).foregroundStyle(.muted).monospacedDigit() }
                    }
                    .fontWeight(chosen ? .semibold : .regular)
                    .foregroundStyle(chosen ? AnyShapeStyle(.primary) : AnyShapeStyle(.muted))
                    .padding(.horizontal, item.showsTitle ? (compact ? 9 : 12) : 8)
                    .frame(height: Layout.size(compact ? 19 : 23))
                    .slideAnchor(item.value, in: space)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(item.showsTitle ? "" : item.title)
                .accessibilityLabel(item.title)
                .accessibilityAddTraits(chosen ? .isSelected : [])
            }
        }
        .font(Layout.font(compact ? 11 : 12))
        .slideHighlight(selection, among: items.map(\.value), in: space, corner: max(2, tones.corner - 2))
        .padding(2)
        .background(tones.track, in: RoundedRectangle(cornerRadius: tones.corner, style: .continuous))
        .fixedSize()
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

extension View {
    /// 内容卡片：浮于底色之上的一块内容底色。
    func card(_ tones: Tones) -> some View {
        background(tones.surface, in: RoundedRectangle(cornerRadius: tones.corner + 2, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: tones.corner + 2, style: .continuous).strokeBorder(tones.line, lineWidth: 0.5))
    }
}

extension View {
    /// 标出一个选项的位置，供 slideHighlight 跟随。
    func slideAnchor<ID: Hashable>(_ id: ID, in space: Namespace.ID) -> some View { matchedGeometryEffect(id: id, in: space) }

    /// 选中底色：只有一块，随选中项滑动。选中项保存在系统设置中时，变化不经过动画事务，因此以数值变化驱动。
    func slideHighlight<ID: Hashable>(_ chosen: ID, among all: [ID], in space: Namespace.ID, corner: CGFloat) -> some View {
        modifier(SlideHighlight(chosen: chosen, all: all, space: space, corner: corner))
    }
}

private struct SlideHighlight<ID: Hashable>: ViewModifier {
    var chosen: ID
    var all: [ID]
    var space: Namespace.ID
    var corner: CGFloat
    @Environment(\.tones) private var tones
    @Environment(\.accessibilityReduceMotion) private var still

    func body(content: Content) -> some View {
        content
            .background {
                if all.contains(chosen) {
                    RoundedRectangle(cornerRadius: corner, style: .continuous).fill(tones.selection).matchedGeometryEffect(id: chosen, in: space, isSource: false)
                }
            }
            .animation(still ? nil : .snappy(duration: 0.26, extraBounce: 0), value: chosen)
    }
}
