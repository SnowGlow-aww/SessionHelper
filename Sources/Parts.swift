import SwiftUI

// 各页共用的部件。版式的层次参考 cc-switch（MIT）：标题、筛选、概览、明细自上而下，名称在左、控件在右，解释收进问号。
// 外观为液态玻璃：玻璃只用于浮在内容之上的一层（侧栏、顶栏与面板的底），卡片与表格不用。胶囊形只属于这一层与分段选择，内容中的按钮与标签为圆角矩形。
// 间距取 4、8、12、16、24、32、48：组内小于组间。

// MARK: 玻璃与卡片

extension View {
    /// 浮在内容之上的控件与栏。系统不支持或已关闭液态玻璃时，为带淡影的内容底色。
    @ViewBuilder func glass(_ shape: RoundedRectangle, _ tones: Tones, interactive: Bool = false) -> some View {
        if tones.glass, #available(macOS 26, *) {
            // 其下垫一层内容底色，玻璃才干净，不发灰；直接给玻璃染色会更灰
            glassEffect(interactive ? .regular.interactive() : .regular, in: shape).background(shape.fill(tones.surface.opacity(0.5)))
        } else {
            background(shape.fill(tones.surface).shadow(color: .black.opacity(0.08), radius: 6, y: 2)).overlay(shape.strokeBorder(tones.hairline))
        }
    }

    /// 内容卡片：圆角的一块内容底色。面板中略微透出其下的玻璃。
    func card(_ tones: Tones, translucent: Bool = false) -> some View {
        let shape = translucent ? tones.panelCard : tones.card
        return clipShape(shape)
            .background(shape.fill(tones.surface.opacity(translucent && tones.glass ? 0.4 + 0.6 * tones.tint : 1)))
            .overlay(shape.strokeBorder(tones.hairline))
    }

    /// 顶栏浮在滚动的内容之上，内容自其下经过时渐隐。
    @ViewBuilder func topBar(@ViewBuilder _ bar: () -> some View) -> some View {
        if #available(macOS 26, *) { safeAreaBar(edge: .top, spacing: 0, content: bar) } else { safeAreaInset(edge: .top, spacing: 0) { bar().background(.bar) } }
    }
}

/// 相邻的玻璃合为一组：彼此靠近时相融，也只取样一次。
struct GlassGroup<Content: View>: View {
    var spacing: CGFloat = 8
    @ViewBuilder var content: () -> Content

    var body: some View {
        if #available(macOS 26, *) { GlassEffectContainer(spacing: spacing) { content() } } else { content() }
    }
}

// MARK: 按钮

/// 普通按钮：浅色底的圆角矩形。危险操作的文字为红色。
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
            configuration.label
                .font(Layout.font(small ? 11 : 12, .medium))
                .foregroundStyle(configuration.role == .destructive ? AnyShapeStyle(.red) : AnyShapeStyle(tones.text))
                .lineLimit(1)
                .padding(.horizontal, 12)
                .frame(minHeight: Layout.size(small ? 22 : 26))
                .background { tones.inner.fill(tones.fill).overlay(tones.inner.fill(tones.fill).opacity(configuration.isPressed ? 1.4 : hovering ? 0.7 : 0)) }
                .opacity(enabled ? 1 : 0.4)
                .contentShape(tones.inner)
                .onHover { hovering = $0 }
        }
    }
}

/// 浮在内容之上的按钮：玻璃胶囊，只有图标时为圆形。
struct GlassButtonStyle: ButtonStyle {
    var icon = false
    func makeBody(configuration: Configuration) -> some View { Face(configuration: configuration, icon: icon) }

    private struct Face: View {
        var configuration: ButtonStyleConfiguration
        var icon: Bool
        @Environment(\.tones) private var tones
        @Environment(\.isEnabled) private var enabled

        var body: some View {
            let height = Layout.size(28)
            configuration.label
                .font(Layout.font(12, .medium)).lineLimit(1)
                .foregroundStyle(tones.text)
                .padding(.horizontal, icon ? 0 : 12)
                .frame(width: icon ? height : nil, height: height)
                .contentShape(tones.pill)
                .glass(tones.pill, tones, interactive: true)
                .opacity(enabled ? 1 : 0.5)
        }
    }
}

