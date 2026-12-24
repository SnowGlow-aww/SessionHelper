import SwiftUI

/// 面板的尺寸。文字大小可在设置中调整，各列宽度随之变化。
@MainActor
enum Layout {
    /// 各类文字的字号，取自设置
    static var fonts = AppSettings.Fonts()
    /// 列宽与行高随正文字号变化，以免文字被截断
    static var scale: CGFloat { CGFloat(fonts.body) / 13 }
    static var width: CGFloat = 480
    static var model: CGFloat { 94 * scale }
    static var effort: CGFloat { 52 * scale }
    /// 英文的时长较短（23h 59m），余出的宽度留给名称
    static var time: CGFloat { (Language.current == .chinese ? 70 : 56) * scale }
    /// 卡片与面板边缘的距离；卡片内的文字再缩进 inset
    static let margin: CGFloat = 12
    static let inset: CGFloat = 14

    /// 以默认的层级表示：11 为说明，13 为正文，更大的为标题。
    static func points(_ size: CGFloat) -> CGFloat {
        let body = CGFloat(fonts.body), note = CGFloat(fonts.note)
        return size <= 11 ? note + size - 11 : size < 13 ? max(note, body - 1) : body + size - 13
    }
    static func font(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font { .system(size: points(size), weight: weight) }
    /// 合计一类的大号数字
    static func figure(_ extra: CGFloat = 0) -> Font { .system(size: CGFloat(fonts.figure) + extra, weight: .semibold, design: .rounded) }
    /// 面板在此宽度以下，名称会被各列挤掉
    static func minimumWidth(_ fonts: AppSettings.Fonts) -> Int { Int((340 * CGFloat(fonts.body) / 13 + 100).rounded(.up)) }
    static func size(_ value: CGFloat) -> CGFloat { (value * scale).rounded() }
}

struct PanelView: View {
    let app: AppModel
    @ObservedObject var panel: PanelModel
    @ObservedObject var settings: SettingsStore
    @AppStorage("panelPage") private var remembered = AppSettings.Page.sessions
    @Environment(\.tones) private var tones

    private var pages: [AppSettings.Page] { settings.value.panel.pages }
    private var page: AppSettings.Page { pages.contains(remembered) ? remembered : pages.first ?? .sessions }

    var body: some View {
        // 尺寸由设置决定，在排版之前更新。
        let options = settings.value.panel
        let _ = { Layout.width = CGFloat(max(options.width, Layout.minimumWidth(options.fonts))) }()
        VStack(spacing: 0) {
            header
            if pages.count > 1 {
                Segments(label: L("页面"), items: pages.map { page in .init(value: page, title: page.title, icon: AnyView(Image(systemName: page.symbol).font(Layout.font(11, .medium)))) }, selection: Binding(get: { page }, set: { remembered = $0 }), fills: true)
                    .padding(.horizontal, Layout.margin)
            }
            Group {
                switch page {
                case .sessions: sessions
                case .performance: PerformanceView(panel: panel, model: app.performance, limit: options.maximumHeight)
                case .usage: UsagePanelTab(store: app.usage, panel: panel) { app.openPricing() }
                }
            }
            .padding(.horizontal, Layout.margin).padding(.top, 10).padding(.bottom, Layout.margin)
        }
        .frame(width: Layout.width)
        .font(Layout.font(13))
        .id("\(options.fonts) \(options.width)")
        .onGeometryChange(for: CGFloat.self, of: \.size.height) { panel.panelHeight = $0 }
        .background(WindowReader { [weak panel] view in
            // 视图移动过程中不可直接改动状态，延后一拍。
            DispatchQueue.main.async { panel?.attach(view) }
        })
        .onChange(of: panel.visible) {
            if panel.visible, let opening = options.openingPage, pages.contains(opening) { remembered = opening }
        }
    }

