import SwiftUI
import UniformTypeIdentifiers

// MARK: 部件

/// 数量为一时的单位：英文去掉词尾的 s。
func unitLabel(_ unit: String, _ count: Int) -> String { Language.current == .english && count == 1 && unit.count > 3 && unit.hasSuffix("s") ? String(unit.dropLast()) : unit }

/// 数值：可直接输入，也可逐级增减。单位写在框内，各行右侧对齐。
struct NumberRow: View {
    var title: String
    var note: String?
    @Binding var value: Int
    var range: ClosedRange<Int>
    var step = 1
    var unit: String
    /// 取零时的含义，例如“不限”
    var zero: String?
    @Environment(\.tones) private var tones
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        LabeledContent {
            HStack(spacing: 6) {
                TextField("", value: Binding(get: { value }, set: { set($0) }), format: .number.grouping(.never))
                    .textFieldStyle(.plain).multilineTextAlignment(.trailing).labelsHidden().monospacedDigit()
                    .accessibilityLabel(title)
                let label = value == 0 ? zero ?? unit : unitLabel(unit, value)
                if !label.isEmpty { Text(label).foregroundStyle(.muted).fixedSize() }
                VStack(spacing: 0) {
                    arrow("chevron.up", L("增加\(title)"), value < range.upperBound) { set(value + step) }
                    arrow("chevron.down", L("减少\(title)"), value > range.lowerBound) { set(value - step) }
                }
            }
            .font(Layout.font(12))
            .padding(.leading, 12).padding(.trailing, 5)
            .frame(width: Layout.size(Layout.control), height: Layout.size(26))
            .background(tones.inner.fill(tones.fill))
            .opacity(enabled ? 1 : 0.45)
        } label: {
            Text(title)
            if let note { Text(note) }
        }
    }

    private func set(_ next: Int) { value = min(max(next, range.lowerBound), range.upperBound) }

    private func arrow(_ symbol: String, _ label: String, _ possible: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) { Image(systemName: symbol).font(Layout.font(7, .bold)).foregroundStyle(.muted).frame(width: Layout.size(16), height: Layout.size(11)).contentShape(Rectangle()) }
            .buttonStyle(.plain).buttonRepeatBehavior(.enabled).disabled(!possible).accessibilityLabel(label)
    }
}

/// 停止输入片刻、移开焦点或离开页面后才生效的文字。逐字生效会使会话在输入途中时隐时现。
private struct SettledText: ViewModifier {
    @Binding var draft: String?
    var commit: (String) -> Void
    @FocusState private var focused: Bool

    func body(content: Content) -> some View {
        content
            .focused($focused)
            .onChange(of: focused) { if !focused { settle() } }
            .onDisappear(perform: settle)
            .task(id: draft) {
                guard draft != nil, (try? await Task.sleep(for: .seconds(1))) != nil else { return }
                settle()
            }
    }

    private func settle() {
        guard let text = draft else { return }
        draft = nil
        commit(text)
    }
}

/// 每行一个的名称列表。
private struct NamesRow: View {
    @Environment(\.tones) private var tones
    var title: String
    var note: String
    @Binding var names: [String]
    @State private var draft: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            RowTitle(label: Group { Text(title); Text(note) })
            TextEditor(text: Binding(get: { draft ?? names.joined(separator: "\n") }, set: { draft = $0 }))
                .modifier(SettledText(draft: $draft) { names = $0.isEmpty ? [] : $0.components(separatedBy: "\n") })
                .font(Layout.font(12))
                .frame(height: Layout.size(54))
                .padding(.horizontal, 7).padding(.vertical, 8)
                .scrollContentBackground(.hidden)
                .background(tones.inner.fill(tones.fill))
                .accessibilityLabel(title)
        }
    }
}

/// 可选择、可调整顺序的项目。
struct OrderedItems<Item: Hashable & Identifiable>: View {
    var all: [Item]
    @Binding var chosen: [Item]
    var minimum = 0
    var title: (Item) -> String

    var body: some View {
        ForEach(Array(chosen.enumerated()), id: \.element) { index, item in
            HStack(spacing: 8) {
                Text(title(item)).fontWeight(.medium)
                Spacer()
                Button { chosen.swapAt(index, index - 1) } label: { Image(systemName: "chevron.up").font(Layout.font(10, .medium)) }
                    .buttonStyle(QuietButtonStyle(padding: 2)).disabled(index == 0).help(L("上移")).accessibilityLabel(L("上移\(title(item))"))
                Button { chosen.swapAt(index, index + 1) } label: { Image(systemName: "chevron.down").font(Layout.font(10, .medium)) }
                    .buttonStyle(QuietButtonStyle(padding: 2)).disabled(index == chosen.count - 1).help(L("下移")).accessibilityLabel(L("下移\(title(item))"))
                Toggle(title(item), isOn: Binding(get: { true }, set: { _ in if chosen.count > minimum { chosen.remove(at: index) } }))
                    .labelsHidden().toggleStyle(.switch).controlSize(.small).disabled(chosen.count <= minimum)
            }
        }
        ForEach(all.filter { !chosen.contains($0) }) { item in
            HStack(spacing: 8) {
                Text(title(item)).foregroundStyle(.muted)
                Spacer()
                Toggle(title(item), isOn: Binding(get: { false }, set: { _ in chosen.append(item) })).labelsHidden().toggleStyle(.switch).controlSize(.small)
            }
        }
    }
}