/// 对话框中的主要操作：实心。
struct PrimaryButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { Face(configuration: configuration) }

    private struct Face: View {
        var configuration: ButtonStyleConfiguration
        @Environment(\.tones) private var tones
        @Environment(\.isEnabled) private var enabled

        var body: some View {
            configuration.label
                .font(Layout.font(12, .semibold)).foregroundStyle(tones.surface).lineLimit(1)
                .padding(.horizontal, 16).frame(minHeight: Layout.size(26))
                .background(tones.inner.fill(tones.accentText).opacity(configuration.isPressed ? 0.8 : 1))
                .opacity(enabled ? 1 : 0.4).contentShape(tones.inner)
        }
    }
}

/// 没有底色的按钮：悬停时才显出。用于卡片中的图标与次要操作。
struct QuietButtonStyle: ButtonStyle {
    var padding: CGFloat = 8
    func makeBody(configuration: Configuration) -> some View { Face(configuration: configuration, padding: padding) }

    private struct Face: View {
        var configuration: ButtonStyleConfiguration
        var padding: CGFloat
        @Environment(\.tones) private var tones
        @Environment(\.isEnabled) private var enabled
        @State private var hovering = false

        var body: some View {
            configuration.label
                .padding(.horizontal, padding).frame(minWidth: Layout.size(24), minHeight: Layout.size(24))
                .background(tones.inner.fill(tones.fill).opacity(!enabled ? 0 : configuration.isPressed ? 1.5 : hovering ? 1 : 0))
                .opacity(enabled ? 1 : 0.35)
                .contentShape(tones.inner)
                .onHover { hovering = $0 }
        }
    }
}

// MARK: 说明与标签

/// 可多选的一组短标签：选中的为淡底色。
struct ChipStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View { Face(configuration: configuration) }

    private struct Face: View {
        var configuration: ToggleStyleConfiguration
        @Environment(\.tones) private var tones
        @Environment(\.isEnabled) private var enabled

        var body: some View {
            Button { configuration.isOn.toggle() } label: {
                configuration.label.font(Layout.font(12, .medium)).lineLimit(1).foregroundStyle(configuration.isOn ? AnyShapeStyle(tones.text) : AnyShapeStyle(.muted))
                    .padding(.horizontal, 12).frame(height: Layout.size(24))
                    .background(tones.inner.fill(configuration.isOn ? tones.selection : tones.fill)).contentShape(tones.inner)
            }
            .buttonStyle(.plain).opacity(enabled ? 1 : 0.4)
            .accessibilityRepresentation { Toggle(isOn: configuration.$isOn) { configuration.label } }
        }
    }
}

/// 问号：点按后弹出说明。界面上只留名称与数值，解释放在这里。
struct HelpTip<Content: View>: View {
    var title: String?
    @ViewBuilder var content: () -> Content
    @State private var shown = false
    @Environment(\.textSizes) private var sizes

    var body: some View {
        let _ = sizes
        Button { shown.toggle() } label: {
            Image(systemName: "questionmark.circle").font(Layout.font(11)).foregroundStyle(.faint).padding(2).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(L("查看说明"))
        .accessibilityLabel(title.map { L("\($0)的说明") } ?? L("说明"))
        .popover(isPresented: $shown, arrowEdge: .bottom) {
            VStack(alignment: .leading, spacing: 6) {
                if let title { Text(title).font(Layout.font(13, .semibold)) }
                content().font(Layout.font(12)).fixedSize(horizontal: false, vertical: true)
            }
            .padding(16)
            .frame(width: Layout.size(280), alignment: .leading)
        }
    }
}

// MARK: 选择

/// 分段选择：胶囊形的浅槽与其中浮起的一块，切换时滑动。
struct Segments<Value: Hashable>: View {
    struct Item {
        var value: Value
        var title: String
        /// 只显示图标时，title 用作提示与读屏文字
        var icon: AnyView?
        var showsTitle = true
        /// 写在名称之后的计数
        var count: Int?
    }

