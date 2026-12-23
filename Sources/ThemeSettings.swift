import SwiftUI
import UniformTypeIdentifiers

/// 主题：选择、改强调色，或复制后逐项修改。
struct ThemeSettings: View {
    @ObservedObject var settings: SettingsStore
    @State private var tools = CoreSource.listed()
    @Environment(\.colorScheme) private var scheme
    @Environment(\.tones) private var tones
    @State private var side = Side.light

    private enum Side: Hashable { case light, dark }

    private var appearance: AppSettings.Appearance { settings.value.appearance }
    private var custom: Int? { appearance.themes.firstIndex { $0.id == appearance.theme } }

    var body: some View {
        ThemedForm {
            Section(L("外观")) {
                ChoiceRow(L("语言"), selection: $settings.value.appearance.language) {
                    ForEach(Language.Choice.allCases, id: \.self) { Text($0.title).tag($0) }
                }
                LabeledContent(L("明暗")) {
                    Segments(label: L("明暗"), items: AppSettings.AppearanceMode.allCases.map { .init(value: $0, title: $0.title) }, selection: $settings.value.appearance.mode)
                }
                if #available(macOS 26, *) {
                    Toggle(isOn: $settings.value.appearance.glass) {
                        Text(L("液态玻璃"))
                        Text(L("用于侧栏、顶栏、分段选择与菜单栏面板。系统设置中开启“降低透明度”时不生效。"))
                    }
                    NumberRow(title: L("底色浓度"), note: L("数值越低越通透，越高文字越清晰。"), value: $settings.value.appearance.tint, range: 0...100, step: 5, unit: "%").disabled(!settings.value.appearance.glass)
                }
            }
            Section(L("主题")) {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 132), spacing: 10)], spacing: 10) {
                    ForEach(appearance.all) { theme in
                        Button { settings.value.appearance.theme = theme.id } label: { ThemeCard(theme: theme, chosen: theme.id == appearance.selected.id) }
                            .buttonStyle(.plain)
                            .accessibilityLabel(theme.title)
                            .accessibilityAddTraits(theme.id == appearance.selected.id ? .isSelected : [])
                    }
                }
                .padding(.vertical, 4)
                HStack {
                    Button(L("复制并自定义")) { duplicate() }
                    if custom != nil { Button(L("删除此主题"), role: .destructive) { remove() } }
                    Spacer()
                }
            }
            Section {
                HStack(spacing: 8) {
                    Text(L("强调色")).fontWeight(.medium)
                    Spacer()
                    if appearance.accent != nil { Button(L("使用主题自带的颜色")) { settings.value.appearance.accent = nil } }
                    HexColor(title: L("强调色"), hex: Binding(get: { appearance.accent ?? appearance.selected.light.accent }, set: { settings.value.appearance.accent = $0 }))
                }
            } footer: {
                Text(L("图表、选中底色与强调文字随强调色推算，并按底色调整深浅以保证清晰。")).font(Layout.font(11)).foregroundStyle(.muted).frame(maxWidth: .infinity, alignment: .leading)
            }
            Section {
                ForEach(tools, id: \.self) { IconRow(tool: $0, icons: $settings.value.appearance.icons) }
            } header: { Text(L("工具图标")) } footer: {
                Text(L("桌面应用未安装时使用内置图标。自选的图片随设置一同备份与导出，手机页面也使用同样的图标。")).font(Layout.font(11)).foregroundStyle(.muted).frame(maxWidth: .infinity, alignment: .leading)
            }
            if let custom {
                Section(L("自定义“\(appearance.themes[custom].name)”")) {
                    LabeledContent(L("名称")) { TextField(L("名称"), text: $settings.value.appearance.themes[custom].name).labelsHidden().frame(width: Layout.size(150)) }
                    NumberRow(title: L("圆角"), value: $settings.value.appearance.themes[custom].corner, range: 0...28, unit: L("点"), zero: L("直角"))
                    Segments(label: L("明暗"), items: [.init(value: Side.light, title: L("浅色")), .init(value: Side.dark, title: L("深色"))], selection: $side)
                    ForEach(Palette.Slot.allCases) { slot in row(slot, custom) }
                }
            }
        }
        .onChange(of: scheme, initial: true) { side = scheme == .dark ? .dark : .light }
    }

    private func palette(_ index: Int) -> Binding<Palette> {
        side == .light ? $settings.value.appearance.themes[index].light : $settings.value.appearance.themes[index].dark
    }

    private func row(_ slot: Palette.Slot, _ index: Int) -> some View {
        let current = palette(index)
        return HStack(spacing: 8) {
            Text(slot.title).fontWeight(.medium)
            if let warning = warning(slot, current.wrappedValue) {
                Label(warning, systemImage: "exclamationmark.triangle.fill").font(Layout.font(11)).foregroundStyle(tones.waiting)
            }
            Spacer()
            HexColor(title: slot.title, hex: Binding(get: { current.wrappedValue[keyPath: slot.path] }, set: { current.wrappedValue[keyPath: slot.path] = $0 }))
        }
    }

    /// 文字与底色的对比度不足时提示。
    private func warning(_ slot: Palette.Slot, _ palette: Palette) -> String? {
        guard [.text, .secondary, .tertiary, .accentText, .waiting].contains(slot), let ink = Colors.rgb(palette[keyPath: slot.path]),
              let ground = Colors.rgb(palette.ground), let surface = Colors.rgb(palette.surface) else { return nil }
        let ratio = min(Colors.contrast(ink, ground), Colors.contrast(ink, surface))
        return ratio < 4.5 ? L("对比度 \(String(format: "%.1f", ratio))，偏低") : nil
    }

    private func duplicate() {
        var copy = appearance.current
        copy.id = UUID().uuidString
        let base = L("\(appearance.selected.title) 副本")
        var name = base, number = 2
        while appearance.all.contains(where: { $0.title == name }) { name = "\(base) \(number)"; number += 1 }
        copy.name = name
        settings.value.appearance.themes.append(copy)
        settings.value.appearance.theme = copy.id
        settings.value.appearance.accent = nil
    }

    private func remove() {
        settings.value.appearance.themes.removeAll { $0.id == appearance.theme }
        settings.value.appearance.theme = Theme.standard
    }
}