private struct Note: View {
    var text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(text).font(Layout.font(11)).foregroundStyle(.muted).frame(maxWidth: .infinity, alignment: .leading) }
}

// MARK: 菜单栏与面板

struct MenuBarSettings: View {
    @ObservedObject var settings: SettingsStore

    var body: some View {
        ThemedForm {
            Section {
                OrderedItems(all: AppSettings.MenuItem.allCases, chosen: $settings.value.menuBar.items) { $0.title }
            } header: { Text(L("显示的项目与顺序")) } footer: { Note(L("“等待处理的会话”仅在有会话等待时出现。显示 CPU、内存或 GPU 时，会按性能页设定的间隔持续采样。")) }
            Section {
                ChoiceRow(L("样式"), selection: $settings.value.menuBar.style, [Choice(value: .iconAndValue, title: L("图标与数值")), Choice(value: .valueOnly, title: L("仅数值"))])
                Toggle(L("数量为零时隐藏该项目"), isOn: $settings.value.menuBar.hideZero)
            }
            if settings.value.menuBar.style == .iconAndValue {
                Section {
                    ForEach(settings.value.menuBar.items) { SymbolRow(item: $0, options: $settings.value.menuBar) }
                } header: { Text(L("图标")) } footer: { Note(L("可填写任意 SF Symbols 图标的名称，在 Apple 的“SF Symbols”应用中可以查到。")) }
            }
        }
    }
}

/// 菜单栏中一个项目的图标：从常用的中选取，或填写名称。
private struct SymbolRow: View {
    var item: AppSettings.MenuItem
    @Binding var options: AppSettings.MenuBar
    @State private var choosing = false
    @State private var draft = ""
    @Environment(\.tones) private var tones

    private static let common = [
        "exclamationmark.bubble.fill", "exclamationmark.triangle.fill", "bell.fill", "hand.raised.fill", "questionmark.bubble.fill", "bubble.left", "bubble.left.fill", "bubble.left.and.bubble.right",
        "text.bubble", "terminal", "apple.terminal", "chevron.left.forwardslash.chevron.right", "arrow.triangle.branch", "point.3.connected.trianglepath.dotted", "person.2", "person.3.fill", "square.stack.3d.up", "square.stack.3d.up.fill",
        "circle.grid.3x3.fill", "sparkles", "bolt.fill", "wand.and.stars", "hammer", "gearshape", "cpu", "cpu.fill", "memorychip", "memorychip.fill", "cube", "cube.fill", "display", "gauge.with.dots.needle.50percent",
        "flame", "dollarsign.circle", "creditcard", "chart.bar", "chart.bar.fill", "sum", "number", "cloud", "leaf", "moon.stars", "star.fill", "heart.fill",
    ]
    private var current: String { MenuBarImage.symbol(of: item, options) }

    var body: some View {
        LabeledContent(item.title) {
            HStack(spacing: 8) {
                if options.symbols[item.rawValue] != nil { Button(L("恢复默认")) { options.symbols[item.rawValue] = nil } }
                Button { draft = current; choosing = true } label: {
                    Group { if current.isEmpty { Text(L("无")) } else { Image(systemName: current) } }.frame(minWidth: Layout.size(22))
                }
                .accessibilityLabel(L("更换“\(item.title)”的图标"))
                .popover(isPresented: $choosing) { picker }
            }
        }
    }

    private var picker: some View {
        VStack(alignment: .leading, spacing: 12) {
            LazyVGrid(columns: Array(repeating: GridItem(.fixed(30), spacing: 4), count: 8), spacing: 4) {
                ForEach(Self.common.filter(MenuBarImage.exists), id: \.self) { name in
                    Button { choose(name) } label: {
                        Image(systemName: name).font(.system(size: 14)).foregroundStyle(tones.text).frame(width: 30, height: 30)
                            .background(tones.inner.fill(name == current ? tones.selection : .clear)).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).help(name).accessibilityLabel(name).accessibilityAddTraits(name == current ? .isSelected : [])
                }
            }
            HStack {
                TextField(L("图标名称"), text: $draft).textFieldStyle(.roundedBorder).onSubmit { if MenuBarImage.exists(draft) { choose(draft) } }
                Button(L("使用")) { choose(draft) }.disabled(!MenuBarImage.exists(draft))
            }
        }
        .padding(14).frame(width: 300)
    }