    enum Look {
        /// 在内容之中：浅槽，选中的一块为玻璃
        case raised
        /// 浮在内容之上：整条为玻璃，选中的一块为浅底，不以玻璃叠玻璃
        case floating
        /// 卡片之内的次一级选择：没有槽，只有选中的一块带浅底
        case plain
    }

    var label: String
    var items: [Item]
    @Binding var selection: Value
    var look = Look.raised
    var compact = false
    /// 占满宽度，各段等宽
    var fills = false
    @Environment(\.tones) private var tones
    @Namespace private var space

    var body: some View {
        let row = HStack(spacing: 0) {
            ForEach(items, id: \.value) { item in
                let chosen = item.value == selection
                Button { selection = item.value } label: {
                    HStack(spacing: 5) {
                        if let icon = item.icon { icon }
                        if item.showsTitle { Text(item.title) }
                        if let count = item.count { Text(UsageFormat.integer(count)).font(Layout.font(10)).monospacedDigit().foregroundStyle(.muted) }
                    }
                    .lineLimit(1)
                    .fontWeight(chosen ? .semibold : .medium)
                    .foregroundStyle(chosen ? AnyShapeStyle(tones.text) : AnyShapeStyle(.muted))
                    .padding(.horizontal, item.showsTitle ? 12 : 8)
                    .frame(maxWidth: fills ? .infinity : nil)
                    .frame(height: Layout.size(compact ? 20 : 24))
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
        .slide(selection, among: items.map(\.value), in: space) {
            switch look {
            case .floating: tones.pill.fill(tones.fill)
            case .plain: tones.pill.fill(tones.fill)
            case .raised: tones.pill.fill(tones.raised).shadow(color: .black.opacity(0.08), radius: 2, y: 1)
            }
        }
        .padding(look == .plain ? 0 : 2)
        Group {
            switch look {
            case .floating: row.glass(tones.pill, tones)
            case .plain: row
            case .raised: row.background(tones.pill.fill(tones.fill))
            }
        }
            .fixedSize(horizontal: !fills, vertical: true)
            .accessibilityElement(children: .contain)
            .accessibilityLabel(label)
    }
}

/// 选中项之下的一小段圆头短线。
struct Marker: View {
    var inset: CGFloat = 0
    @Environment(\.tones) private var tones
    var body: some View { Color.clear.overlay(alignment: .bottomLeading) { Capsule().fill(tones.accent).frame(width: 22, height: 3).padding(.leading, inset).padding(.bottom, 7) } }
}

/// 计数与短标签。
struct Badge: View {
    var text: String
    @Environment(\.tones) private var tones

    var body: some View {
        Text(text)
            .font(Layout.font(10, .medium)).monospacedDigit()
            .foregroundStyle(.muted)
            .padding(.horizontal, 6).padding(.vertical, 2)
            .background(tones.tag.fill(tones.fill))
            .fixedSize()
    }
}

/// 下拉选择：浅色底，字号随设置变化。
struct Select<Value: Hashable>: View {
    var title: String
    @Binding var selection: Value
    /// 固定宽度；nil 为随内容
    var width: CGFloat?
    var choices: [Choice<Value>]
    @StateObject private var menu = SelectMenu()
    @Environment(\.tones) private var tones
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        Button(action: open) {
            HStack(spacing: 8) {
                Text(choices.first { $0.value == selection }?.title ?? "").lineLimit(1)
                if width != nil { Spacer(minLength: 0) }
                Image(systemName: "chevron.down").font(Layout.font(8, .semibold)).foregroundStyle(.muted).accessibilityHidden(true)
            }
            .font(Layout.font(12))
            .foregroundStyle(tones.text)
            .padding(.horizontal, 12)
            .frame(width: width.map { Layout.size($0) }, height: Layout.size(26))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(tones.inner.fill(tones.fill))
        .overlay { SelectAnchor(menu: menu, press: enabled ? open : nil) }
        .opacity(enabled ? 1 : 0.45)
        .fixedSize()
        .accessibilityRepresentation {
            Picker(title, selection: $selection) { ForEach(choices, id: \.value) { Text($0.title).tag($0.value) } }.disabled(!enabled)
        }
    }

    private func open() {
        guard let picked = menu.pick(choices.map { ($0.title, $0.divides) }, chosen: choices.firstIndex { $0.value == selection }), choices.indices.contains(picked) else { return }
        selection = choices[picked].value
    }
}

/// 下拉菜单的一项；divides 为在其上方加一条分隔线。
struct Choice<Value: Hashable> {
    var value: Value
    var title: String
    var divides = false
}

/// 菜单由应用自己建立，收起之后才更改选择：SwiftUI 的菜单会在收起的动画中随选择重建各项，一时出现空行与两个对勾。
@MainActor
final class SelectMenu: NSObject, ObservableObject {
    fileprivate weak var anchor: NSView?
    /// 上次点选的序号
    private(set) var picked: Int?

    func make(_ items: [(title: String, divides: Bool)], chosen: Int?) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        for (at, entry) in items.enumerated() {
            if entry.divides { menu.addItem(.separator()) }
            let item = NSMenuItem(title: entry.title, action: #selector(choose), keyEquivalent: "")
            (item.target, item.tag, item.state) = (self, at, at == chosen ? .on : .off)
            menu.addItem(item)
        }
        return menu
    }

    /// 显示菜单并等待选择；没有选择时返回 nil。
    fileprivate func pick(_ items: [(title: String, divides: Bool)], chosen: Int?) -> Int? {
        guard let anchor, anchor.window != nil else { return nil }
        let menu = make(items, chosen: chosen)
        menu.minimumWidth = anchor.bounds.width
        picked = nil
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: anchor.isFlipped ? anchor.bounds.maxY + 5 : -5), in: anchor)
        return picked
    }

    @objc private func choose(_ item: NSMenuItem) { picked = item.tag }
}

/// 菜单的位置，并在按下鼠标时即打开，因此也可以按住拖到选项上松开。
private struct SelectAnchor: NSViewRepresentable {
    var menu: SelectMenu
    var press: (() -> Void)?

