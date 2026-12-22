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
    static var time: CGFloat { 70 * scale }
    static let gutter: CGFloat = 20
    /// 卡片与面板边缘的距离；卡片内的文字再缩进 inset，与卡片外的文字对齐
    static let margin: CGFloat = 8
    static let inset: CGFloat = 12

    /// 以默认的层级表示：11 为说明，13 为正文，更大的为标题。
    static func points(_ size: CGFloat) -> CGFloat {
        let body = CGFloat(fonts.body), note = CGFloat(fonts.note)
        return size <= 11 ? note + size - 11 : size < 13 ? max(note, body - 1) : body + size - 13
    }
    static func font(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font { .system(size: points(size), weight: weight) }
    /// 合计一类的大号数字
    static func figure(_ extra: CGFloat = 0) -> Font { .system(size: CGFloat(fonts.figure) + extra, weight: .semibold) }
    /// 面板在此宽度以下，名称会被各列挤掉
    static func minimumWidth(_ fonts: AppSettings.Fonts) -> Int { Int((216 * CGFloat(fonts.body) / 13 + 230).rounded(.up)) }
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
            if pages.count > 1 {
                Segments(label: "页面", items: pages.map { page in
                    .init(value: page, title: page.title, icon: AnyView(Image(systemName: page.symbol).font(Layout.font(11, .medium))))
                }, selection: Binding(get: { page }, set: { remembered = $0 }))
                .padding(.top, 12)
            }
            switch page {
            case .sessions: sessions
            case .performance: PerformanceView(panel: panel, model: app.performance, limit: options.maximumHeight)
            case .usage:
                UsagePanelTab(store: app.usage, panel: panel, live: app.live, openPricing: { app.openPricing() }) { app.openUsage($0) }
            }
            FooterView { app.openSettings() }
                .padding(.horizontal, Layout.gutter)
                .padding(.vertical, 9)
        }
        .frame(width: Layout.width)
        .font(Layout.font(13))
        .id("\(options.fonts) \(options.width)")
        .onGeometryChange(for: CGFloat.self, of: \.size.height) { panel.panelHeight = $0 }
        .background(WindowReader { [weak panel] window in
            // 视图移动过程中不可直接改动状态，延后一拍。
            DispatchQueue.main.async { panel?.attach(to: window) }
        })
        .onChange(of: panel.visible) {
            if panel.visible, let opening = options.openingPage, pages.contains(opening) { remembered = opening }
        }
    }

    private var sessions: some View {
        let options = settings.value.sessions
        var shown = panel.snapshot
        if !options.showIdle { shown.sessions.removeAll { !$0.state.isActive } }
        return VStack(spacing: 0) {
            if options.showToday {
                TodayUsage(store: app.usage, panel: panel)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, Layout.gutter)
                    .padding(.top, 10)
            }
            if options.showSummary {
                SummaryView(snapshot: panel.snapshot)
                    .padding(.horizontal, Layout.gutter)
                    .padding(.vertical, 12)
            } else {
                Color.clear.frame(height: 10)
            }
            if shown.sessions.isEmpty {
                Text(!panel.loaded ? "正在读取…" : panel.snapshot.sessions.isEmpty ? "当前没有打开的会话" : "当前没有运行中的会话")
                    .foregroundStyle(.muted)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 36)
                    .card(tones)
                    .padding(.horizontal, Layout.margin)
            } else {
                ScrollView {
                    SessionList(sessions: shown.sessions, panel: panel, options: options)
                        .onGeometryChange(for: CGFloat.self, of: \.size.height) { panel.listHeight = $0 }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(height: panel.visibleHeight(of: panel.listHeight, limit: settings.value.panel.maximumHeight))
                .card(tones)
                .clipShape(RoundedRectangle(cornerRadius: tones.corner + 2, style: .continuous))
                .padding(.horizontal, Layout.margin)
            }
        }
    }
}

extension AppModel {
    /// 选中给定的会话；nil 为全部
    func openUsage(_ session: String? = nil) {
        // 窗口已打开时重新建立内容，以切换到所选的会话。
        windows.show(.usage, replacing: session != nil) {
            Themed(settings: self.settings) {
                UsageWindowView(store: self.usage, live: self.live, selection: session, openSettings: { [weak self] in self?.openSettings(.usage) }, openPricing: { [weak self] in self?.openPricing() })
            }
        }
    }

    func openSettings(_ page: SettingsPage? = nil) {
        if let page { UserDefaults.standard.set(page.rawValue, forKey: "settingsPage") }
        windows.show(.settings) { Themed(settings: self.settings, rebuilds: false) { SettingsView(app: self) } }
    }

    func openPricing() {
        windows.show(.pricing) { Themed(settings: self.settings) { PricingView(store: self.usage) } }
    }
}

struct SummaryView: View {
    var snapshot: Snapshot
    @Environment(\.tones) private var tones