    private func choose(_ name: String) {
        options.symbols[item.rawValue] = name == item.symbol ? nil : name
        choosing = false
    }
}

struct PanelSettings: View {
    @ObservedObject var settings: SettingsStore

    var body: some View {
        ThemedForm {
            Section(L("显示的页面与顺序")) {
                OrderedItems(all: AppSettings.Page.allCases, chosen: $settings.value.panel.pages, minimum: 1) { $0.title }
                ChoiceRow(L("打开面板时显示"), selection: Binding(get: { settings.value.panel.openingPage.flatMap { settings.value.panel.pages.contains($0) ? $0 : nil } }, set: { settings.value.panel.openingPage = $0 }),
                          [Choice(value: nil, title: L("上次所在的页面"))] + settings.value.panel.pages.map { Choice(value: $0, title: $0.title) })
            }
            Section {
                Toggle(isOn: $settings.value.sessions.showToday) {
                    Text(L("标题旁显示今日用量"))
                    Text(L("显示哪几项，在“用量”页选择。"))
                }
            }
            Section {
                let fonts = $settings.value.panel.fonts, value = settings.value.panel.fonts, preset = AppSettings.TextSize.allCases.first { $0.fonts == value }
                ChoiceRow(L("文字大小"), selection: Binding<AppSettings.TextSize?>(get: { preset }, set: { if let next = $0 { settings.value.panel.fonts = next.fonts } }),
                          AppSettings.TextSize.allCases.map { Choice(value: $0, title: $0.title) } + (preset == nil ? [Choice(value: nil, title: L("自定义"))] : []))
                NumberRow(title: L("正文"), note: L("会话与模型的名称、列表中的数值等。"), value: fonts.body, range: 11...26, unit: L("点"))
                NumberRow(title: L("标签与说明"), value: fonts.note, range: 10...24, unit: L("点"))
                NumberRow(title: L("合计数值"), note: L("Tokens、费用、CPU、内存等合计。"), value: fonts.figure, range: 13...40, unit: L("点"))
            } header: { Text(L("文字")) } footer: { Note(L("只改变文字，不改变面板宽度、图标与窗口大小。用量统计与设置窗口使用相同的字号。")) }
            Section(L("尺寸")) {
                let minimum = max(420, Layout.minimumWidth(settings.value.panel.fonts))
                NumberRow(title: L("面板宽度"), value: Binding(get: { max(settings.value.panel.width, minimum) }, set: { settings.value.panel.width = $0 }), range: minimum...1200, step: 20, unit: L("点"))
                NumberRow(title: L("列表最大高度"), note: L("屏幕较小时自动缩减。"), value: $settings.value.panel.maximumHeight, range: 240...1600, step: 40, unit: L("点"))
            }
            Section(L("刷新")) {
                NumberRow(title: L("会话刷新间隔"), value: $settings.value.panel.refreshSeconds, range: 1...60, unit: L("秒"))
            }
        }
    }
}

// MARK: 会话

struct SessionSettings: View {
    @ObservedObject var settings: SettingsStore
    @State private var folder: String?
    @State private var found = CoreSource.found()