    final class Place: NSView {
        var press: (() -> Void)?
        override var isFlipped: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { press == nil ? nil : super.hitTest(point) }
        override func mouseDown(with event: NSEvent) { press?() }
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    }

    func makeNSView(context: Context) -> Place { Place() }
    func updateNSView(_ view: Place, context: Context) {
        view.press = press
        menu.anchor = view
    }
}

/// 搜索框：带放大镜与清除按钮。
struct SearchField: View {
    var prompt: String
    @Binding var text: String
    /// nil 为占满余下的宽度
    var width: CGFloat?
    /// 位于顶栏时为玻璃
    var floats = false
    var submit: () -> Void = {}
    @Environment(\.tones) private var tones

    var body: some View {
        let box = HStack(spacing: 6) {
            Image(systemName: "magnifyingglass").font(Layout.font(11)).foregroundStyle(.muted).accessibilityHidden(true)
            TextField(prompt, text: $text).textFieldStyle(.plain).font(Layout.font(12)).onSubmit(submit)
            if !text.isEmpty {
                Button { text = "" } label: { Image(systemName: "xmark.circle.fill").font(Layout.font(11)).foregroundStyle(.faint) }.buttonStyle(.plain).help(L("清除")).accessibilityLabel(L("清除"))
            }
        }
        .padding(.horizontal, 12).frame(width: width.map { Layout.size($0) }, height: Layout.size(floats ? 28 : 26))
        if floats { box.glass(tones.pill, tones) } else { box.background(tones.inner.fill(tones.fill)) }
    }
}

// MARK: 滑动

extension View {
    /// 标出一个选项的位置，供 slide 跟随。
    func slideAnchor<ID: Hashable>(_ id: ID, in space: Namespace.ID) -> some View { matchedGeometryEffect(id: id, in: space) }

    /// 选中标记：只有一个，随选中项滑动。选中项保存在系统设置中时，变化不经过动画事务，因此以数值变化驱动。
    func slide<ID: Hashable, Mark: View>(_ chosen: ID, among all: [ID], in space: Namespace.ID, @ViewBuilder mark: () -> Mark) -> some View {
        modifier(Slide(chosen: chosen, all: all, space: space, mark: mark()))
    }
}

private struct Slide<ID: Hashable, Mark: View>: ViewModifier {
    var chosen: ID
    var all: [ID]
    var space: Namespace.ID
    var mark: Mark
    @Environment(\.accessibilityReduceMotion) private var still

