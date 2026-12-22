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

/// 用量窗口：筛选、指标、走势图与明细表自上而下排列。
struct UsageWindowView: View {
    enum Listing: String, CaseIterable {
        case models, tools, sessions
        var title: String { self == .models ? "模型" : self == .tools ? "工具" : "会话" }
    }

    @ObservedObject private var store: UsageStore
    @ObservedObject private var live: LiveSessions
    @StateObject private var model: UsageModel
    @AppStorage("usage.listing") private var listing = Listing.models
    @State private var showsRequests = false
    @State private var picking = false
    private let openSettings: () -> Void
    private let openPricing: () -> Void
    @Environment(\.tones) private var tones

    private static let ranges: [UsageRange] = [.today, .week, .month, .all]

    init(store: UsageStore, live: LiveSessions, selection: String? = nil, openSettings: @escaping () -> Void, openPricing: @escaping () -> Void) {
        self.store = store
        self.live = live
        self.openSettings = openSettings
        self.openPricing = openPricing
        _model = StateObject(wrappedValue: {
            let model = UsageModel(store: store)
            model.selection = selection
            return model
        }())
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            filters
            if showsRequests {
                RequestsView(model: model, title: chosen.map(model.name(of:)) ?? "全部请求") { showsRequests = false }
            } else {
                detail
            }
        }
        .padding(.top, 14)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .onAppear { store.windowOpen = true; model.reload() }
        .onDisappear { store.windowOpen = false }
        .onChange(of: store.revision) { model.reload() }
    }

    private var chosen: SessionStats? { model.selection.flatMap { id in model.sessions.first { $0.sessionId == id } } }

    // MARK: 筛选

    private var filters: some View {
        HStack(spacing: 10) {
            Segments(label: "时间范围", items: Self.ranges.map { .init(value: Optional($0), title: ["当天", "7 天", "30 天", "全部"][Self.ranges.firstIndex(of: $0)!]) },
                     selection: Binding(get: { Self.ranges.contains(model.range) ? model.range : nil }, set: { if let next = $0 { model.range = next } }))
            Button { picking = true } label: { custom }
                .help("自定义范围").accessibilityLabel("自定义范围")
                .popover(isPresented: $picking, arrowEdge: .bottom) { RangePopover(range: $model.range) { picking = false } }
            if model.apps.count > 1 {
                Segments(label: "工具", items: [.init(value: String?.none, title: "全部")] + model.apps.map { app in
                    .init(value: Optional(app), title: UsageApp.name(of: app), icon: AnyView(ToolIcon(app: app, size: 16).foregroundStyle(.primary)), showsTitle: false)
                }, selection: $model.app)
            }
            Spacer(minLength: 8)
            if !showsRequests { Button("请求明细") { showsRequests = true }.disabled(model.detailTotals?.requests ?? 0 == 0) }
            Button { Task { await store.syncNow() } } label: {
                if store.syncing { ProgressView().controlSize(.mini) } else { Image(systemName: "arrow.clockwise") }
            }
            .disabled(store.syncing || store.client == nil)
            .help(store.lastSync.map { "重新扫描会话日志。上次扫描：\(UsageFormat.ago($0))" } ?? "扫描会话日志").accessibilityLabel("立即同步")
            Button(action: openSettings) { Image(systemName: "gearshape") }.help("用量设置").accessibilityLabel("用量设置")
        }
        .padding(.horizontal, 16)
    }

    @ViewBuilder private var custom: some View {
        if case .custom(let start, let end, let live) = model.range {
            Text("\(UsageDates.day(Int(start.timeIntervalSince1970))) 至\(live ? "今" : " " + UsageDates.day(Int(end.timeIntervalSince1970)))")
        } else { Image(systemName: "calendar") }
    }

    // MARK: 内容

    private var detail: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if let chosen { session(chosen) }
                if let problem = model.problem { Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting) }
                if let problem = store.problem, problem != model.problem { Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting) }
                if let totals = model.detailTotals {
                    UsageTiles(totals: totals, timing: model.timing("total"), metric: $model.metric, money: store.settings.money, extra: 3)
                    if totals.requests == 0 {
                        Text(store.syncing && store.lastSync == nil ? "正在首次扫描会话日志，可能需要一两分钟…" : "所选范围内暂无用量")
                            .foregroundStyle(.muted).frame(maxWidth: .infinity).padding(.vertical, 70).card(tones)
                    } else {
                        VStack(alignment: .leading, spacing: 10) {
                            HStack {
                                Text("\(model.metric.title) · \(model.unit)").fontWeight(.semibold)
                                Spacer()
                                if chosen == nil, model.metric.isAdditive, let comparison { Text(comparison).foregroundStyle(.muted).monospacedDigit() }
                            }
                            .font(Layout.font(12))
                            UsageTrend(bars: model.bars, groups: model.groups, metric: model.metric, money: store.settings.money, style: store.settings.trendChart, height: 212)
                        }
                        .padding(14).card(tones)
                        if chosen == nil {
                            Segments(label: "明细", items: Listing.allCases.map { .init(value: $0, title: $0.title) }, selection: $listing)
                        }
                        UsageTable(model: model, listing: chosen == nil ? listing : .models, running: Set(live.running.keys), openPricing: openPricing) { model.selection = $0 }
                    }
                } else if model.problem == nil {
                    ProgressView().controlSize(.small).frame(maxWidth: .infinity).padding(.vertical, 90)
                }
            }
            .padding(.horizontal, 16).padding(.bottom, 16)
        }
        .scrollBounceBehavior(.basedOnSize)
    }

    /// 只看某个会话时，标明名称并可返回。
    private func session(_ chosen: SessionStats) -> some View {
        HStack(spacing: 8) {
            Button { model.selection = nil } label: { Image(systemName: "chevron.left") }.help("返回全部用量").accessibilityLabel("返回全部用量")
            ToolIcon(app: chosen.appType, size: 18).foregroundStyle(.primary)
            Text(model.name(of: chosen)).font(Layout.font(15, .semibold)).lineLimit(1).truncationMode(.tail)
            if let state = live.running[chosen.sessionId]?.state { Text(state.label).foregroundStyle(tones.running) }
            Spacer(minLength: 8)
            if let link = model.names[chosen.sessionId]?.link { Button("打开会话") { NSWorkspace.shared.open(link) } }
        }
    }

    private var comparison: String? {
        let metric = model.metric.additive
        guard let before = model.previous?.value(metric), let now = model.totals?.value(metric), before > 0 else { return nil }
        let change = (now - before) / before * 100, what = metric == .tokens ? "Tokens " : metric.title
        let than = model.range == .today ? "昨天此时" : model.range == .week ? "上一个 7 天" : model.range == .month ? "上一个 30 天" : "上一时段"
        if change >= 200 { return "\(what)为\(than)的 \(MoneyFormat.trimmed(now / before, digits: 1)) 倍" }
        return abs(change) < 1 ? "\(what)与\(than)相当" : "\(what)比\(than)\(change > 0 ? "多" : "少") \(MoneyFormat.grouped(String(format: "%.0f", abs(change))))%"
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
            DatePicker("开始", selection: $start, in: ...Date())
            DatePicker("结束", selection: $end, in: ...Date()).disabled(live)
            Toggle("截至当前时间", isOn: $live)
            if !live, end <= start { Text("结束时间须晚于开始时间").font(Layout.font(11)).foregroundStyle(.red) }
            HStack {
                Spacer()
                Button("取消", action: close).keyboardShortcut(.cancelAction)
                Button("确定") {
                    range = .custom(start: start, end: end, liveEnd: live)
                    close()
                }
                .keyboardShortcut(.defaultAction).disabled(!live && end <= start)
            }
        }
        .padding(16)
        .fixedSize()
    }
}