    var body: some View {
        let sessions = $settings.value.sessions, tools = $settings.value.tools
        ThemedForm {
            Section(L("列表")) {
                ChoiceRow(L("排序依据"), selection: sessions.order, AppSettings.SessionOrder.allCases, \.title)
                Toggle(L("显示空闲的会话"), isOn: sessions.showIdle)
                Toggle(L("默认展开 workflow"), isOn: sessions.expandWorkflows)
                Toggle(L("点按会话时在对应应用中打开"), isOn: sessions.openOnClick)
                NumberRow(title: L("标明没有新输出的代理"), note: L("超过此时长没有新输出时标明。"), value: sessions.quietMinutes, range: 0...1440, unit: L("分钟"), zero: L("不标明"))
            }
            Section(L("显示的内容")) {
                Toggle(L("代理合计"), isOn: sessions.showSummary)
                Toggle(L("模型"), isOn: sessions.showModel)
                Toggle(L("effort"), isOn: sessions.showEffort)
                Toggle(L("时长与状态"), isOn: sessions.showTime)
                Toggle(L("Ultracode 与工具标签"), isOn: sessions.showTags)
                Toggle(L("后台命令数"), isOn: sessions.showCommands)
                Toggle(isOn: sessions.showCloud) {
                    Text(L("派出的云端会话"))
                    Text(L("名称与状态取自 Claude 桌面应用的缓存，可能稍有延迟；点按可在浏览器中打开。"))
                }
            }
            Section {
                NamesRow(title: L("隐藏的会话"), note: L("每行一个。名称包含所填文字的会话不显示、不计数，也不提醒。"), names: sessions.hidden)
            }
            Section {
                Toggle(Tool.claude.name, isOn: tools.claude)
                LabeledContent(L("Claude Code 数据目录")) {
                    TextField("", text: Binding(get: { folder ?? settings.value.tools.claudeFolder }, set: { folder = $0 }), prompt: Text("~/.claude")).labelsHidden().frame(width: Layout.size(200))
                        .accessibilityLabel(L("Claude Code 数据目录"))
                        .modifier(SettledText(draft: $folder) { settings.value.tools.claudeFolder = $0.trimmingCharacters(in: .whitespaces) })
                    Button(L("选择…")) { if let path = FolderPanel.choose() { settings.value.tools.claudeFolder = path } }
                }
                .disabled(!settings.value.tools.claude)
                Toggle(Tool.codex.name, isOn: tools.codex)
                Toggle(Tool.antigravity.name, isOn: tools.antigravity)
                ForEach(found, id: \.self) { tool in Toggle(tool.name, isOn: tools[dynamicMember: AppSettings.Tools.isOn(tool)]) }
            } header: { Text(L("工具")) } footer: {
                let others = Tool.shared.filter { !found.contains($0) }.map(\.name)
                Note(L("目录留空时使用默认位置，其他工具的目录自动识别。只读取，不修改其中任何内容。") + (others.isEmpty ? "" : (Language.current == .english ? " " : "") + L("用过后自动列出：\(others.joined(separator: L("、")))。")))
            }
        }
    }
}

@MainActor
private enum FolderPanel {
    static func choose() -> String? {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.showsHiddenFiles = true
        return panel.runModal() == .OK ? panel.url?.path : nil
    }
}

// MARK: 提醒

struct AlertSettings: View {
    @Environment(\.tones) private var tones
    @ObservedObject var settings: SettingsStore
    @ObservedObject var notifier: Notifier

    var body: some View {
        let alerts = $settings.value.alerts
        ThemedForm {
            if notifier.denied {
                Section {
                    HStack {
                        Label(L("系统未允许 Sessions Helper 发送通知"), systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting)
                        Spacer()
                        Button(L("打开系统设置"), action: Notifier.openSystemSettings)
                    }
                }
            }
            Section(L("需要操作")) {
                Toggle(L("会话提问时"), isOn: alerts.question)
                Toggle(L("会话请求授权时"), isOn: alerts.permission)
                NumberRow(title: L("等待多久后提醒"), value: alerts.waitingDelay, range: 0...600, unit: L("秒"), zero: L("立即"))
                NumberRow(title: L("未处理时再次提醒"), value: alerts.repeatMinutes, range: 0...1440, unit: L("分钟"), zero: L("不重复"))
                SoundRow(sound: alerts.waitingSound)
            }
            Section(L("运行情况")) {
                Toggle(isOn: alerts.finished) {
                    Text(L("会话运行结束时"))
                    Text(L("回复、代理与后台命令全部结束。正在监听端口的服务不计在内。"))
                }
                Toggle(L("回复结束即提醒，不等待后台命令"), isOn: alerts.finishedIgnoresCommands).disabled(!settings.value.alerts.finished)
                NumberRow(title: L("运行多久以上才提醒"), value: alerts.minimumRunMinutes, range: 0...1440, unit: L("分钟"), zero: L("不限"))
                    .disabled(!settings.value.alerts.finished)
                Toggle(L("workflow 结束时"), isOn: alerts.workflowFinished)
                Toggle(isOn: alerts.limited) {
                    Text(L("代理受限停下时"))
                    Text(L("多为达到用量上限。"))
                }
                Toggle(isOn: alerts.quiet) {
                    Text(L("代理长时间没有新输出时"))
                    Text(settings.value.sessions.quietMinutes == 0 ? L("“会话”页设为不标明，因此不会提醒。") : L("时长在“会话”页设定，目前为 \(settings.value.sessions.quietMinutes) 分钟。")).containerValue(\.staysVisible, true)
                }
                .disabled(settings.value.sessions.quietMinutes == 0)
                SoundRow(sound: alerts.finishedSound)
            }
            Section {
                SoundRow(title: L("性能预警与干预的提示音"), sound: alerts.performanceSound)
            } footer: { Note(L("哪些情况需要预警，在“性能与干预”页设定。“系统默认”以外的提示音由本应用播放，不受专注模式影响。")) }
            Section(L("免打扰")) {
                Toggle(L("对应应用在前台时不提醒"), isOn: alerts.skipWhenFrontmost)
                Toggle(L("按时段免打扰"), isOn: alerts.quietHours)
                if settings.value.alerts.quietHours {
                    TimeRow(title: L("开始"), minutes: alerts.quietFrom)
                    TimeRow(title: L("结束"), minutes: alerts.quietTo)
                    Toggle(L("内存告急与自动干预仍然通知"), isOn: alerts.urgentInQuietHours)
                }
                NamesRow(title: L("静音的会话"), note: L("每行一个。名称包含所填文字的会话不发出提醒。"), names: alerts.muted)
            }
        }
        .onAppear(perform: notifier.refreshPermission)
    }
}