    func body(content: Content) -> some View {
        content
            .background { if all.contains(chosen) { mark.matchedGeometryEffect(id: chosen, in: space, isSource: false) } }
            .animation(still ? nil : .snappy(duration: 0.26, extraBounce: 0), value: chosen)
    }
}

// MARK: 滚动

extension View {
    /// 以细滑块代替系统的滚动条，滚动或鼠标移入时显示，可拖动。系统的滚动条随所接的鼠标与触控板更换样式，其中传统的一种占去内容的宽度，列表便与上方的卡片不齐。
    /// 滑块浮在内容右侧 Layout.inset 宽的留白中；留白在滚动区域之外时，outside 为真。rounded 为紧邻卡片圆角的一端，滑块在此多让出一些。
    func thinScroller(rounded: VerticalEdge.Set = [], outside: Bool = false) -> some View { modifier(ThinScroller(rounded: rounded, outside: outside)) }
}

/// 滚动的位置，及其与滑块的换算。track 为滑块可移动的范围。
struct ScrollExtent: Equatable {
    var offset: CGFloat = 0, content: CGFloat = 0, visible: CGFloat = 0

    private var range: CGFloat { content - visible }

    /// 内容没有超出时为 nil。滚动过头时停在两端。
    func thumb(in track: CGFloat) -> (start: CGFloat, length: CGFloat)? {
        guard range >= 1, track > 0 else { return nil }
        let length = min(max(track * visible / content, 28), track)
        return ((track - length) * min(max(offset / range, 0), 1), length)
    }

    /// 自 start 起把滑块拖动 distance，内容应到的位置
    func offset(from start: CGFloat, dragged distance: CGFloat, in track: CGFloat) -> CGFloat {
        guard let thumb = thumb(in: track), track > thumb.length else { return start }
        return min(max(start + distance * range / (track - thumb.length), 0), range)
    }
}

private struct ThinScroller: ViewModifier {
    var rounded: VerticalEdge.Set
    var outside: Bool
    @State private var position = ScrollPosition()
    @State private var extent = ScrollExtent()
    @State private var scrolling = false
    @State private var inside = false
    @State private var over = false
    /// 拖动开始时内容的位置；没有拖动时为 nil
    @GestureState private var held: CGFloat?
    @Environment(\.tones) private var tones

    func body(content: Content) -> some View {
        content
            .scrollIndicators(.never)
            .scrollPosition($position)
            .onScrollGeometryChange(for: ScrollExtent.self) { .init(offset: $0.contentOffset.y, content: $0.contentSize.height, visible: $0.containerSize.height) } action: { extent = $1 }
            .onScrollPhaseChange { scrolling = $1.isScrolling }
            .overlay(alignment: .topTrailing) { thumb }
            // 在滑块之外层，移到滑块上也算在内
            .onHover { inside = $0 }
    }

    @ViewBuilder private var thumb: some View {
        let corner = max(4, tones.corner * 0.5), top = rounded.contains(.top) ? corner : 4
        let track = extent.visible - top - (rounded.contains(.bottom) ? corner : 4)
        if let (start, length) = extent.thumb(in: track) {
            let shown = scrolling || inside || held != nil
            Capsule().fill(tones.text.opacity(over || held != nil ? 0.4 : 0.24))
                .frame(width: 5, height: length)
                .frame(width: Layout.inset - 4, alignment: .trailing).padding(.trailing, 4)
                .contentShape(Rectangle())
                .onHover { over = $0 }
                // 滑块随内容移动，距离须以窗口为准
                .gesture(DragGesture(minimumDistance: 0, coordinateSpace: .global)
                    .updating($held) { _, held, _ in held = held ?? extent.offset }
                    .onChanged { position.scrollTo(y: extent.offset(from: held ?? extent.offset, dragged: $0.translation.height, in: track)) })
                .animation(shown ? .easeOut(duration: 0.12) : .easeOut(duration: 0.3).delay(0.5)) { $0.opacity(shown ? 1 : 0) }
                .offset(x: outside ? Layout.inset : 0, y: top + start)
                .accessibilityHidden(true)
        }
    }
}

// MARK: 页面

/// 一页的顶栏与正文：标题与操作浮在滚动的正文之上。窄窗口中操作另起一行。
struct Page<Bar: View, Content: View>: View {
    var title: String
    @ViewBuilder var bar: () -> Bar
    @ViewBuilder var content: () -> Content