    private var header: some View {
        HStack(spacing: 10) {
            Text("Sessions Helper").font(Layout.font(14, .semibold))
            if settings.value.sessions.showToday { TodayUsage(store: app.usage, panel: panel) }
            Spacer(minLength: 0)
            GlassGroup {
                HStack(spacing: 8) {
                    Button { app.openUsage() } label: { Image(systemName: "macwindow") }.help(L("打开主窗口")).accessibilityLabel(L("打开主窗口"))
                    Button { app.openSettings() } label: { Image(systemName: "gearshape") }.help(L("设置")).accessibilityLabel(L("设置"))
                    Button { NSApplication.shared.terminate(nil) } label: { Image(systemName: "power") }.help(L("退出")).accessibilityLabel(L("退出"))
                }
                .buttonStyle(GlassButtonStyle(icon: true))
            }
        }
        .padding(.leading, Layout.margin + 6).padding(.trailing, Layout.margin)
        .padding(.top, 12).padding(.bottom, 10)
    }

    private var sessions: some View {
        let options = settings.value.sessions
        var shown = panel.snapshot
        if !options.showIdle { shown.sessions.removeAll { !$0.state.isActive } }
        return VStack(spacing: 8) {
            if options.showSummary { SummaryView(snapshot: panel.snapshot) }
            if shown.sessions.isEmpty {
                Text(!panel.loaded ? L("正在读取…") : panel.snapshot.sessions.isEmpty ? L("当前没有打开的会话") : L("当前没有运行中的会话"))
                    .foregroundStyle(.muted)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 36)
                    .card(tones, translucent: true)
            } else {
                ScrollView {
                    SessionList(sessions: shown.sessions, panel: panel, options: options)
                        .onGeometryChange(for: CGFloat.self, of: \.size.height) { panel.listHeight = $0 }
                }
                .scrollBounceBehavior(.basedOnSize).thinScroller(rounded: .all)
                .frame(height: panel.visibleHeight(of: panel.listHeight, limit: settings.value.panel.maximumHeight))
                .card(tones, translucent: true)
            }
        }
    }
}

extension AppModel {
    /// 选中给定的会话；nil 为全部
    func openUsage(_ session: String? = nil) { open(.usage, session: session) }
    /// nil 为上次所在的设置页
    func openSettings(_ page: MainPage? = nil) { open(page ?? (MainPage.settings.contains(navigation.page) ? navigation.page : .theme)) }
    func openPricing() { open(.pricing) }

    private func open(_ page: MainPage, session: String? = nil) {
        if !Windows.hasSheet() { navigation.open(page, session: session) }
        windows.show { Themed(settings: self.settings, rebuilds: false) { MainWindow(app: self) } }
    }
}

/// 会话页顶部：代理、会话与等待处理的数量，以及各模型与 effort 的代理数。
struct SummaryView: View {
    var snapshot: Snapshot

    @Environment(\.tones) private var tones

    var body: some View {
        let agents = snapshot.agents, uses = UseCount.tally(agents), waiting = snapshot.sessions.filter { $0.state == .waiting }
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                StatTile(title: L("运行中的代理"), value: "\(agents.count)", detail: L("\(snapshot.workflowCount) 个 workflow"))
                StatTile(title: L("运行中的会话"), value: "\(snapshot.runningSessions)", detail: L("共打开 \(snapshot.sessions.count) 个"))
                StatTile(title: L("等待处理"), value: "\(waiting.count)", detail: waiting.isEmpty ? L("无") : waiting.map(\.name).joined(separator: L("、")), warns: !waiting.isEmpty)
            }
            .fixedSize(horizontal: false, vertical: true)
            if !uses.isEmpty {
                VStack(spacing: 7) {
                    ForEach(uses) { item in
                        HStack(spacing: 0) {
                            Text(item.use.modelName).lineLimit(1).truncationMode(.middle).padding(.trailing, 6).frame(width: Layout.model, alignment: .leading)
                            Text(item.use.effortName).foregroundStyle(.muted).frame(width: Layout.effort, alignment: .leading)
                            ShareBar(share: Double(item.count) / Double(max(agents.count, 1)))
                            Text("\(item.count)").frame(width: Layout.size(34), alignment: .trailing)
                        }
                        .font(Layout.font(12))
                        .monospacedDigit()
                        .help(item.use.model ?? L("尚未取得模型"))
                        .accessibilityElement(children: .combine)
                    }
                }
                .padding(.horizontal, Layout.inset).padding(.vertical, 12)
                .card(tones, translucent: true)
            }
        }
    }
}