private struct SoundRow: View {
    var title = L("提示音")
    @Binding var sound: String

    var body: some View {
        LabeledContent(title) {
            HStack {
                Button { Notifier.play(sound) } label: { Image(systemName: "play.fill").font(Layout.font(10)) }
                    .buttonStyle(QuietButtonStyle(padding: 2)).disabled(sound.isEmpty || sound == "default").help(L("试听")).accessibilityLabel(L("试听"))
                Select(title: title, selection: $sound, width: Layout.control,
                       choices: [Choice(value: "default", title: L("系统默认")), Choice(value: "", title: L("无"))] + Notifier.systemSounds.enumerated().map { Choice(value: $1, title: $1, divides: $0 == 0) })
            }
        }
    }
}

private struct TimeRow: View {
    var title: String
    @Binding var minutes: Int

    var body: some View {
        LabeledContent(title) {
            DatePicker(title, selection: Binding(
                get: { Calendar.current.date(byAdding: .minute, value: minutes, to: Calendar.current.startOfDay(for: Date())) ?? Date() },
                set: { let c = Calendar.current.dateComponents([.hour, .minute], from: $0); minutes = (c.hour ?? 0) * 60 + (c.minute ?? 0) }
            ), displayedComponents: .hourAndMinute).labelsHidden()
        }
    }
}

// MARK: 性能与干预

struct WatchSettings: View {
    @ObservedObject var settings: SettingsStore
    @ObservedObject var notifier: Notifier

    private typealias Response = AppSettings.Response
    private let installed = Int(ProcessInfo.processInfo.physicalMemory >> 30)