    var body: some View {
        content().topBar {
            GlassGroup {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { heading; Spacer(minLength: 16); bar() }
                    VStack(alignment: .leading, spacing: 8) { heading; Flow(spacing: 8) { bar() } }
                }
            }
            .padding(.horizontal, Layout.page).padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
            .gesture(WindowDragGesture())
        }
    }

    private var heading: some View {
        Text(title).font(Layout.font(20, .semibold)).lineLimit(1).fixedSize().frame(height: Layout.size(28)).accessibilityAddTraits(.isHeader)
    }
}

/// 合计的一项：名称、数值与一行小字。几项并列于同一张卡片，不各占一张。
struct Stat: View {
    var title: String
    var value: Text
    var detail: String?
    var warns = false
    /// 占全部的比例；给出时在数值之下画一条
    var share: Double?
    /// 小字需要警示时单独给出，例如内存压力
    var note: (text: String, warns: Bool)?
    /// 数值改变时各位数字滚动
    private var rolls = ""

    init(title: String, value: Text, detail: String? = nil) { (self.title, self.value, self.detail) = (title, value, detail) }
    init(title: String, value: String, detail: String? = nil, warns: Bool = false, share: Double? = nil, note: (text: String, warns: Bool)? = nil) {
        (self.title, self.value, self.detail, self.warns, self.share, self.note, self.rolls) = (title, Text(value), detail, warns, share, note, value)
    }

    @Environment(\.tones) private var tones
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(Layout.font(11)).foregroundStyle(.muted)
            value.font(Layout.figure()).monospacedDigit().contentTransition(still ? .identity : .numericText()).animation(still ? nil : .snappy(duration: 0.3, extraBounce: 0), value: rolls).minimumScaleFactor(0.6).foregroundStyle(warns ? tones.waiting : tones.text)
            if let share { ShareBar(share: share).padding(.vertical, 2) }
            if let text = note?.text ?? detail {
                Text(text).font(Layout.font(10)).foregroundStyle(note?.warns ?? warns ? AnyShapeStyle(tones.waiting) : AnyShapeStyle(.muted)).monospacedDigit().minimumScaleFactor(0.8)
            }
        }
        .lineLimit(1)
        // 只在宽度不足时缩小；高度受挤压时保持原有字号
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .accessibilityElement(children: .combine)
    }
}

/// 表示比例的一条细线。
struct ShareBar: View {
    var share: Double
    @Environment(\.tones) private var tones

    var body: some View {
        GeometryReader { box in
            ZStack(alignment: .leading) {
                Capsule().fill(tones.fill)
                Capsule().fill(tones.accent).frame(width: max(4, box.size.width * min(max(share, 0), 1)))
            }
        }
        .frame(height: 4)
    }
}

// MARK: 表格

/// 表格的一列。width 为理想宽度（按默认字号），有余量时各列按比例加宽。
struct DataColumn<Row> {
    var id: String
    var title: String
    var width: CGFloat
    var help: String?
    /// 能否以此列排序
    var sorts = false
    /// 数值列右对齐，位数一目了然；文字列左对齐
    var number = false
    var cell: (Row) -> AnyView

    init(_ id: String, _ title: String, width: CGFloat, help: String? = nil, sorts: Bool = false, number: Bool = false, @ViewBuilder cell: @escaping (Row) -> some View) {
        (self.id, self.title, self.width, self.help, self.sorts, self.number) = (id, title, width, help, sorts, number)
        self.cell = { AnyView(cell($0)) }
    }
}

struct TableOrder: Equatable, Codable {
    var column: String
    var ascending = false
}

