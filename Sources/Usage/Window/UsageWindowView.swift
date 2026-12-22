import SwiftUI

/// 正在运行的会话，用于在用量中标明。只在运行状态变化时更新。
@MainActor
final class LiveSessions: ObservableObject {
    @Published private(set) var running: [String: SessionInfo] = [:]

    func receive(_ snapshot: Snapshot) {
        let next = Dictionary(snapshot.sessions.filter(\.state.isActive).map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        if next.mapValues(\.state) != running.mapValues(\.state) { running = next }
    }
}

// 版式参考 cc-switch（MIT）的 src/components/usage/UsageDashboard.tsx

/// 用量统计：页头、筛选、概览（指标与走势图同在一块）、明细，自上而下排列。
struct UsageWindowView: View {
    enum Listing: String, CaseIterable {
        case models, tools, sessions, requests
        /// 标签；英文用复数，表头用单数
        var title: String { name("Models", "Tools", "Sessions", "Requests") }
        var heading: String { name("Model", "Tool", "Session", "Request") }

        private func name(_ english: String...) -> String {
            if Language.current == .english { return english[Self.allCases.firstIndex(of: self)!] }
            switch self {
            case .models: return L("模型")
            case .tools: return L("工具")
            case .sessions: return L("会话")
            case .requests: return L("请求明细")
            }
        }
    }

    @ObservedObject private var store: UsageStore
    @ObservedObject private var live: LiveSessions
    @ObservedObject private var model: UsageModel
    @AppStorage("usage.listing") private var remembered = Listing.models
    @State private var picking = false
    @State private var width: CGFloat = 1000
    @State private var search = ""
    @State private var requests = 0
    private let openSettings: () -> Void
    private let openPricing: () -> Void
    @Environment(\.tones) private var tones

    private static let ranges: [UsageRange] = [.today, .week, .month, .all]

    /// model 由主窗口持有，切换页面后仍保留所选的范围与筛选
    init(model: UsageModel, live: LiveSessions, openSettings: @escaping () -> Void, openPricing: @escaping () -> Void) {
        self.model = model
        self.live = live
        store = model.store
        self.openSettings = openSettings
        self.openPricing = openPricing
    }

    var body: some View {
        Page(title: MainPage.usage.title) { bar } content: {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    ForEach(problems, id: \.self) { Label($0, systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting) }
                    if let totals = model.detailTotals {
                        overview(totals)
                        if totals.requests > 0 { detail }
                    } else if model.problem == nil {
                        ProgressView().controlSize(.small).frame(maxWidth: .infinity).padding(.vertical, 120)
                    }
                }
                .padding(.horizontal, 20).padding(.top, 2).padding(.bottom, 20)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .onGeometryChange(for: CGFloat.self, of: \.size.width) { width = $0 }
        .onAppear { store.viewers += 1; model.reload() }
        .onDisappear { store.viewers -= 1 }
        .onChange(of: store.revision) { model.reload() }
    }

    private var chosen: SessionStats? { model.selection.flatMap { id in model.sessions.first { $0.sessionId == id } } }
    private var problems: [String] { Array(Set([model.problem, store.problem].compactMap { $0 })).sorted() }

    // MARK: 顶栏