    var body: some View {
        let watch = $settings.value.watch, value = settings.value.watch
        ThemedForm {
            Section {
                ChoiceRow(L("自动干预"), selection: Binding<AppSettings.Preset?>(get: { .current(value) }, set: { $0?.apply(to: &settings.value.watch) }),
                          AppSettings.Preset.allCases.map { Choice(value: $0, title: $0.title) } + (AppSettings.Preset.current(value) == nil ? [Choice(value: nil, title: L("自定义"))] : []))
                if notifier.denied, AppSettings.Preset.current(value) != .notify {
                    LabeledContent {
                        Button(L("打开系统设置"), action: Notifier.openSystemSettings)
                    } label: {
                        Text(L("系统设置中禁止了通知"))
                        Text(L("自动干预仍会进行，但不会通知；菜单栏会标明已暂停的进程。")).containerValue(\.staysVisible, true)
                    }
                }
            } footer: {
                Note(L("快捷设置，会改写以下各项的处理方式；也可逐项调整。干预仅涉及 Claude Code 会话执行的命令，不涉及会话自身、MCP 服务和其他应用；Codex、Antigravity 与已关闭的会话只提醒。暂停与结束均会通知，并记入性能页。结束进程会丢失其未保存的结果。"))
            }
            Section(L("内存持续增长（疑似泄漏）")) {
                response(watch.leak, [.ignore, .notify, .pause, .terminate])
                Group {
                    NumberRow(title: L("观察时长"), value: watch.leakMinutes, range: 1...240, unit: L("分钟"))
                    NumberRow(title: L("增长超过"), value: watch.leakGrowthMB, range: 64...1_048_576, step: 256, unit: "MB")
                    NumberRow(title: L("且增幅超过"), value: watch.leakGrowthPercent, range: 0...1000, step: 10, unit: "%")
                    Toggle(isOn: watch.leakOnlyWhenTight) {
                        Text(L("仅在必要时干预"))
                        Text(L("系统内存吃紧、超过上限，或即将用尽时才干预；关闭后，一经发现即干预。"))
                    }
                    if value.leakOnlyWhenTight {
                        NumberRow(title: L("预计多久内用尽时视为必要"), value: watch.leakExhaustMinutes, range: 1...1440, unit: L("分钟"))
                    }
                }
                .disabled(value.leak == .ignore)
            }
            Section(L("残留进程")) {
                response(watch.leftover, [.ignore, .notify, .pause, .terminate])
                Group {
                    NumberRow(title: L("闲置超过"), note: L("父进程已退出，且连同下级进程几乎不占用 CPU 与 GPU。正在监听端口的服务除外。"), value: watch.leftoverMinutes, range: 1...1440, unit: L("分钟"))
                    NumberRow(title: L("同名进程合计占用超过"), value: watch.leftoverMB, range: 16...1_048_576, step: 256, unit: "MB")
                    Toggle(L("仅在内存吃紧或超过上限时干预"), isOn: watch.leftoverOnlyWhenTight)
                }
                .disabled(value.leftover == .ignore)
            }
            Section {
                NumberRow(title: L("全部会话合计"), value: watch.totalLimitGB, range: 0...2048, unit: "GB", zero: L("不限"))
                NumberRow(title: L("单个会话"), value: watch.sessionLimitGB, range: 0...2048, unit: "GB", zero: L("不限"))
                response(watch.sessionLimit, [.notify, .pause, .terminate], title: L("单个会话超过上限时")).disabled(value.sessionLimitGB == 0)
            } header: { Text(L("内存上限")) } footer: { Note(L("本机内存为 \(installed) GB。合计超过上限时，按上面两节的设置处理残留进程与持续增长的进程。")) }
            Section(L("系统内存告急")) {
                response(watch.shortage, [.ignore, .notify, .pause, .terminate])
                NumberRow(title: L("只处理占用超过此值的进程"), value: watch.criticalMinimumMB, range: 64...1_048_576, step: 512, unit: "MB").disabled(!value.shortage.intervenes)
            }
            Section(L("处理器空转")) {
                response(watch.cpu, [.ignore, .notify, .pause, .terminate])
                NumberRow(title: L("占用一个核心的比例超过"), note: L("启动进程的命令已经结束，进程仍占用处理器，且没有写入文件。会话正在执行的编译、测试等命令不在此列。"), value: watch.cpuPercent, range: 10...100, step: 5, unit: "%").disabled(value.cpu == .ignore)
                NumberRow(title: L("持续"), value: watch.cpuMinutes, range: 1...240, unit: L("分钟")).disabled(value.cpu == .ignore)
            }
            Section(L("图形处理器持续占满")) {
                response(watch.gpu, [.ignore, .notify, .pause, .terminate])
                NumberRow(title: L("占用超过"), value: watch.gpuPercent, range: 10...100, step: 5, unit: "%").disabled(value.gpu == .ignore)
                NumberRow(title: L("持续"), value: watch.gpuMinutes, range: 1...240, unit: L("分钟")).disabled(value.gpu == .ignore)
            }
            Section(L("限制与例外")) {
                NumberRow(title: L("结束前的等待时间"), note: L("其间进程处于暂停状态，可选择继续运行；期满时内存已不再吃紧的，不结束。"), value: watch.graceSeconds, range: 0...300, step: 5, unit: L("秒"), zero: L("立即"))
                LabeledContent {
                } label: {
                    Text(L("正在监听端口的服务"))
                    Text(L("至多暂停，除非其自身的内存持续增长。")).containerValue(\.staysVisible, true)
                }
                NumberRow(title: L("半小时内最多暂停"), value: watch.maximumPauses, range: 0...100, unit: L("次"))
                NumberRow(title: L("半小时内最多结束"), value: watch.maximumTerminations, range: 0...100, unit: L("次"))
                NamesRow(title: L("不干预的进程"), note: L("每行一个。名称包含所填文字的进程只提醒、不干预。"), names: watch.protectedProcesses)
                NamesRow(title: L("不干预的会话"), note: L("每行一个。名称包含所填文字的会话只提醒、不干预。"), names: watch.protectedSessions)
            }
            Section(L("采样与记录")) {
                NumberRow(title: L("采样间隔"), value: watch.sampleSeconds, range: 1...300, unit: L("秒"))
                NumberRow(title: L("性能页打开时的采样间隔"), value: watch.openSampleSeconds, range: 1...60, unit: L("秒"))
                NumberRow(title: L("性能页保留的干预记录"), value: watch.logCount, range: 10...10_000, step: 10, unit: L("条", "记录"))
            }
        }
    }

    private func response(_ value: Binding<AppSettings.Response>, _ choices: [AppSettings.Response], title: String = L("处理方式")) -> some View {
        ChoiceRow(title, selection: value, choices, \.title)
    }
}

// MARK: 备份

struct BackupSettings: View {
    @Environment(\.tones) private var tones
    @ObservedObject var settings: SettingsStore
    @ObservedObject var backup: BackupModel
    @State private var restoring: Backup.Item?

    private func shown(_ date: Date, _ time: Date.FormatStyle.TimeStyle) -> String { date.formatted(Date.FormatStyle(date: .abbreviated, time: time, locale: Language.current.locale)) }