private struct ShareBar: View {
    var share: Double
    @Environment(\.tones) private var tones

    var body: some View {
        GeometryReader { box in
            ZStack(alignment: .leading) {
                Capsule().fill(tones.fill)
                Capsule().fill(tones.accent).frame(width: max(4, box.size.width * share))
            }
        }
        .frame(height: 4)
    }
}

struct SessionList: View {
    var sessions: [SessionInfo]
    @ObservedObject var panel: PanelModel
    var options: AppSettings.Sessions

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(sessions.enumerated()), id: \.element.id) { index, session in
                if session.state.isActive || (options.showCloud && !session.cloud.isEmpty) {
                    SessionBlock(session: session, panel: panel, options: options)
                } else {
                    IdleRow(session: session, options: options)
                }
                // 连续的空闲会话之间不加分隔线。
                if index + 1 < sessions.count, session.state.isActive || sessions[index + 1].state.isActive { Rule().padding(.horizontal, Layout.inset) }
            }
        }
    }
}

/// 图标占的宽度与其后的间距；其下各行与名称对齐
private let iconSize: CGFloat = 32, iconGap: CGFloat = 11

/// 一个会话：图标、名称与模型各占一行，其下为 workflow 与代理。
private struct SessionBlock: View {
    @Environment(\.tones) private var tones
    var session: SessionInfo
    @ObservedObject var panel: PanelModel
    var options: AppSettings.Sessions

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            heading
            let hasCloud = options.showCloud && !session.cloud.isEmpty
            if !session.workflows.isEmpty || !session.agents.isEmpty || hasCloud {
                VStack(alignment: .leading, spacing: 7) {
                    ForEach(session.workflows) { WorkflowBlock(workflow: $0, panel: panel, options: options) }
                    if hasCloud { ForEach(session.cloud) { CloudRow(task: $0) } }
                    ForEach(session.agents) { AgentRow(agent: $0, now: panel.now, indent: CGFloat($0.depth) * 14, options: options) }
                }
                .padding(.leading, options.showTags ? iconSize + iconGap : 16)
            }
        }
        .padding(.horizontal, Layout.inset).padding(.vertical, 11)
    }

    private var heading: some View {
        HStack(spacing: iconGap) {
            if options.showTags { ToolTile(tool: session.tool, state: session.state) } else { StateDot(state: session.state).frame(width: 5) }
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 7) {
                    Text(session.name).fontWeight(.semibold).lineLimit(1).truncationMode(.tail)
                    if options.showTags, session.ultracode { Badge(text: "Ultracode") }
                    Spacer(minLength: 8)
                    if options.showTime { Text(status).font(Layout.font(12)).foregroundStyle(session.state == .waiting ? AnyShapeStyle(tones.waiting) : AnyShapeStyle(.muted)).monospacedDigit().fixedSize() }
                }
                if !facts.isEmpty || session.state == .waiting {
                    HStack(spacing: 0) {
                        if session.state == .waiting { Text(session.waitingReason).foregroundStyle(tones.waiting) }
                        Text((session.state == .waiting && !facts.isEmpty ? " · " : "") + facts.joined(separator: " · ")).foregroundStyle(.muted)
                    }
                    .font(Layout.font(11)).lineLimit(1).truncationMode(.tail)
                }
            }
        }
        .contentShape(Rectangle())
        .modifier(OpensSession(session: session, enabled: options.openOnClick))
    }

    private var facts: [String] {
        (options.showModel ? [session.use.modelName] : []) + (options.showEffort ? [session.use.effortName] : []) + (options.showCommands && session.commands > 0 ? [L("后台命令 \(session.commands) 个")] : [])
    }

    private var status: String {
        switch session.state {
        case .busy: return Elapsed.text(from: session.stateSince, to: panel.now)
        case .background: return L("后台")
        case .waiting: return L("等待处理")
        default: return session.state.label
        }
    }
}