    /// 筛选与操作，均浮在正文之上。
    @ViewBuilder private var bar: some View {
        if let chosen { session(chosen) }
        Segments(label: L("时间范围"), items: Self.ranges.map { .init(value: Optional($0), title: [L("当天"), L("7 天"), L("30 天"), L("全部")][Self.ranges.firstIndex(of: $0)!]) },
                 selection: Binding(get: { Self.ranges.contains(model.range) ? model.range : nil }, set: { if let next = $0 { model.range = next } }), look: .floating)
        Button { picking = true } label: { custom }
            .buttonStyle(GlassButtonStyle(icon: model.range.key != nil))
            .help(L("自定义范围")).accessibilityLabel(L("自定义范围"))
            .popover(isPresented: $picking, arrowEdge: .bottom) { RangePopover(range: $model.range) { picking = false } }
        // 已选的工具在此范围内没有用量时仍然列出，以便取消
        let apps = model.apps + (model.app.map { model.apps.contains($0) ? [] : [$0] } ?? [])
        if apps.count > 1 || model.app != nil {
            Segments(label: L("工具"), items: [.init(value: String?.none, title: L("全部"))] + apps.map { app in
                .init(value: Optional(app), title: UsageApp.name(of: app), icon: AnyView(ToolIcon(app: app, size: 16).foregroundStyle(tones.text)), showsTitle: false)
            }, selection: $model.app, look: .floating)
        }
        Button { Task { await store.syncNow() } } label: {
            HStack(spacing: 6) {
                if store.syncing { ProgressView().controlSize(.mini) } else { Image(systemName: "arrow.clockwise").font(Layout.font(11, .medium)) }
                TimelineView(.periodic(from: .now, by: 30)) { context in
                    Text(store.syncing ? L("正在同步") : store.lastSync.map { UsageFormat.ago($0, now: context.date) } ?? L("同步")).monospacedDigit()
                }
            }
        }
        .buttonStyle(GlassButtonStyle())
        .disabled(store.syncing || store.client == nil)
        .help(L("上次扫描会话日志的时间，点按重新扫描")).accessibilityLabel(L("立即同步"))
        Button(action: openSettings) { Image(systemName: "slider.horizontal.3") }
            .buttonStyle(GlassButtonStyle(icon: true)).help(L("用量设置")).accessibilityLabel(L("用量设置"))
    }

    private var custom: some View {
        HStack(spacing: 6) {
            Image(systemName: "calendar")
            if case .custom(let start, let end, let live) = model.range {
                let from = UsageDates.day(Int(start.timeIntervalSince1970))
                Text(live ? L("\(from) 至今") : L("\(from) 至 \(UsageDates.day(Int(end.timeIntervalSince1970)))"))
            }
        }
    }

    /// 只看某个会话时，在筛选栏中标明，可取消。
    private func session(_ chosen: SessionStats) -> some View {
        HStack(spacing: 6) {
            if let state = live.running[chosen.sessionId]?.state { Circle().fill(tones.running).frame(width: 7, height: 7).help(state.label).accessibilityLabel(state.label) }
            ToolIcon(app: chosen.appType, size: 15).foregroundStyle(tones.text)
            Text(model.name(of: chosen)).font(Layout.font(12, .medium)).lineLimit(1).truncationMode(.tail)
            if let link = model.names[chosen.sessionId]?.link {
                Button { NSWorkspace.shared.open(link) } label: { Image(systemName: "arrow.up.forward.app").font(Layout.font(11)) }.help(L("打开会话")).accessibilityLabel(L("打开会话"))
            }
            Button { model.selection = nil } label: { Image(systemName: "xmark").font(Layout.font(9, .bold)) }.help(L("查看全部用量")).accessibilityLabel(L("查看全部用量"))
        }
        .buttonStyle(QuietButtonStyle(padding: 0))
        .padding(.leading, 12).padding(.trailing, 3)
        .frame(height: Layout.size(28))
        .background(tones.pill.fill(tones.selection))
        .frame(maxWidth: Layout.size(240), alignment: .trailing).fixedSize()
    }

    // MARK: 概览

    private func overview(_ totals: UsageModel.Totals) -> some View {
        VStack(spacing: 0) {
            UsageMetrics(totals: totals, timing: model.timing("total"), metric: $model.metric, money: store.settings.money, narrow: width < 860)
            if totals.requests == 0 {
                Text(store.syncing && store.lastSync == nil ? L("正在首次扫描会话日志，可能需要一两分钟…") : L("所选范围内暂无用量"))
                    .foregroundStyle(.muted).frame(maxWidth: .infinity).padding(.vertical, 90)
            } else {
                VStack(alignment: .leading, spacing: 14) {
                    HStack {
                        Text("\(model.metric.title) · \(model.unit)").fontWeight(.medium)
                        Spacer()
                        if chosen == nil, model.metric.isAdditive, let comparison { Text(comparison).monospacedDigit() }
                    }
                    .font(Layout.font(11)).foregroundStyle(.muted)
                    UsageTrend(bars: model.bars, groups: model.groups, metric: model.metric, money: store.settings.money, style: store.settings.trendChart, height: 206)
                }
                .padding(.horizontal, 18).padding(.top, 24).padding(.bottom, 16)
            }
        }
        .card(tones)
    }