    var body: some View {
        let options = $settings.value.backups, value = settings.value.backups
        ThemedForm {
            Section {
                ChoiceRow(L("自动备份"), selection: options.schedule, AppSettings.BackupSchedule.allCases, \.title)
                LabeledContent(L("位置")) {
                    HStack {
                        Text(value.folder.isEmpty ? L("iCloud 云盘 › SessionHelper") : value.folder).lineLimit(1).truncationMode(.middle).foregroundStyle(.muted)
                        Button(L("更改…")) { if let path = FolderPanel.choose() { settings.value.backups.folder = path } }
                        if !value.folder.isEmpty { Button(L("改用 iCloud")) { settings.value.backups.folder = "" } }
                    }
                }
                NumberRow(title: L("保留最近"), note: L("更早的备份将被删除，仅限本机建立的。"), value: options.keep, range: 1...365, unit: L("份"))
            } footer: { Note(L("首次访问 iCloud 云盘时，系统会请求授权。上传由系统完成。")) }
            Section(L("备份的内容")) {
                Toggle(L("设置"), isOn: options.settings)
                Toggle(L("用量数据与模型定价"), isOn: options.usage)
                Toggle(L("干预记录"), isOn: options.history)
            }
            Section {
                HStack {
                    Button(L("立即备份")) { Task { await backup.create() } }
                        .disabled(backup.working || !(value.settings || value.usage || value.history))
                    if backup.working { ProgressView().controlSize(.small) }
                    Spacer()
                    if let last = backup.lastBackup { Text(L("上次备份：\(shown(last, .shortened))")).foregroundStyle(.muted) }
                    Button(L("打开文件夹")) { backup.revealFolder() }
                }
                if let message = backup.message {
                    Label(message, systemImage: backup.failed ? "exclamationmark.triangle.fill" : "checkmark.circle").foregroundStyle(backup.failed ? tones.waiting : tones.secondary)
                }
            }
            Section(L("已有的备份")) {
                if backup.items.isEmpty { Text(backup.unreadable ? L("无法读取备份文件夹") : L("暂无备份")).foregroundStyle(.muted) }
                ForEach(backup.items) { item in
                    HStack {
                        Text(shown(item.date, .standard))
                        if !backup.isLocal(item) { Badge(text: item.machine ?? "") }
                        Text(item.remote ? L("尚在 iCloud 中") : PerformanceFormat.memory(item.size)).foregroundStyle(.muted)
                        Spacer()
                        Button(L("恢复…")) { restoring = item }.disabled(backup.working)
                    }
                }
            }
        }
        .task(id: value.folder) { await backup.refresh() }
        .alert(L("恢复此备份？"), isPresented: Binding(get: { restoring != nil }, set: { if !$0 { restoring = nil } }), presenting: restoring) { item in
            Button(L("恢复并重新启动")) { Task { await backup.restore(item) } }
            Button(L("取消"), role: .cancel) {}
        } message: { item in
            let date = shown(item.date, .shortened)
            Text(backup.isLocal(item) ? L("将以 \(date) 的备份替换现有的设置、用量数据与干预记录，并重新启动 Sessions Helper。现有的数据与设置会保留在数据文件夹的“恢复前”文件夹中。")
                 : L("将以“\(item.machine ?? "")”于 \(date) 的备份替换现有的设置、用量数据与干预记录，并重新启动 Sessions Helper。现有的数据与设置会保留在数据文件夹的“恢复前”文件夹中。"))
        }
    }
}

// MARK: 通用

struct GeneralSettings: View {
    @Environment(\.tones) private var tones
    @ObservedObject var settings: SettingsStore
    @ObservedObject var navigation: Navigation
    @ObservedObject var updates: UpdateModel
    let usage: UsageStore
    @StateObject private var login = LoginItem()
    @State private var resetting = false