/// 一种工具的图标：取自桌面应用、内置，或自选图片。
private struct IconRow: View {
    var tool: Tool
    @Binding var icons: [String: String]

    private enum Source: Hashable { case desktop, builtIn, custom }
    private var key: String { ToolIcons.key(tool.rawValue) }
    private var source: Source { icons[key].map { $0 == ToolIcons.builtIn ? .builtIn : .custom } ?? .desktop }

    var body: some View {
        LabeledContent {
            HStack(spacing: 8) {
                Select(title: L("\(tool.name) 的图标"), selection: Binding(get: { source }, set: { choose($0) }), width: Layout.control) {
                    Text(ToolIcons.hasDesktopApp(tool.rawValue) ? L("桌面应用的图标") : L("桌面应用（未安装）")).tag(Source.desktop)
                    Text(L("内置图标")).tag(Source.builtIn)
                    Text(source == .custom ? L("自选图片") : L("自选图片…")).tag(Source.custom)
                }
                if source == .custom { Button(L("更换…")) { pick() } }
            }
        } label: {
            HStack(spacing: 9) {
                ToolIcon(app: tool.rawValue, size: 22)
                Text(tool.name)
            }
        }
    }

    private func choose(_ next: Source) {
        switch next {
        case .desktop: icons[key] = nil
        case .builtIn: icons[key] = ToolIcons.builtIn
        case .custom: pick()
        }
    }

    private func pick() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.image, .icns, .application]
        panel.treatsFilePackagesAsDirectories = false
        guard panel.runModal() == .OK, let url = panel.url else { return }
        // 选中应用时取其图标
        let image = url.pathExtension == "app" ? NSWorkspace.shared.icon(forFile: url.path) : NSImage(contentsOf: url)
        if let picture = image.flatMap({ ToolIcons.trimmed($0) }) { icons[key] = picture.png.base64EncodedString() }
    }
}

/// 色板加十六进制输入。
private struct HexColor: View {
    var title: String
    @Binding var hex: String
    @State private var draft: String?
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 6) {
            TextField("", text: Binding(get: { draft ?? hex }, set: { draft = $0 }))
                .labelsHidden().font(.system(size: Layout.points(12), design: .monospaced)).frame(width: Layout.size(96))
                .focused($focused)
                .onSubmit(commit)
                .onChange(of: focused) { if !focused { commit() } }
                .accessibilityLabel(L("\(title) 色值"))
            ColorPicker("", selection: Binding(get: { Color(nsColor: NSColor(hex: hex)) }, set: { hex = NSColor($0).hexText; draft = nil }), supportsOpacity: true)
                .labelsHidden().accessibilityLabel(title)
        }
        .onChange(of: hex) { draft = nil }
    }

    private func commit() {
        if let draft, let color = Colors.components(draft) { hex = Colors.hex((color.r, color.g, color.b), alpha: color.a) }
        draft = nil
    }
}

/// 主题缩略图：左浅右深。
private struct ThemeCard: View {
    var theme: Theme
    var chosen: Bool
    @Environment(\.tones) private var tones

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 0) {
                half(theme.light)
                half(theme.dark)
            }
            .frame(height: 58)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(chosen ? tones.accentText : tones.line, lineWidth: chosen ? 2 : 1))
            Text(theme.title).fontWeight(chosen ? .semibold : .regular).lineLimit(1)
        }
        .contentShape(Rectangle())
    }

    private func half(_ p: Palette) -> some View {
        func color(_ hex: String) -> Color { Color(nsColor: NSColor(hex: hex)) }
        return VStack(alignment: .leading, spacing: 4) {
            RoundedRectangle(cornerRadius: 3).fill(color(p.selection)).frame(width: 24, height: 9)
            VStack(alignment: .leading, spacing: 3) {
                Capsule().fill(color(p.text)).frame(width: 30, height: 3)
                Capsule().fill(color(p.secondary)).frame(width: 20, height: 3)
                Capsule().fill(color(p.accent)).frame(width: 36, height: 4)
            }
            .padding(5).frame(maxWidth: .infinity, alignment: .leading)
            .background(color(p.surface), in: RoundedRectangle(cornerRadius: 4))
        }
        .padding(6)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(color(p.ground))
    }
}
