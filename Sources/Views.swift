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
    static let inset: CGFloat = 16
    /// 主窗口各页的标题、卡片与右侧的距离，标题与卡片因此左对齐
    static let page: CGFloat = 24
    /// 同一行中几项并列的说明之间的空白
    static let gap = "\u{2003}"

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
            .padding(Layout.margin)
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
        HStack(spacing: 12) {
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
        // 标题与卡片中的文字左对齐
        .padding(.leading, Layout.margin + Layout.inset).padding(.trailing, Layout.margin)
        .padding(.vertical, 12)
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

/// 会话页顶部：代理、会话与等待处理的数量，以及各模型与 effort 的代理数，同在一张卡片。有会话等待处理时，该项带底色，最先看到。
struct SummaryView: View {
    var snapshot: Snapshot

    @Environment(\.tones) private var tones

    var body: some View {
        let agents = snapshot.agents, uses = UseCount.tally(agents), waiting = snapshot.sessions.filter { $0.state == .waiting }
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                Stat(title: L("运行中的代理"), value: "\(agents.count)", detail: L("\(snapshot.workflowCount) 个 workflow")).padding(12)
                Stat(title: L("运行中的会话"), value: "\(snapshot.runningSessions)", detail: L("共打开 \(snapshot.sessions.count) 个")).padding(12)
                Stat(title: L("等待处理"), value: "\(waiting.count)", detail: waiting.isEmpty ? L("无") : waiting.map(\.name).joined(separator: L("、")), warns: !waiting.isEmpty).padding(12)
                    .background { if !waiting.isEmpty { tones.inner.fill(tones.waiting.opacity(0.10)) } }
            }
            .fixedSize(horizontal: false, vertical: true)
            .padding(4)
            if !uses.isEmpty {
                Rule().padding(.horizontal, Layout.inset)
                VStack(spacing: 8) {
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
            }
        }
        .card(tones, translucent: true)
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
private let iconSize: CGFloat = 32, iconGap: CGFloat = 12

/// 一个会话：图标、名称与模型各占一行，其下为 workflow 与代理。
private struct SessionBlock: View {
    @Environment(\.tones) private var tones
    var session: SessionInfo
    @ObservedObject var panel: PanelModel
    var options: AppSettings.Sessions

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            heading
            let items = below, depths = items.map(\.depth)
            if !items.isEmpty {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                        Group {
                            switch item {
                            case .workflow(let workflow): WorkflowBlock(workflow: workflow, panel: panel, options: options)
                            case .cloud(let task): CloudRow(task: task)
                            case .agent(let agent): AgentRow(agent: agent, now: panel.now, options: options)
                            }
                        }
                        .padding(.vertical, 4)
                        .padding(.leading, indent + CGFloat(item.depth) * Branch.step)
                        .background { Branch(at: index, depths: depths, trunk: options.showTags ? iconSize / 2 : 2.5, indent: indent, middle: 4 + Layout.points(13) * 0.62).stroke(tones.line, style: .init(lineWidth: 1, lineCap: .round)).accessibilityHidden(true) }
                    }
                }
                .padding(.vertical, -4)
            }
        }
        .padding(.horizontal, Layout.inset).padding(.vertical, 12)
    }

    private var indent: CGFloat { options.showTags ? iconSize + iconGap : 16 }

    /// 会话之下的各行，按显示的次序
    private enum Item: Identifiable {
        case workflow(WorkflowInfo), cloud(CloudTask), agent(AgentInfo)

        var id: String {
            switch self {
            case .workflow(let item): return "w\(item.id)"
            case .cloud(let item): return "c\(item.id)"
            case .agent(let item): return "a\(item.id)"
            }
        }
        /// 代理派出的代理再缩进一级
        var depth: Int { if case .agent(let agent) = self { return agent.depth } else { return 0 } }
    }

    private var below: [Item] {
        session.workflows.map(Item.workflow) + (options.showCloud ? session.cloud.map(Item.cloud) : []) + session.agents.map(Item.agent)
    }

    private var heading: some View {
        HStack(spacing: iconGap) {
            if options.showTags { ToolTile(tool: session.tool, state: session.state) } else { StateDot(state: session.state).frame(width: 5) }
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    Text(session.name).fontWeight(.semibold).lineLimit(1).truncationMode(.tail)
                    if options.showTags, session.ultracode { Badge(text: "Ultracode") }
                    Spacer(minLength: 8)
                    if options.showTime { Text(status).font(Layout.font(12)).foregroundStyle(session.state == .waiting ? AnyShapeStyle(tones.waiting) : AnyShapeStyle(.muted)).monospacedDigit().fixedSize() }
                }
                if !facts.isEmpty || session.state == .waiting {
                    HStack(spacing: 12) {
                        if session.state == .waiting { Text(session.waitingReason).foregroundStyle(tones.waiting) }
                        if !facts.isEmpty { Text(facts.joined(separator: Layout.gap)).foregroundStyle(.muted) }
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
            Text(((options.showModel ? [session.use.modelName] : []) + (options.showEffort ? [session.use.effortName] : [])).joined(separator: Layout.gap)).font(Layout.font(11)).lineLimit(1)
            if options.showTime { Text(session.state.label).font(Layout.font(12)).frame(minWidth: Layout.size(34), alignment: .trailing).fixedSize() }
        }
        .foregroundStyle(.muted)
        .padding(.horizontal, Layout.inset).padding(.vertical, 8)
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

/// 工具图标，右下角的标记表示状态。
private struct ToolTile: View {
    var tool: Tool
    var state: SessionState
    @Environment(\.tones) private var tones

    var body: some View {
        let framed = ToolIcons.picture(tool.rawValue, tones.icons) == nil
        ToolIcon(app: tool.rawValue, size: framed ? 18 : iconSize - 2).foregroundStyle(tones.text)
            .frame(width: iconSize, height: iconSize)
            .background { if framed { tones.inner.fill(tones.fill) } }
            .overlay(alignment: .bottomTrailing) { StateDot(state: state, size: 10).padding(2).background(Circle().fill(tones.surface)).offset(x: 3, y: 3) }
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

/// 会话的状态。形状与颜色都不同，不只靠颜色区分：运行为实心圆，后台为粗圆环，等待处理为感叹号，空闲为细圆环。
private struct StateDot: View {
    var state: SessionState
    var size: CGFloat = 8
    @Environment(\.tones) private var tones

    var body: some View {
        Group {
            switch state {
            case .busy, .other: Circle().fill(tones.running)
            case .background: Circle().strokeBorder(tones.background, lineWidth: size * 0.3)
            case .waiting: Image(systemName: "exclamationmark.circle.fill").resizable().foregroundStyle(tones.waiting)
            case .idle: Circle().strokeBorder(tones.idle, lineWidth: 1.5)
            }
        }
        .frame(width: size, height: size)
    }
}

/// 自会话引向其下各行的连线，表明从属关系。每行画自己的一段：同级还有下一行时继续向下，否则在此转弯结束。
private struct Branch: Shape {
    var at: Int
    var depths: [Int]
    /// 第一级连线的横向位置；其下一级自上一行文字的左侧引出
    var trunk: CGFloat
    var indent: CGFloat
    /// 转弯处距该行顶端的距离，即首行文字的中线
    var middle: CGFloat
    static let step: CGFloat = 20

    func path(in rect: CGRect) -> Path {
        let own = depths[at], turn = rect.minY + middle, bend: CGFloat = 4
        return Path { path in
            for level in 0...own {
                let x = level == 0 ? trunk : indent + CGFloat(level - 1) * Self.step + 6
                let next = depths[(at + 1)...].first { $0 <= level }, continues = next == level
                if level < own {
                    if continues { path.move(to: .init(x: x, y: rect.minY)); path.addLine(to: .init(x: x, y: rect.maxY)) }
                } else {
                    path.move(to: .init(x: x, y: rect.minY)); path.addLine(to: .init(x: x, y: turn - bend))
                    path.addQuadCurve(to: .init(x: x + bend, y: turn), control: .init(x: x, y: turn))
                    path.addLine(to: .init(x: indent + CGFloat(own) * Self.step - 6, y: turn))
                    if continues { path.move(to: .init(x: x, y: turn - bend)); path.addLine(to: .init(x: x, y: rect.maxY)) }
                }
            }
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
        VStack(alignment: .leading, spacing: 8) {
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
                        ForEach(phase.agents) { AgentRow(agent: $0, now: panel.now, options: options, marked: true) }
                    }
                }
                .padding(.leading, 12)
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
        HStack(spacing: 4) {
            if options.showModel { Text(item.use.modelName) }
            if options.showEffort { Text(item.use.effortName).foregroundStyle(.muted) }
            Text("× \(item.count)").foregroundStyle(.muted)
        }
        .font(Layout.font(11)).monospacedDigit().lineLimit(1)
        .padding(.horizontal, 8).padding(.vertical, 2)
        .background(tones.tag.fill(tones.fill))
        .accessibilityElement(children: .combine)
    }

    private var counts: [String] {
        [L("运行 \(workflow.running.count)"), L("完成 \(workflow.finished)")] + (workflow.failed > 0 ? [L("失败 \(workflow.failed)")] : [])
    }

    private var progress: String { (counts + (workflow.limited > 0 ? [L("受限 \(workflow.limited)")] : [])).joined(separator: Layout.gap) }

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

    /// 一格代表一个代理。运行为实心，完成为空心，失败与受限为菱形，不只靠颜色区分
    static func cell(_ outcome: AgentInfo.Outcome?, _ tones: Tones) -> some View {
        let shape = RoundedRectangle(cornerRadius: 2, style: .continuous)
        return Group {
            switch outcome {
            case nil: shape.fill(tones.running)
            case .done: shape.strokeBorder(tones.idle, lineWidth: 1.5)
            case .failed, .limited: shape.fill(tones.waiting).scaleEffect(0.78).rotationEffect(.degrees(45))
            }
        }
        .frame(width: 10, height: 10)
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
            Text(task.state?.label ?? L("云端")).font(Layout.font(12)).foregroundStyle(task.state == .waiting ? AnyShapeStyle(tones.waiting) : AnyShapeStyle(.muted)).fixedSize()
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