    var body: some View {
        let agents = snapshot.agents
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text("\(agents.count) 个代理运行中")
                    .font(Layout.font(15, .semibold))
                Spacer()
                Text((snapshot.workflowCount > 0 ? "\(snapshot.workflowCount) 个 workflow，" : "") + "\(snapshot.runningSessions) / \(snapshot.sessions.count) 个会话")
                    .foregroundStyle(.muted)
                    .monospacedDigit()
                    .help("运行中的 workflow 数；运行中的会话数 / 打开的会话总数")
            }
            if snapshot.waitingSessions > 0 {
                Label("\(snapshot.waitingSessions) 个会话等待处理", systemImage: "exclamationmark.bubble.fill")
                    .font(Layout.font(12)).foregroundStyle(tones.waiting)
            }
            let uses = UseCount.tally(agents)
            ForEach(uses) { item in
                HStack(spacing: 0) {
                    Text(item.use.modelName).lineLimit(1).truncationMode(.middle).padding(.trailing, 6).frame(width: Layout.model, alignment: .leading)
                    Text(item.use.effortName).foregroundStyle(.muted).frame(width: Layout.effort, alignment: .leading)
                    if uses.count > 1 {
                        ShareBar(share: Double(item.count) / Double(max(agents.count, 1)))
                    } else {
                        Spacer()
                    }
                    Text("\(item.count)").frame(width: Layout.size(34), alignment: .trailing)
                }
                .font(Layout.font(12))
                .monospacedDigit()
                .help(item.use.model ?? "尚未取得模型")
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
                Capsule().fill(tones.track)
                Capsule().fill(.tint).frame(width: max(4, box.size.width * share))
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
                    SessionRow(session: session, now: panel.now, options: options)
                        .padding(.vertical, 6)
                        .opacity(0.7)
                }
                // 连续的空闲会话之间不加分隔线。
                if index + 1 < sessions.count, session.state.isActive || sessions[index + 1].state.isActive {
                    Rule().padding(.leading, Layout.inset)
                }
            }
        }
        .padding(.vertical, 4)
    }
}

private struct SessionBlock: View {
    @Environment(\.tones) private var tones
    var session: SessionInfo
    @ObservedObject var panel: PanelModel
    var options: AppSettings.Sessions

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            SessionRow(session: session, now: panel.now, options: options)
            if session.state == .waiting {
                Text(session.waitingReason)
                    .font(Layout.font(12)).foregroundStyle(tones.waiting)
                    .padding(.leading, Layout.inset + 39)
            }
            if options.showCommands, session.commands > 0 {
                Text("后台命令 \(session.commands) 个")
                    .font(Layout.font(12)).foregroundStyle(.muted)
                    .padding(.leading, Layout.inset + 39)
            }
            ForEach(session.workflows) { WorkflowBlock(workflow: $0, panel: panel, options: options) }
            if options.showCloud { ForEach(session.cloud) { CloudRow(task: $0) } }
            ForEach(session.agents) { AgentRow(agent: $0, now: panel.now, indent: 39 + CGFloat($0.depth) * 14, options: options) }
        }
        .padding(.vertical, 8)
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

private struct SessionRow: View {
    var session: SessionInfo
    var now: Date
    var options: AppSettings.Sessions

    var body: some View {
        HStack(spacing: 8) {
            StateDot(state: session.state)
            if options.showTags { ToolIcon(app: session.tool.rawValue, size: 17).foregroundStyle(.primary) }
            Text(session.name).fontWeight(.semibold).lineLimit(1).truncationMode(.tail)
            if options.showTags, session.ultracode { Tag(text: "Ultracode") }
            Spacer(minLength: 8)
            UseColumns(model: session.use.modelName, effort: session.use.effortName,
                       time: session.state == .busy ? Elapsed.text(from: session.stateSince, to: now) : shortState,
                       options: options, dimmed: false)
        }
        .padding(.horizontal, Layout.inset)
        .contentShape(Rectangle())
        .onTapGesture { if options.openOnClick, let link = session.link { NSWorkspace.shared.open(link) } }
        .accessibilityElement(children: .combine)
        .accessibilityValue(session.state.label)
        .accessibilityAddTraits(session.link == nil || !options.openOnClick ? [] : .isLink)
        .help("\(session.name)\n工具：\(session.tool.name)\n状态：\(session.state.label)，已持续 \(Elapsed.text(from: session.stateSince, to: now))\n模型：\(session.use.model ?? "未知")，effort：\(session.use.effort ?? "未知")\n进程 \(session.pid)" + (session.link == nil || !options.openOnClick ? "" : "\n点按可在 \(session.tool.name) 中打开"))
    }

    private var shortState: String {
        switch session.state {
        case .background: return "后台"
        case .waiting: return "等待处理"
        default: return session.state.label
        }
    }
}

struct Tag: View {
    var text: String
    @Environment(\.tones) private var tones

    var body: some View {
        Text(text)
            .font(Layout.font(10, .medium))
            .foregroundStyle(.muted)
            .padding(.horizontal, 5).padding(.vertical, 1)
            .background(tones.track, in: Capsule())
            .fixedSize()
    }
}

private struct StateDot: View {
    var state: SessionState
    @Environment(\.tones) private var tones

    var body: some View {
        Circle()
            .fill(color)
            .frame(width: 8, height: 8)
    }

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

