import SwiftUI
import UniformTypeIdentifiers

enum SettingsPage: String, CaseIterable, Identifiable {
    case theme, menuBar, panel, sessions, alerts, performance, usage, backup, general

    var id: String { rawValue }

    var title: String {
        switch self {
        case .theme: return "主题"
        case .menuBar: return "菜单栏"
        case .panel: return "面板"
        case .sessions: return "会话"
        case .alerts: return "提醒"
        case .performance: return "性能与干预"
        case .usage: return "用量统计"
        case .backup: return "备份"
        case .general: return "通用"
        }
    }

    var symbol: String {
        switch self {
        case .theme: return "paintpalette"
        case .menuBar: return "menubar.rectangle"
        case .panel: return "macwindow"
        case .sessions: return "bubble.left"
        case .alerts: return "bell"
        case .performance: return "gauge.with.dots.needle.67percent"
        case .usage: return "chart.bar"
        case .backup: return "icloud"
        case .general: return "gearshape"
        }
    }
}

struct SettingsView: View {
    let app: AppModel
    @ObservedObject private var settings: SettingsStore
    @AppStorage("settingsPage") private var page = SettingsPage.theme
    @Namespace private var space
    @Environment(\.tones) private var tones

    init(app: AppModel) {
        self.app = app
        settings = app.settings
    }

    var body: some View {
        HStack(spacing: 0) {
            VStack(spacing: 2) {
                ForEach(SettingsPage.allCases) { item in
                    Button { page = item } label: {
                        Label { Text(item.title) } icon: { Image(systemName: item.symbol).frame(width: Layout.size(18)) }
                            .fontWeight(page == item ? .semibold : .regular)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 10).frame(height: Layout.size(28))
                            .slideAnchor(item, in: space)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(page == item ? .isSelected : [])
                }
                Spacer()
            }
            .slideHighlight(page, among: SettingsPage.allCases, in: space, corner: max(3, tones.corner - 1))
            .padding(10)
            .frame(width: Layout.size(168))
            Rule(vertical: true)
            detail.frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder private var detail: some View {
        switch page {
        case .theme: ThemeSettings(settings: settings)
        case .menuBar: MenuBarSettings(settings: settings)
        case .panel: PanelSettings(settings: settings)
        case .sessions: SessionSettings(settings: settings)
        case .alerts: AlertSettings(settings: settings, notifier: app.notifier)
        case .performance: WatchSettings(settings: settings, notifier: app.notifier)
        case .usage: UsageSettingsView(store: app.usage) { app.openPricing() }
        case .backup: BackupSettings(settings: settings, backup: app.backup)
        case .general: GeneralSettings(settings: settings, usage: app.usage)
        }
    }
}

// MARK: 部件

/// 数值：可直接输入，也可逐级增减。
struct NumberRow: View {
    var title: String
    var note: String?
    @Binding var value: Int
    var range: ClosedRange<Int>
    var step = 1
    var unit: String
    /// 取零时的含义，例如“不限”
    var zero: String?

    var body: some View {
        LabeledContent {
            HStack(spacing: 6) {
                TextField("", value: Binding(get: { value }, set: { value = min(max($0, range.lowerBound), range.upperBound) }), format: .number.grouping(.never))
                    .textFieldStyle(.roundedBorder).multilineTextAlignment(.trailing).labelsHidden().frame(width: Layout.size(72))
                    .accessibilityLabel(title)
                Text(value == 0 ? zero ?? unit : unit).foregroundStyle(.muted).frame(width: Layout.size(44), alignment: .leading)
                Stepper("", value: $value, in: range, step: step).labelsHidden().accessibilityLabel(title)
            }
        } label: {
            Text(title)
            if let note { Text(note) }
        }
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
            Text(title)
            Text(note).font(Layout.font(11)).foregroundStyle(.muted)
            TextEditor(text: Binding(get: { draft ?? names.joined(separator: "\n") }, set: { draft = $0 }))
                .modifier(SettledText(draft: $draft) { names = $0.isEmpty ? [] : $0.components(separatedBy: "\n") })
                .font(Layout.font(12))
                .frame(height: Layout.size(54))
                .padding(4)
                .scrollContentBackground(.hidden)
                .background(tones.track, in: RoundedRectangle(cornerRadius: 6))
                .accessibilityLabel(title)
        }
    }
}

/// 可选择、可调整顺序的项目。
private struct OrderedItems<Item: Hashable & Identifiable>: View {
    var all: [Item]
    @Binding var chosen: [Item]
    var minimum = 0
    var title: (Item) -> String