/// 空闲的会话：一行，图标与文字都较淡。
private struct IdleRow: View {
    var session: SessionInfo
    var options: AppSettings.Sessions

    var body: some View {
        HStack(spacing: iconGap) {
            if options.showTags { ToolIcon(app: session.tool.rawValue, size: 16).frame(width: iconSize).opacity(0.65) } else { StateDot(state: session.state).frame(width: 5) }
            Text(session.name).lineLimit(1).truncationMode(.tail)
            Spacer(minLength: 8)
            Text(((options.showModel ? [session.use.modelName] : []) + (options.showEffort ? [session.use.effortName] : [])).joined(separator: " · ")).font(Layout.font(11)).lineLimit(1)
            if options.showTime { Text(session.state.label).font(Layout.font(12)).frame(minWidth: Layout.size(34), alignment: .trailing).fixedSize() }
        }
        .foregroundStyle(.muted)
        .padding(.horizontal, Layout.inset).padding(.vertical, 7)
        .contentShape(Rectangle())
        .modifier(OpensSession(session: session, enabled: options.openOnClick))
    }
}

/// 点按会话时在对应应用中打开，并提供完整的说明。
private struct OpensSession: ViewModifier {
    var session: SessionInfo
    var enabled: Bool

    func body(content: Content) -> some View {
        let link = enabled ? session.link : nil
        content
            .onTapGesture { if let link { NSWorkspace.shared.open(link) } }
            .accessibilityElement(children: .combine)
            .accessibilityValue(session.state.label)
            .accessibilityAddTraits(link == nil ? [] : .isLink)
            .help(details(opens: link != nil))
    }

    private func details(opens: Bool) -> String {
        let since = session.stateSince?.formatted(Date.FormatStyle(date: .omitted, time: .shortened, locale: Language.current.locale))
        return ([session.name, L("工具：\(session.tool.name)"),
                 since.map { L("状态：\(session.state.label)，自 \($0) 起") } ?? L("状态：\(session.state.label)，自 未知 起"),
                 L("模型：\(session.use.model ?? L("未知"))，effort：\(session.use.effort ?? L("未知"))"), L("进程 \(session.pid)")]
            + (opens ? [L("点按可在 \(session.tool.name) 中打开")] : [])).joined(separator: "\n")
    }
}

/// 工具图标，右下角的圆点表示状态。
private struct ToolTile: View {
    var tool: Tool
    var state: SessionState
    @Environment(\.tones) private var tones

    var body: some View {
        let framed = ToolIcons.picture(tool.rawValue, tones.icons) == nil
        ToolIcon(app: tool.rawValue, size: framed ? 18 : iconSize - 2).foregroundStyle(tones.text)
            .frame(width: iconSize, height: iconSize)
            .background { if framed { tones.inner.fill(tones.fill) } }
            .overlay(alignment: .bottomTrailing) { StateDot(state: state, size: 9).padding(2).background(Circle().fill(tones.surface)).offset(x: 3, y: 3) }
    }
}

/// 各行右侧共用的三列：模型、effort、时长。
private struct UseColumns: View {
    var model: String
    var effort: String
    var time: String
    var options: AppSettings.Sessions
    var dimmed = true

    var body: some View {
        HStack(spacing: 0) {
            if options.showModel { Text(model).truncationMode(.middle).padding(.trailing, 6).frame(width: Layout.model, alignment: .leading) }
            if options.showEffort { Text(effort).frame(width: Layout.effort, alignment: .leading) }
            if options.showTime { Text(time).foregroundStyle(.muted).frame(width: Layout.time, alignment: .trailing) }
        }
        .font(Layout.font(12))
        .foregroundStyle(dimmed ? AnyShapeStyle(.muted) : AnyShapeStyle(.primary))
        .monospacedDigit()
        .lineLimit(1)
    }
}