    var body: some View {
        ThemedForm {
            Section(L("启动")) {
                Toggle(L("登录时打开"), isOn: Binding(get: { login.enabled }, set: login.set))
                if let message = login.message { Text(message).foregroundStyle(tones.waiting) }
            }
            UpdateSection(settings: settings, updates: updates)
            Section {
                HStack {
                    Button(L("导出…"), action: export)
                    Button(L("导入…"), action: load)
                    Spacer()
                    Button(L("恢复默认设置…")) { resetting = true }
                }
                if let notice = navigation.notice { Text(notice).foregroundStyle(.muted) }
            } header: { Text(L("设置文件")) } footer: { Note(L("包含本应用与用量统计的全部设置，不含用量数据。")) }
            Section(L("数据")) {
                LabeledContent(L("数据文件夹")) {
                    Button(L("打开")) { NSWorkspace.shared.open(URL(fileURLWithPath: UsageStore.folder)) }
                }
            }
            Section(L("关于")) {
                LabeledContent(L("版本"), value: updates.current.isEmpty ? "—" : updates.current)
                LabeledContent(L("许可"), value: L("Apache License 2.0。用量统计移植自 cc-switch（MIT）"))
            }
        }
        .onAppear(perform: login.refresh)
        .alert(L("恢复默认设置？"), isPresented: $resetting) {
            Button(L("恢复默认"), role: .destructive) {
                settings.value = AppSettings()
                // 保留天数不随之恢复：缩短它会清除较早的请求明细。
                let retained = usage.settings.retainDays
                usage.settings = UsageSettings()
                usage.settings.retainDays = retained
                navigation.notice = L("已恢复默认设置")
            }
            Button(L("取消"), role: .cancel) {}
        } message: { Text(L("本应用与用量统计的设置将恢复为初始值，请求明细的保留天数除外。用量数据、定价与备份不受影响。")) }
        .alert(L("更新并恢复已暂停的进程？"), isPresented: $updates.confirming) {
            Button(L("立即更新")) { Task { await updates.update(resuming: true) } }
            Button(L("取消"), role: .cancel) {}
        } message: { Text(L("更新须重新启动 Sessions Helper，由它暂停的进程将随之继续运行，之后重新开始监测。")) }
    }

    private func export() {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = L("Sessions Helper 设置.json")
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            try settings.export(usage: usage.settings).write(to: url)
            navigation.notice = L("已导出")
        } catch {
            navigation.notice = L("导出失败：\(error.localizedDescription)")
        }
    }

    private func load() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let notes = (try? Data(contentsOf: url)).flatMap { settings.load($0, usage: usage) }
        navigation.notice = notes.map { ([L("已导入")] + $0).joined(separator: "\n") } ?? L("无法导入：不是 Sessions Helper 的设置文件")
    }
}

/// 更新的方式、检查的结果与更新内容。
private struct UpdateSection: View {
    @Environment(\.tones) private var tones
    @ObservedObject var settings: SettingsStore
    @ObservedObject var updates: UpdateModel

    private var openPage: some View { Button(L("打开下载页")) { NSWorkspace.shared.open(UpdateFeed.page) }.fixedSize() }

    private var status: String {
        switch updates.phase {
        case .checking: return L("正在检查…")
        case .downloading(let part): return L("正在下载…") + " \(Int(part * 100))%"
        case .installing: return L("正在安装…")
        case .idle: return updates.available.map { L("\($0.version) 可用") } ?? (updates.record.checked == nil ? L("尚未检查更新") : L("已是最新版本"))
        }
    }

    var body: some View {
        let idle = updates.phase == .idle
        Section {
            ChoiceRow(L("自动更新"), selection: $settings.value.updates.mode, AppSettings.UpdateMode.allCases, \.title)
            if settings.value.updates.mode == .install, let obstacle = updates.obstacle { Text(obstacle.text).foregroundStyle(.muted) }
            LabeledContent {
                HStack(spacing: 8) {
                    BusyButton(L("检查更新"), busy: updates.phase == .checking) { Task { await updates.check() } }.disabled(!idle)
                    if updates.available != nil {
                        if updates.obstacle != nil { openPage } else { Button(L("立即更新")) { Task { await updates.update() } }.buttonStyle(PrimaryButtonStyle()).disabled(!idle) }
                    }
                }
                .fixedSize()
            } label: {
                Text(status).monospacedDigit()
                if let checked = updates.record.checked {
                    Text(L("上次检查：\(checked.formatted(Date.FormatStyle(date: .abbreviated, time: .shortened, locale: Language.current.locale)))")).containerValue(\.staysVisible, true)
                }
                if idle, updates.installsItself, updates.problem == nil { Text(L("将在空闲时自动安装。")).containerValue(\.staysVisible, true) }
            }
            if let problem = updates.problem {
                HStack(spacing: 12) {
                    Label(L("未能更新：\(problem.text)"), systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting)
                    Spacer(minLength: 0)
                    if updates.givesUp, updates.available != nil, updates.obstacle == nil { openPage }
                }
            }
            if !updates.notes.isEmpty {
                VStack(alignment: .leading, spacing: 5) {
                    Text(L("更新内容")).fontWeight(.medium)
                    ForEach(Array(updates.notes.enumerated()), id: \.offset) { _, line in
                        HStack(alignment: .firstTextBaseline, spacing: 6) { Text(verbatim: "•"); Text(verbatim: line) }.foregroundStyle(.muted)
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
                .padding(.vertical, 3)
            }
        } header: { Text(L("更新")) } footer: {
            Note(L("自动安装时，等到没有打开的面板与窗口、没有已暂停的进程，再更换应用并重新启动。版本信息与安装包取自 sakimizuki.accr.cc，下载过慢时另从 GitHub 取得安装包；不发送任何数据。"))
        }
    }
}