/// 数据表格：行高一致，文字左对齐，数值右对齐，表头与其下的内容同侧。只有名称与排序所依的一列加粗。放不下时可横向滚动。
struct DataTable<Row: Identifiable, Below: View>: View {
    var columns: [DataColumn<Row>]
    var rows: [Row]
    @Binding var order: TableOrder
    /// 行内缩进的次级行：行高略低，行间不画线
    var isChild: (Row) -> Bool = { _ in false }
    var tap: ((Row) -> Void)?
    /// 右键菜单与删除键
    var menu: ((Row) -> AnyView)?
    var delete: ((Row) -> Void)?
    /// 展开在某一行之下的内容
    @ViewBuilder var below: (Row) -> Below
    @State private var available: CGFloat = 0
    @State private var hovered: Row.ID?
    @Environment(\.tones) private var tones

    private static var gap: CGFloat { 16 }
    private static var edge: CGFloat { 16 }

    var body: some View {
        let ideal = columns.reduce(0) { $0 + Layout.size($1.width) } + Self.gap * CGFloat(max(columns.count - 1, 0)) + Self.edge * 2
        let spare = max(0, available - ideal), base = columns.reduce(0) { $0 + $1.width }
        let widths = columns.map { Layout.size($0.width) + spare * $0.width / max(base, 1) }
        Group {
            if available > 0, available < ideal { ScrollView(.horizontal) { content(widths) }.scrollBounceBehavior(.basedOnSize, axes: .horizontal) } else { content(widths) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onGeometryChange(for: CGFloat.self, of: \.size.width) { available = $0 }
    }

    private func content(_ widths: [CGFloat]) -> some View {
        LazyVStack(alignment: .leading, spacing: 0, pinnedViews: .sectionHeaders) {
            Section {
                ForEach(rows) { row in
                    let child = isChild(row)
                    VStack(alignment: .leading, spacing: 0) {
                        if !child, row.id != rows.first?.id { Rule().padding(.horizontal, Self.edge) }
                        line(row, widths, child)
                        below(row)
                    }
                    .padding(.bottom, row.id == rows.last?.id ? 8 : 0)
                }
            } header: {
                HStack(spacing: Self.gap) { ForEach(Array(columns.enumerated()), id: \.element.id) { index, column in head(column).frame(width: widths[index], alignment: column.number ? .trailing : .leading) } }
                    .padding(.horizontal, Self.edge).frame(maxWidth: .infinity, minHeight: Layout.size(28), maxHeight: Layout.size(28), alignment: .leading)
                    .background { Rectangle().fill(tones.surface) }
            }
        }
    }

    @ViewBuilder private func line(_ row: Row, _ widths: [CGFloat], _ child: Bool) -> some View {
        let cells = HStack(spacing: Self.gap) { ForEach(Array(columns.enumerated()), id: \.element.id) { index, column in column.cell(row).lineLimit(1).fontWeight(!child && column.sorts && column.id == order.column ? .medium : .regular).frame(width: widths[index], alignment: column.number ? .trailing : .leading) } }
            .font(Layout.font(12)).monospacedDigit()
            .foregroundStyle(child ? AnyShapeStyle(.muted) : AnyShapeStyle(tones.text))
            .padding(.horizontal, Self.edge).frame(height: Layout.size(child ? 26 : 34))
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(tones.inner.fill(tones.fill).padding(.horizontal, 8).opacity(tap != nil && !child && hovered == row.id ? 0.8 : 0))
            .contentShape(Rectangle())
            .accessibilityElement(children: .combine)
        if let tap, !child {
            // 行内另有按钮时，按钮优先
            cells.onTapGesture { tap(row) }
                // 以键盘操作：Tab 键选中，空格或回车键执行
                .focusable(interactions: .activate)
                .onKeyPress(keys: [.space, .return]) { _ in tap(row); return .handled }
                .onKeyPress(keys: [.init("\u{7F}"), .delete, .deleteForward]) { _ in delete.map { $0(row); return .handled } ?? .ignored }
                .contextMenu { if let menu { menu(row) } }
                .onHover { inside in if inside { hovered = row.id } else if hovered == row.id { hovered = nil } }
                .accessibilityAddTraits(.isButton).accessibilityAction { tap(row) }
        } else { cells }
    }

    @ViewBuilder private func head(_ column: DataColumn<Row>) -> some View {
        let active = column.sorts && order.column == column.id
        let arrow = Image(systemName: order.ascending ? "arrow.up" : "arrow.down").font(Layout.font(8, .semibold))
        // 数值列的箭头与问号在名称左侧，名称的右缘才能与数值对齐
        let label = HStack(spacing: 4) {
            if active, column.number { arrow }
            Text(column.title).fontWeight(active ? .medium : .regular)
            if active, !column.number { arrow }
        }
        .font(Layout.font(11)).lineLimit(1).foregroundStyle(active ? AnyShapeStyle(tones.text) : AnyShapeStyle(.muted)).contentShape(Rectangle())
        HStack(spacing: 2) {
            if column.number, let help = column.help { HelpTip(title: column.title) { Text(help) } }
            if column.sorts {
                Button { order = active ? .init(column: column.id, ascending: !order.ascending) : .init(column: column.id) } label: { label }
                    .buttonStyle(.plain).help(L("按\(column.title)排序"))
                    .accessibilityValue(active ? order.ascending ? L("升序") : L("降序") : "")
            } else { label }
            if !column.number, let help = column.help { HelpTip(title: column.title) { Text(help) } }
        }
    }
}

extension DataTable where Below == EmptyView {
    init(columns: [DataColumn<Row>], rows: [Row], order: Binding<TableOrder>, isChild: @escaping (Row) -> Bool = { _ in false }, tap: ((Row) -> Void)? = nil, menu: ((Row) -> AnyView)? = nil, delete: ((Row) -> Void)? = nil) {
        self.init(columns: columns, rows: rows, order: order, isChild: isChild, tap: tap, menu: menu, delete: delete) { _ in EmptyView() }
    }
}

/// 翻页栏：左为总数，右为每页条数与页码。
struct Pager: View {
    var total: Int
    var unit: String
    @Binding var page: Int
    @Binding var size: Int
    var sizes: [Int]
    @Environment(\.tones) private var tones

    var body: some View {
        let pages = max(1, (total + size - 1) / size)
        VStack(spacing: 0) {
            Rule().padding(.horizontal, 16)
            HStack(spacing: 8) {
                Text(L("共 \(UsageFormat.integer(total)) \(unitLabel(unit, total))")).foregroundStyle(.muted)
                Spacer()
                Select(title: L("每页条数"), selection: $size, choices: sizes.map { Choice(value: $0, title: L("每页 \($0) \(unit)")) })
                Button { page -= 1 } label: { Image(systemName: "chevron.left") }.disabled(page <= 0).help(L("上一页")).accessibilityLabel(L("上一页"))
                Text("\(min(page + 1, pages)) / \(UsageFormat.integer(pages))").foregroundStyle(.muted)
                Button { page += 1 } label: { Image(systemName: "chevron.right") }.disabled(page + 1 >= pages).help(L("下一页")).accessibilityLabel(L("下一页"))
            }
            .font(Layout.font(12)).monospacedDigit().lineLimit(1)
            .buttonStyle(QuietButtonStyle(padding: 4))
            .padding(.leading, 16).padding(.trailing, 12).frame(height: Layout.size(42))
        }
        .onChange(of: size) { page = 0 }
    }
}

/// 依次排列，放不下时换行。
struct Flow: SwiftUI.Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let places = arrange(proposal.width ?? .infinity, subviews)
        return CGSize(width: proposal.width ?? places.width, height: places.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, at) in zip(subviews, arrange(bounds.width, subviews).points) { view.place(at: CGPoint(x: bounds.minX + at.x, y: bounds.minY + at.y), proposal: .unspecified) }
    }

    private func arrange(_ width: CGFloat, _ subviews: Subviews) -> (points: [CGPoint], width: CGFloat, height: CGFloat) {
        var points: [CGPoint] = [], x: CGFloat = 0, y: CGFloat = 0, row: CGFloat = 0, widest: CGFloat = 0
        for view in subviews {
            let size = view.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width { (x, y, row) = (0, y + row + spacing, 0) }
            points.append(CGPoint(x: x, y: y))
            x += size.width + spacing; row = max(row, size.height); widest = max(widest, x - spacing)
        }
        return (points, widest, y + row)
    }
}