private struct StateDot: View {
    var state: SessionState
    var size: CGFloat = 8
    @Environment(\.tones) private var tones

    var body: some View { Circle().fill(color).frame(width: size, height: size) }

    private var color: Color {
        switch state {
        case .busy, .other: return tones.running
        case .background: return tones.background
        case .waiting: return tones.waiting
        case .idle: return tones.idle
        }
    }
}

private struct WorkflowBlock: View {
    var workflow: WorkflowInfo
    @ObservedObject var panel: PanelModel
    var options: AppSettings.Sessions
    @Environment(\.tones) private var tones

    var body: some View {
        // 默认展开时，记录的是用户收起的项目。
        let expanded = panel.expanded.contains(workflow.id) != options.expandWorkflows
        VStack(alignment: .leading, spacing: 6) {
            Button {
                panel.toggle(workflow.id)
            } label: {
                HStack(spacing: 6) {
                    Text(workflow.name).lineLimit(1).truncationMode(.middle).layoutPriority(1)
                    Image(systemName: "chevron.right")
                        .font(Layout.font(9, .semibold))
                        .foregroundStyle(.muted)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                    Text(progress).font(Layout.font(11)).foregroundStyle(.muted).monospacedDigit().lineLimit(1)
                    Spacer(minLength: 8)
                    if options.showTime { Text(Elapsed.text(from: workflow.startedAt, to: panel.now)).font(Layout.font(12)).foregroundStyle(.muted).monospacedDigit().fixedSize() }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(expanded ? L("已展开") : L("已收起"))
            .help(([L("workflow：\(workflow.name)"), counts.joined(separator: L("，"))] + (workflow.limited > 0 ? [L("\(workflow.limited) 个代理因请求出错停下，多为达到用量上限，恢复后会重试")] : [])).joined(separator: "\n"))

            if expanded {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(phases, id: \.name) { phase in
                        if !phase.name.isEmpty { Text(phase.name).font(Layout.font(11)).foregroundStyle(.muted).padding(.top, 2) }
                        ForEach(phase.agents) { AgentRow(agent: $0, now: panel.now, indent: 0, options: options, marked: true) }
                    }
                }
                .padding(.leading, 10)
                .overlay(alignment: .leading) { Rule(vertical: true) }
            } else {
                // 每个代理一格，按启动的次序
                Flow(spacing: 4) { ForEach(workflow.agents) { AgentMark.cell($0.outcome, tones) } }
                    .accessibilityHidden(true)
                if options.showModel || options.showEffort { Flow { ForEach(UseCount.tally(workflow.running)) { chip($0) } } }
            }
        }
    }

    /// 同一模型与 effort 的代理数
    private func chip(_ item: UseCount) -> some View {
        HStack(spacing: 5) {
            if options.showModel { Text(item.use.modelName) }
            if options.showEffort { Text(item.use.effortName).foregroundStyle(.muted) }
            Text("× \(item.count)").foregroundStyle(.muted)
        }
        .font(Layout.font(11)).monospacedDigit().lineLimit(1)
        .padding(.horizontal, 9).padding(.vertical, 2.5)
        .background(tones.pill.fill(tones.fill))
        .accessibilityElement(children: .combine)
    }

    private var counts: [String] {
        [L("运行 \(workflow.running.count)"), L("完成 \(workflow.finished)")] + (workflow.failed > 0 ? [L("失败 \(workflow.failed)")] : [])
    }

    private var progress: String { (counts + (workflow.limited > 0 ? [L("受限 \(workflow.limited)")] : [])).joined(separator: " · ") }

    private var phases: [(name: String, agents: [AgentInfo])] {
        var order: [String] = []
        var groups: [String: [AgentInfo]] = [:]
        for agent in workflow.agents {
            let phase = agent.phase ?? ""
            if groups[phase] == nil { order.append(phase) }
            groups[phase, default: []].append(agent)
        }
        return order.map { ($0, groups[$0] ?? []) }
    }
}

/// 代理的状态：正在运行、已完成、失败或受限
private struct AgentMark: View {
    var outcome: AgentInfo.Outcome?
    @Environment(\.tones) private var tones