    var body: some View {
        // 默认展开时，记录的是用户收起的项目。
        let expanded = panel.expanded.contains(workflow.id) != options.expandWorkflows
        let uses = UseCount.tally(workflow.running)
        VStack(alignment: .leading, spacing: 5) {
            Button {
                panel.toggle(workflow.id)
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: "chevron.right")
                        .font(Layout.font(9, .semibold))
                        .foregroundStyle(.muted)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                        .frame(width: 10)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(workflow.name).lineLimit(1).truncationMode(.middle)
                        Text(progress).font(Layout.font(11)).foregroundStyle(.muted).monospacedDigit().lineLimit(1)
                    }
                    Spacer(minLength: 8)
                    UseColumns(model: uses.count == 1 ? uses[0].use.modelName : uses.isEmpty ? "—" : "\(uses.count) 种",
                               effort: uses.count == 1 ? uses[0].use.effortName : "",
                               time: Elapsed.text(from: workflow.startedAt, to: panel.now), options: options)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(expanded ? "已展开" : "已收起")
            .padding(.leading, 35).padding(.trailing, Layout.inset)
            .help("workflow：\(workflow.name)\n运行 \(workflow.running.count)，完成 \(workflow.finished)" + (workflow.failed > 0 ? "，失败 \(workflow.failed)" : "") + (workflow.limited > 0 ? "\n\(workflow.limited) 个代理因请求出错停下，多为达到用量上限，恢复后会重试" : ""))

            if expanded {
                ForEach(phases, id: \.name) { phase in
                    if !phase.name.isEmpty {
                        Text(phase.name)
                            .font(Layout.font(11)).foregroundStyle(.muted)
                            .padding(.leading, 51).padding(.top, 2)
                    }
                    ForEach(phase.agents) { AgentRow(agent: $0, now: panel.now, indent: 39, options: options) }
                }
            } else if uses.count > 1 {
                ForEach(uses) { item in
                    HStack(spacing: 0) {
                        Spacer(minLength: 0)
                        Text("\(item.count) 个").font(Layout.font(12)).foregroundStyle(.muted).monospacedDigit().padding(.trailing, 10)
                        UseColumns(model: item.use.modelName, effort: item.use.effortName, time: "", options: options)
                    }
                    .padding(.trailing, Layout.inset)
                }
            }
        }
    }

    private var progress: String {
        "运行 \(workflow.running.count) · 完成 \(workflow.finished)" + (workflow.failed > 0 ? " · 失败 \(workflow.failed)" : "") + (workflow.limited > 0 ? " · 受限 \(workflow.limited)" : "")
    }

    private var phases: [(name: String, agents: [AgentInfo])] {
        var order: [String] = []
        var groups: [String: [AgentInfo]] = [:]
        for agent in workflow.running {
            let phase = agent.phase ?? ""
            if groups[phase] == nil { order.append(phase) }
            groups[phase, default: []].append(agent)
        }
        return order.map { ($0, groups[$0] ?? []) }
    }
}

private struct CloudRow: View {
    var task: CloudTask

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "cloud").font(Layout.font(11)).foregroundStyle(.muted)
            Text(task.title).lineLimit(1).truncationMode(.tail)
            Spacer(minLength: 8)
            Text("云端").font(Layout.font(12)).foregroundStyle(.muted)
        }
        .padding(.leading, Layout.inset + 39).padding(.trailing, Layout.inset)
        .contentShape(Rectangle())
        .onTapGesture { if let link = task.link { NSWorkspace.shared.open(link) } }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isLink)
        .help("\(task.title)\n云端会话的状态无法从本机得知，点按可在浏览器中打开")
    }
}

private struct AgentRow: View {
    @Environment(\.tones) private var tones
    var agent: AgentInfo
    var now: Date
    var indent: CGFloat
    var options: AppSettings.Sessions

    var body: some View {
        HStack(spacing: 6) {
            Text(agent.title).lineLimit(1).truncationMode(.tail)
            if let quiet {
                Text("\(quiet)无输出").font(Layout.font(11)).foregroundStyle(tones.waiting).fixedSize()
            }
            Spacer(minLength: 8)
            UseColumns(model: agent.use.modelName, effort: agent.use.effortName, time: Elapsed.text(from: agent.startedAt, to: now), options: options)
        }
        .padding(.leading, Layout.inset + indent).padding(.trailing, Layout.inset)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .help([agent.title, agent.type.map { "类型：\($0)" }, agent.use.model.map { "模型：\($0)" },
               agent.lastActivity.map { "最近输出：\(Elapsed.text(from: $0, to: now))前" }].compactMap { $0 }.joined(separator: "\n"))
    }

    private var quiet: String? {
        guard options.quietMinutes > 0, let last = agent.lastActivity, now.timeIntervalSince(last) > Double(options.quietMinutes) * 60 else { return nil }
        return Elapsed.text(from: last, to: now)
    }
}

private struct FooterView: View {
    var openSettings: () -> Void

    var body: some View {
        HStack {
            Button("设置…", action: openSettings)
            Spacer()
            Button("退出") { NSApplication.shared.terminate(nil) }
        }
        .buttonStyle(.borderless)
        .font(Layout.font(12))
    }
}