    var body: some View {
        ForEach(Array(chosen.enumerated()), id: \.element) { index, item in
            HStack(spacing: 8) {
                Toggle(title(item), isOn: Binding(get: { true }, set: { _ in if chosen.count > minimum { chosen.remove(at: index) } }))
                    .toggleStyle(.checkbox).disabled(chosen.count <= minimum)
                Spacer()
                Button { chosen.swapAt(index, index - 1) } label: { Image(systemName: "chevron.up") }
                    .disabled(index == 0).help("上移").accessibilityLabel("上移\(title(item))")
                Button { chosen.swapAt(index, index + 1) } label: { Image(systemName: "chevron.down") }
                    .disabled(index == chosen.count - 1).help("下移").accessibilityLabel("下移\(title(item))")
            }
            .buttonStyle(.borderless)
        }
        ForEach(all.filter { !chosen.contains($0) }) { item in
            Toggle(title(item), isOn: Binding(get: { false }, set: { _ in chosen.append(item) }))
                .toggleStyle(.checkbox).foregroundStyle(.muted).frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct Note: View {
    var text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(text).font(Layout.font(11)).foregroundStyle(.muted).frame(maxWidth: .infinity, alignment: .leading) }
}

// MARK: 菜单栏与面板

private struct MenuBarSettings: View {
    @ObservedObject var settings: SettingsStore

    var body: some View {
        ThemedForm {
            Section {
                OrderedItems(all: AppSettings.MenuItem.allCases, chosen: $settings.value.menuBar.items) { $0.title }
            } header: { Text("显示的项目与顺序") } footer: { Note("“等待处理的会话”仅在有会话等待时出现。显示 CPU、内存或 GPU 时，会按性能页设定的间隔持续采样。") }
            Section {
                ChoiceRow("样式", selection: $settings.value.menuBar.style) {
                    Text("图标与数值").tag(AppSettings.MenuStyle.iconAndValue)
                    Text("仅数值").tag(AppSettings.MenuStyle.valueOnly)
                }
                Toggle("数量为零时隐藏该项目", isOn: $settings.value.menuBar.hideZero)
            }
        }
    }
}

private struct PanelSettings: View {
    @ObservedObject var settings: SettingsStore

    var body: some View {
        ThemedForm {
            Section("显示的页面与顺序") {
                OrderedItems(all: AppSettings.Page.allCases, chosen: $settings.value.panel.pages, minimum: 1) { $0.title }
                ChoiceRow("打开面板时显示", selection: Binding(get: { settings.value.panel.openingPage.flatMap { settings.value.panel.pages.contains($0) ? $0 : nil } }, set: { settings.value.panel.openingPage = $0 })) {
                    Text("上次所在的页面").tag(AppSettings.Page?.none)
                    ForEach(settings.value.panel.pages) { Text($0.title).tag(AppSettings.Page?.some($0)) }
                }
            }
            Section {
                let fonts = $settings.value.panel.fonts, value = settings.value.panel.fonts, preset = AppSettings.TextSize.allCases.first { $0.fonts == value }
                ChoiceRow("文字大小", selection: Binding<AppSettings.TextSize?>(get: { preset }, set: { if let next = $0 { settings.value.panel.fonts = next.fonts } })) {
                    ForEach(AppSettings.TextSize.allCases, id: \.self) { Text($0.title).tag(AppSettings.TextSize?.some($0)) }
                    if preset == nil { Text("自定义").tag(AppSettings.TextSize?.none) }
                }
                NumberRow(title: "正文", note: "会话与模型的名称、列表中的数值等。", value: fonts.body, range: 11...26, unit: "点")
                NumberRow(title: "标签与说明", value: fonts.note, range: 10...24, unit: "点")
                NumberRow(title: "合计数值", note: "Tokens、费用、CPU、内存等合计。", value: fonts.figure, range: 13...40, unit: "点")
            } header: { Text("文字") } footer: { Note("只改变文字，不改变面板宽度、图标与窗口大小。用量统计与设置窗口使用相同的字号。") }
            Section("尺寸") {
                let minimum = max(420, Layout.minimumWidth(settings.value.panel.fonts))
                NumberRow(title: "面板宽度", value: Binding(get: { max(settings.value.panel.width, minimum) }, set: { settings.value.panel.width = $0 }), range: minimum...1200, step: 20, unit: "点")
                NumberRow(title: "列表最大高度", note: "屏幕较小时自动缩减。", value: $settings.value.panel.maximumHeight, range: 240...1600, step: 40, unit: "点")
            }
            Section("刷新") {
                NumberRow(title: "会话刷新间隔", value: $settings.value.panel.refreshSeconds, range: 1...60, unit: "秒")
            }
        }
    }
}

// MARK: 会话

private struct SessionSettings: View {
    @ObservedObject var settings: SettingsStore
    @State private var folder: String?

    var body: some View {
        let sessions = $settings.value.sessions, tools = $settings.value.tools
        ThemedForm {
            Section("列表") {
                ChoiceRow("排序依据", selection: sessions.order) {
                    ForEach(AppSettings.SessionOrder.allCases, id: \.self) { Text($0.title).tag($0) }
                }
                Toggle("显示空闲的会话", isOn: sessions.showIdle)
                Toggle("默认展开 workflow", isOn: sessions.expandWorkflows)
                Toggle("点按会话时在对应应用中打开", isOn: sessions.openOnClick)
                NumberRow(title: "标明没有新输出的代理", note: "超过此时长没有新输出时标明。", value: sessions.quietMinutes, range: 0...1440, unit: "分钟", zero: "不标明")
            }
            Section("显示的内容") {
                Toggle("今日用量", isOn: sessions.showToday)
                Toggle("代理合计", isOn: sessions.showSummary)
                Toggle("模型", isOn: sessions.showModel)
                Toggle("effort", isOn: sessions.showEffort)
                Toggle("时长与状态", isOn: sessions.showTime)
                Toggle("Ultracode 与工具标签", isOn: sessions.showTags)
                Toggle("后台命令数", isOn: sessions.showCommands)
                Toggle(isOn: sessions.showCloud) {
                    Text("派出的云端会话")
                    Text("本机只记有名称，无法得知其状态；点按可在浏览器中打开。")
                }
            }
            Section {
                NamesRow(title: "隐藏的会话", note: "每行一个。名称包含所填文字的会话不显示、不计数，也不提醒。", names: sessions.hidden)
            }
            Section {
                Toggle(Tool.claude.name, isOn: tools.claude)
                LabeledContent("Claude Code 数据目录") {
                    TextField("", text: Binding(get: { folder ?? settings.value.tools.claudeFolder }, set: { folder = $0 }), prompt: Text("~/.claude")).textFieldStyle(.roundedBorder).labelsHidden().frame(width: Layout.size(200))
                        .accessibilityLabel("Claude Code 数据目录")
                        .modifier(SettledText(draft: $folder) { settings.value.tools.claudeFolder = $0.trimmingCharacters(in: .whitespaces) })
                    Button("选择…") { if let path = FolderPanel.choose() { settings.value.tools.claudeFolder = path } }
                }
                .disabled(!settings.value.tools.claude)
                Toggle(Tool.codex.name, isOn: tools.codex)
                Toggle(Tool.antigravity.name, isOn: tools.antigravity)
            } header: { Text("工具") } footer: { Note("目录留空时使用默认位置；Codex 与 Antigravity 的目录自动识别。只读取，不修改其中任何内容。") }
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

private struct AlertSettings: View {
    @Environment(\.tones) private var tones
    @ObservedObject var settings: SettingsStore
    @ObservedObject var notifier: Notifier

    var body: some View {
        let alerts = $settings.value.alerts
        ThemedForm {
            if notifier.denied {
                Section {
                    HStack {
                        Label("系统未允许 SessionHelper 发送通知", systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting)
                        Spacer()
                        Button("打开系统设置", action: Notifier.openSystemSettings)
                    }
                }
            }
            Section("需要操作") {
                Toggle("会话提问时", isOn: alerts.question)
                Toggle("会话请求授权时", isOn: alerts.permission)
                NumberRow(title: "等待多久后提醒", value: alerts.waitingDelay, range: 0...600, unit: "秒", zero: "立即")
                NumberRow(title: "未处理时再次提醒", value: alerts.repeatMinutes, range: 0...1440, unit: "分钟", zero: "不重复")
                SoundRow(sound: alerts.waitingSound)
            }
            Section("运行情况") {
                Toggle(isOn: alerts.finished) {
                    Text("会话运行结束时")
                    Text("回复、代理与后台命令全部结束。正在监听端口的服务不计在内。")
                }
                Toggle("回复结束即提醒，不等待后台命令", isOn: alerts.finishedIgnoresCommands).disabled(!settings.value.alerts.finished)
                NumberRow(title: "运行多久以上才提醒", value: alerts.minimumRunMinutes, range: 0...1440, unit: "分钟", zero: "不限")
                    .disabled(!settings.value.alerts.finished)
                Toggle("workflow 结束时", isOn: alerts.workflowFinished)
                Toggle(isOn: alerts.limited) {
                    Text("代理受限停下时")
                    Text("多为达到用量上限。")
                }
                Toggle(isOn: alerts.quiet) {
                    Text("代理长时间没有新输出时")
                    Text(settings.value.sessions.quietMinutes == 0 ? "“会话”页设为不标明，因此不会提醒。" : "时长在“会话”页设定，目前为 \(settings.value.sessions.quietMinutes) 分钟。")
                }
                .disabled(settings.value.sessions.quietMinutes == 0)
                SoundRow(sound: alerts.finishedSound)
            }
            Section {
                SoundRow(title: "性能预警与干预的提示音", sound: alerts.performanceSound)
            } footer: { Note("哪些情况需要预警，在“性能与干预”页设定。“系统默认”以外的提示音由本应用播放，不受专注模式影响。") }
            Section("免打扰") {
                Toggle("对应应用在前台时不提醒", isOn: alerts.skipWhenFrontmost)
                Toggle("按时段免打扰", isOn: alerts.quietHours)
                if settings.value.alerts.quietHours {
                    TimeRow(title: "开始", minutes: alerts.quietFrom)
                    TimeRow(title: "结束", minutes: alerts.quietTo)
                    Toggle("内存告急与自动干预仍然通知", isOn: alerts.urgentInQuietHours)
                }
                NamesRow(title: "静音的会话", note: "每行一个。名称包含所填文字的会话不发出提醒。", names: alerts.muted)
            }
        }
        .onAppear(perform: notifier.refreshPermission)
    }
}

private struct SoundRow: View {
    var title = "提示音"
    @Binding var sound: String

    var body: some View {
        LabeledContent(title) {
            HStack {
                Picker(title, selection: $sound) {
                    Text("系统默认").tag("default")
                    Text("无").tag("")
                    Divider()
                    ForEach(Notifier.systemSounds, id: \.self) { Text($0).tag($0) }
                }
                .labelsHidden().fixedSize()
                Button { Notifier.play(sound) } label: { Image(systemName: "play.fill") }
                    .disabled(sound.isEmpty || sound == "default").help("试听").accessibilityLabel("试听")
            }
        }
    }
}

private struct TimeRow: View {
    var title: String
    @Binding var minutes: Int

    var body: some View {
        DatePicker(title, selection: Binding(
            get: { Calendar.current.date(byAdding: .minute, value: minutes, to: Calendar.current.startOfDay(for: Date())) ?? Date() },
            set: { let c = Calendar.current.dateComponents([.hour, .minute], from: $0); minutes = (c.hour ?? 0) * 60 + (c.minute ?? 0) }
        ), displayedComponents: .hourAndMinute)
    }
}

// MARK: 性能与干预

private struct WatchSettings: View {
    @ObservedObject var settings: SettingsStore
    @ObservedObject var notifier: Notifier

    private typealias Response = AppSettings.Response
    private let installed = Int(ProcessInfo.processInfo.physicalMemory >> 30)

    var body: some View {
        let watch = $settings.value.watch, value = settings.value.watch
        ThemedForm {
            Section {
                ChoiceRow("自动干预", selection: Binding<AppSettings.Preset?>(get: { .current(value) }, set: { $0?.apply(to: &settings.value.watch) })) {
                    ForEach(AppSettings.Preset.allCases, id: \.self) { Text($0.title).tag(AppSettings.Preset?.some($0)) }
                    if AppSettings.Preset.current(value) == nil { Text("自定义").tag(AppSettings.Preset?.none) }
                }
                if notifier.denied, AppSettings.Preset.current(value) != .notify {
                    LabeledContent {
                        Button("打开系统设置", action: Notifier.openSystemSettings)
                    } label: {
                        Text("系统设置中禁止了通知")
                        Text("自动干预仍会进行，但不会通知；菜单栏会标明已暂停的进程。")
                    }
                }
            } footer: {
                Note("快捷设置，会改写以下各项的处理方式；也可逐项调整。干预仅涉及 Claude Code 会话执行的命令，不涉及会话自身、MCP 服务和其他应用；Codex、Antigravity 与已关闭的会话只提醒。暂停与结束均会通知，并记入性能页。结束进程会丢失其未保存的结果。")
            }
            Section("内存持续增长（疑似泄漏）") {
                response(watch.leak, [.ignore, .notify, .pause, .terminate])
                Group {
                    NumberRow(title: "观察时长", value: watch.leakMinutes, range: 1...240, unit: "分钟")
                    NumberRow(title: "增长超过", value: watch.leakGrowthMB, range: 64...1_048_576, step: 256, unit: "MB")
                    NumberRow(title: "且增幅超过", value: watch.leakGrowthPercent, range: 0...1000, step: 10, unit: "%")
                    Toggle(isOn: watch.leakOnlyWhenTight) {
                        Text("仅在必要时干预")
                        Text("系统内存吃紧、超过上限，或即将用尽时才干预；关闭后，一经发现即干预。")
                    }
                    if value.leakOnlyWhenTight {
                        NumberRow(title: "预计多久内用尽时视为必要", value: watch.leakExhaustMinutes, range: 1...1440, unit: "分钟")
                    }
                }
                .disabled(value.leak == .ignore)
            }
            Section("残留进程") {
                response(watch.leftover, [.ignore, .notify, .pause, .terminate])
                Group {
                    NumberRow(title: "闲置超过", note: "父进程已退出，且连同下级进程几乎不占用 CPU 与 GPU。正在监听端口的服务除外。", value: watch.leftoverMinutes, range: 1...1440, unit: "分钟")
                    NumberRow(title: "同名进程合计占用超过", value: watch.leftoverMB, range: 16...1_048_576, step: 256, unit: "MB")
                    Toggle("仅在内存吃紧或超过上限时干预", isOn: watch.leftoverOnlyWhenTight)
                }
                .disabled(value.leftover == .ignore)
            }
            Section {
                NumberRow(title: "全部会话合计", value: watch.totalLimitGB, range: 0...2048, unit: "GB", zero: "不限")
                NumberRow(title: "单个会话", value: watch.sessionLimitGB, range: 0...2048, unit: "GB", zero: "不限")
                response(watch.sessionLimit, [.notify, .pause, .terminate], title: "单个会话超过上限时").disabled(value.sessionLimitGB == 0)
            } header: { Text("内存上限") } footer: { Note("本机内存为 \(installed) GB。合计超过上限时，按上面两节的设置处理残留进程与持续增长的进程。") }
            Section("系统内存告急") {
                response(watch.shortage, [.ignore, .notify, .pause, .terminate])
                NumberRow(title: "只处理占用超过此值的进程", value: watch.criticalMinimumMB, range: 64...1_048_576, step: 512, unit: "MB").disabled(!value.shortage.intervenes)
            }
            Section("处理器持续占满") {
                response(watch.cpu, [.ignore, .notify, .lowerPriority, .pause, .terminate])
                NumberRow(title: "会话占用全部核心的比例超过", value: watch.cpuPercent, range: 10...100, step: 5, unit: "%").disabled(value.cpu == .ignore)
                NumberRow(title: "持续", value: watch.cpuMinutes, range: 1...240, unit: "分钟").disabled(value.cpu == .ignore)
            }
            Section("图形处理器持续占满") {
                response(watch.gpu, [.ignore, .notify, .lowerPriority, .pause, .terminate])
                NumberRow(title: "占用超过", value: watch.gpuPercent, range: 10...100, step: 5, unit: "%").disabled(value.gpu == .ignore)
                NumberRow(title: "持续", value: watch.gpuMinutes, range: 1...240, unit: "分钟").disabled(value.gpu == .ignore)
            }
            Section("限制与例外") {
                NumberRow(title: "结束前的等待时间", note: "其间进程处于暂停状态，可选择继续运行；期满时内存已不再吃紧的，不结束。", value: watch.graceSeconds, range: 0...300, step: 5, unit: "秒", zero: "立即")
                LabeledContent {
                } label: {
                    Text("正在监听端口的服务")
                    Text("至多暂停，除非其自身的内存持续增长。")
                }
                NumberRow(title: "半小时内最多暂停", value: watch.maximumPauses, range: 0...100, unit: "次")
                NumberRow(title: "半小时内最多结束", value: watch.maximumTerminations, range: 0...100, unit: "次")
                NamesRow(title: "不干预的进程", note: "每行一个。名称包含所填文字的进程只提醒、不干预。", names: watch.protectedProcesses)
                NamesRow(title: "不干预的会话", note: "每行一个。名称包含所填文字的会话只提醒、不干预。", names: watch.protectedSessions)
            }
            Section("采样与记录") {
                NumberRow(title: "采样间隔", value: watch.sampleSeconds, range: 1...300, unit: "秒")
                NumberRow(title: "性能页打开时的采样间隔", value: watch.openSampleSeconds, range: 1...60, unit: "秒")
                NumberRow(title: "性能页保留的干预记录", value: watch.logCount, range: 10...10_000, step: 10, unit: "条")
            }
        }
    }

    private func response(_ value: Binding<AppSettings.Response>, _ choices: [AppSettings.Response], title: String = "处理方式") -> some View {
        ChoiceRow(title, selection: value) { ForEach(choices, id: \.self) { Text($0.title).tag($0) } }
    }
}

// MARK: 备份

private struct BackupSettings: View {
    @Environment(\.tones) private var tones
    @ObservedObject var settings: SettingsStore
    @ObservedObject var backup: BackupModel
    @State private var restoring: Backup.Item?

    var body: some View {
        let options = $settings.value.backups, value = settings.value.backups
        ThemedForm {
            Section {
                ChoiceRow("自动备份", selection: options.schedule) {
                    ForEach(AppSettings.BackupSchedule.allCases, id: \.self) { Text($0.title).tag($0) }
                }
                LabeledContent("位置") {
                    HStack {
                        Text(value.folder.isEmpty ? "iCloud 云盘 › SessionHelper" : value.folder).lineLimit(1).truncationMode(.middle).foregroundStyle(.muted)
                        Button("更改…") { if let path = FolderPanel.choose() { settings.value.backups.folder = path } }
                        if !value.folder.isEmpty { Button("改用 iCloud") { settings.value.backups.folder = "" } }
                    }
                }
                NumberRow(title: "保留最近", note: "更早的备份将被删除，仅限本机建立的。", value: options.keep, range: 1...365, unit: "份")
            } footer: { Note("首次访问 iCloud 云盘时，系统会请求授权。上传由系统完成。") }
            Section("备份的内容") {
                Toggle("设置", isOn: options.settings)
                Toggle("用量数据与模型定价", isOn: options.usage)
                Toggle("干预记录", isOn: options.history)
            }
            Section {
                HStack {
                    Button("立即备份") { Task { await backup.create() } }
                        .disabled(backup.working || !(value.settings || value.usage || value.history))
                    if backup.working { ProgressView().controlSize(.small) }
                    Spacer()
                    if let last = backup.lastBackup { Text("上次备份：\(last.formatted(date: .abbreviated, time: .shortened))").foregroundStyle(.muted) }
                    Button("打开文件夹") { backup.revealFolder() }
                }
                if let message = backup.message {
                    Label(message, systemImage: backup.failed ? "exclamationmark.triangle.fill" : "checkmark.circle").foregroundStyle(backup.failed ? tones.waiting : tones.secondary)
                }
            }
            Section("已有的备份") {
                if backup.items.isEmpty { Text(backup.unreadable ? "无法读取备份文件夹" : "暂无备份").foregroundStyle(.muted) }
                ForEach(backup.items) { item in
                    HStack {
                        Text(item.date.formatted(date: .abbreviated, time: .standard))
                        if !backup.isLocal(item) { Tag(text: item.machine ?? "") }
                        Text(item.remote ? "尚在 iCloud 中" : PerformanceFormat.memory(item.size)).foregroundStyle(.muted)
                        Spacer()
                        Button("恢复…") { restoring = item }.disabled(backup.working)
                    }
                }
            }
        }
        .task(id: value.folder) { await backup.refresh() }
        .alert("恢复此备份？", isPresented: Binding(get: { restoring != nil }, set: { if !$0 { restoring = nil } }), presenting: restoring) { item in
            Button("恢复并重新启动") { Task { await backup.restore(item) } }
            Button("取消", role: .cancel) {}
        } message: { item in
            Text("将以\(backup.isLocal(item) ? "" : "“\(item.machine ?? "")”于") \(item.date.formatted(date: .abbreviated, time: .shortened)) 的备份替换现有的设置、用量数据与干预记录，并重新启动 SessionHelper。现有的数据与设置会保留在数据文件夹的“恢复前”文件夹中。")
        }
    }
}

// MARK: 通用

private struct GeneralSettings: View {
    @Environment(\.tones) private var tones
    @ObservedObject var settings: SettingsStore
    let usage: UsageStore
    @StateObject private var login = LoginItem()
    @State private var message: String?
    @State private var resetting = false

    var body: some View {
        ThemedForm {
            Section("启动") {
                Toggle("登录时打开", isOn: Binding(get: { login.enabled }, set: login.set))
                if let message = login.message { Text(message).foregroundStyle(tones.waiting) }
            }
            Section {
                HStack {
                    Button("导出…", action: export)
                    Button("导入…", action: load)
                    Spacer()
                    Button("恢复默认设置…") { resetting = true }
                }
                if let message { Text(message).foregroundStyle(.muted) }
            } header: { Text("设置文件") } footer: { Note("包含本应用与用量统计的全部设置，不含用量数据。") }
            Section("数据") {
                LabeledContent("数据文件夹") {
                    Button("打开") { NSWorkspace.shared.open(URL(fileURLWithPath: UsageStore.folder)) }
                }
            }
            Section("关于") {
                LabeledContent("版本", value: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "—")
                LabeledContent("许可", value: "MIT。用量统计移植自 cc-switch（MIT）")
            }
        }
        .onAppear(perform: login.refresh)
        .alert("恢复默认设置？", isPresented: $resetting) {
            Button("恢复默认", role: .destructive) {
                settings.value = AppSettings()
                // 保留天数不随之恢复：缩短它会清除较早的请求明细。
                let retained = usage.settings.retainDays
                usage.settings = UsageSettings()
                usage.settings.retainDays = retained
                message = "已恢复默认设置"
            }
            Button("取消", role: .cancel) {}
        } message: { Text("本应用与用量统计的设置将恢复为初始值，请求明细的保留天数除外。用量数据、定价与备份不受影响。") }
    }

    private func export() {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "SessionHelper 设置.json"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            try settings.export(usage: usage.settings).write(to: url)
            message = "已导出"
        } catch {
            message = "导出失败：\(error.localizedDescription)"
        }
    }

    private func load() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        message = (try? Data(contentsOf: url)).map { settings.load($0, usage: usage) } == true ? "已导入" : "无法导入：不是 SessionHelper 的设置文件"
    }
}