    var body: some View {
        Group {
            switch outcome {
            case nil: Circle().fill(tones.running).frame(width: 7, height: 7)
            case .done: Image(systemName: "checkmark").foregroundStyle(.muted)
            case .failed: Image(systemName: "xmark").foregroundStyle(tones.waiting)
            case .limited: Image(systemName: "hourglass").foregroundStyle(tones.waiting)
            }
        }
        .font(Layout.font(9, .bold))
        .frame(width: 12)
        .accessibilityLabel(outcome?.label ?? L("运行中"))
    }

    static func cell(_ outcome: AgentInfo.Outcome?, _ tones: Tones) -> some View {
        RoundedRectangle(cornerRadius: 2.5, style: .continuous).fill(outcome == nil ? tones.running : outcome == .done ? tones.idle.opacity(0.55) : tones.waiting).frame(width: 9, height: 9)
    }
}

private struct CloudRow: View {
    @Environment(\.tones) private var tones
    var task: CloudTask

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "cloud").font(Layout.font(11)).foregroundStyle(.muted)
            Text(task.title).lineLimit(1).truncationMode(.tail)
            Spacer(minLength: 8)
            Text(task.state.map { L("云端 · \($0.label)") } ?? L("云端")).font(Layout.font(12)).foregroundStyle(task.state == .waiting ? AnyShapeStyle(tones.waiting) : AnyShapeStyle(.muted)).fixedSize()
        }
        .contentShape(Rectangle())
        .onTapGesture { if let link = task.link { NSWorkspace.shared.open(link) } }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isLink)
        .help([task.title, task.state.map { L("在云端运行，\($0.label)") } ?? L("在云端运行"), L("点按可在浏览器中打开")].joined(separator: "\n"))
    }
}

private struct AgentRow: View {
    @Environment(\.tones) private var tones
    var agent: AgentInfo
    var now: Date
    var indent: CGFloat
    var options: AppSettings.Sessions
    /// 标明正在运行还是已结束
    var marked = false

    var body: some View {
        HStack(spacing: 6) {
            if marked { AgentMark(outcome: agent.outcome) }
            Text(agent.title).lineLimit(1).truncationMode(.tail).foregroundStyle(agent.outcome == nil ? AnyShapeStyle(.primary) : AnyShapeStyle(.muted))
            if let quiet {
                Text(L("\(quiet)无输出")).font(Layout.font(11)).foregroundStyle(tones.waiting).fixedSize()
            }
            Spacer(minLength: 8)
            UseColumns(model: agent.use.modelName, effort: agent.use.effortName, time: Elapsed.text(from: agent.startedAt, to: agent.outcome == nil ? now : agent.endedAt ?? now), options: options)
        }
        .padding(.leading, indent)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .help([agent.title, agent.outcome.map { $0 == .limited ? L("因请求出错停下，多为达到用量上限，恢复后会重试") : $0.label }, agent.type.map { L("类型：\($0)") }, agent.use.model.map { L("模型：\($0)") },
               agent.outcome == nil ? agent.lastActivity.map { L("最近输出：\(Elapsed.text(from: $0, to: now))前") } : nil].compactMap { $0 }.joined(separator: "\n"))
    }

    private var quiet: String? {
        guard agent.outcome == nil, options.quietMinutes > 0, let last = agent.lastActivity, now.timeIntervalSince(last) > Double(options.quietMinutes) * 60 else { return nil }
        return Elapsed.text(from: last, to: now)
    }
}