    private var comparison: String? {
        let metric = model.metric.additive
        guard let before = model.previous?.value(metric), let now = model.totals?.value(metric), before > 0 else { return nil }
        let change = (now - before) / before * 100
        let than = model.range == .today ? L("昨天此时") : model.range == .week ? L("上一个 7 天") : model.range == .month ? L("上一个 30 天") : L("上一时段")
        if change >= 200 { return L("为\(than)的 \(MoneyFormat.trimmed(now / before, digits: 1)) 倍") }
        if abs(change) < 1 { return L("与\(than)相当") }
        let percent = MoneyFormat.grouped(String(format: "%.0f", abs(change)))
        return change > 0 ? L("比\(than)多 \(percent)%") : L("比\(than)少 \(percent)%")
    }

    // MARK: 明细

    /// 会话较多时才提供搜索
    private func searches(_ listing: Listing) -> Bool { listing == .sessions && model.sessions.count > 12 }

    private var detail: some View {
        let shown = chosen == nil ? Listing.allCases : [.models, .requests], listing = shown.contains(remembered) ? remembered : .models
        let counts: [Listing: Int] = [.models: Set(model.combinations.map { "\($0.app)|\($0.model)" }).count, .tools: Set(model.combinations.map(\.app)).count,
                                      .sessions: model.sessions.count, .requests: requests]
        return VStack(spacing: 0) {
            HStack(spacing: 12) {
                Segments(label: L("明细"), items: shown.map { .init(value: $0, title: $0.title, count: $0 == .requests && requests == 0 ? nil : counts[$0]) },
                         selection: Binding(get: { listing }, set: { remembered = $0 }))
                Spacer(minLength: 0)
                if searches(listing) {
                    SearchField(prompt: L("搜索会话"), text: $search, width: 170)
                } else if listing == .requests { RequestColumnsMenu() }
            }
            .padding(.horizontal, 14).padding(.top, 14).padding(.bottom, 6)
            if listing == .requests {
                RequestsTable(model: model)
            } else {
                UsageTable(model: model, listing: listing, search: searches(listing) ? search : "", running: Set(live.running.keys), openPricing: openPricing) { model.selection = $0 }
            }
        }
        .card(tones)
        .task(id: RequestQuery(model: model, page: 0, size: 1)) {
            let query = RequestQuery(model: model, page: 0, size: 1)
            if let found = try? await query.load(model.store.client), !Task.isCancelled { requests = found.total }
        }
    }
}

/// 自定义起止时间。
private struct RangePopover: View {
    @Binding var range: UsageRange
    var close: () -> Void
    @State private var start: Date
    @State private var end: Date
    @State private var live: Bool

    init(range: Binding<UsageRange>, close: @escaping () -> Void) {
        _range = range
        self.close = close
        let (from, to) = range.wrappedValue.resolve()
        var follows = true
        if case .custom(_, _, let live) = range.wrappedValue { follows = live }
        _start = State(initialValue: from == 0 ? Calendar.current.date(byAdding: .month, value: -3, to: Calendar.current.startOfDay(for: Date()))! : Date(timeIntervalSince1970: TimeInterval(from)))
        _end = State(initialValue: Date(timeIntervalSince1970: TimeInterval(to)))
        _live = State(initialValue: follows)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            DatePicker(L("开始"), selection: $start, in: ...Date())
            DatePicker(L("结束"), selection: $end, in: ...Date()).disabled(live)
            Toggle(L("截至当前时间"), isOn: $live).toggleStyle(.checkbox)
            if !live, end <= start { Text(L("结束时间须晚于开始时间")).font(Layout.font(11)).foregroundStyle(.red) }
            HStack {
                Spacer()
                Button(L("取消"), action: close).keyboardShortcut(.cancelAction)
                Button(L("确定")) {
                    range = .custom(start: start, end: end, liveEnd: live)
                    close()
                }
                .keyboardShortcut(.defaultAction).buttonStyle(PrimaryButtonStyle()).disabled(!live && end <= start)
            }
        }
        .padding(16)
        .fixedSize()
    }
}
