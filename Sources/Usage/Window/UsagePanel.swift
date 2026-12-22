import SwiftUI

/// 面板的用量页：合计、模型构成与用量最多的会话。
struct UsagePanelTab: View {
    @ObservedObject private var store: UsageStore
    @ObservedObject private var panel: PanelModel
    @ObservedObject private var live: LiveSessions
    @StateObject private var model: UsageModel
    @State private var expanded: Set<String> = []
    private let open: (String?) -> Void
    private let openPricing: () -> Void
    @Environment(\.tones) private var tones

    private static let ranges: [UsageRange] = [.today, .week, .month, .all]
    private static let shown = 5

    /// open 打开用量窗口，并选中给定的会话
    init(store: UsageStore, panel: PanelModel, live: LiveSessions, openPricing: @escaping () -> Void, open: @escaping (String?) -> Void) {
        self.store = store
        self.panel = panel
        self.live = live
        self.open = open
        self.openPricing = openPricing
        _model = StateObject(wrappedValue: UsageModel(store: store, compact: true))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Segments(label: "时间范围", items: Self.ranges.map { .init(value: $0, title: ["当天", "7 天", "30 天", "全部"][Self.ranges.firstIndex(of: $0)!]) }, selection: $model.range, compact: true)
                Spacer()
                Button("用量详情") { open(nil) }.controlSize(.small)
            }
            .padding(.horizontal, Layout.inset)
            if let problem = store.problem {
                Label(problem, systemImage: "exclamationmark.triangle.fill").font(Layout.font(12)).foregroundStyle(tones.waiting).lineLimit(2).padding(.horizontal, Layout.inset)
            }
            if let totals = model.totals {
                UsageTiles(totals: totals, timing: model.timing("total"), metric: $model.metric, money: store.settings.money)
                if totals.requests > 0 {
                    UsageTrend(bars: model.bars, groups: model.groups, metric: model.metric, money: store.settings.money, style: store.settings.trendChart, showsLegend: false)
                        .padding(.horizontal, 12).padding(.vertical, 12).card(tones)
                }
                if !unpriced.isEmpty {
                    HStack(spacing: 8) {
                        Text("\(unpriced.joined(separator: "、"))尚无价格，费用未计入").font(Layout.font(12)).foregroundStyle(tones.waiting).lineLimit(1).truncationMode(.middle)
                        Button("设定价格", action: openPricing).controlSize(.small).fixedSize()
                    }
                    .padding(.horizontal, Layout.inset)
                }
                list
            } else {
                Text(model.problem ?? "正在读取…").foregroundStyle(.muted).frame(maxWidth: .infinity).padding(.vertical, 60)
            }
        }
        .padding(.horizontal, Layout.margin)
        .padding(.top, 12)
        .onAppear { if panel.visible || store.client?.backend is DemoBackend { model.reload() } }
        .onChange(of: panel.visible) { if panel.visible { model.reload() } }
        .onChange(of: store.revision) { if panel.visible { model.reload() } }
    }

    /// 有用量而没有价格的模型
    private var unpriced: [String] { Array(Set(model.combinations.filter(\.unpriced).map { ModelName.display($0.model) })).sorted() }

    private var list: some View {
        let groups = model.modelGroups, mixed = Set(groups.map(\.app)).count > 1
        return VStack(spacing: 0) {
            if groups.isEmpty {
                Text(store.syncing && store.lastSync == nil ? "正在首次扫描会话日志，可能需要一两分钟…" : "所选范围内暂无用量").foregroundStyle(.muted).frame(maxWidth: .infinity).padding(.vertical, 40)
            }
            ForEach(groups.prefix(Self.shown)) { group in
                let several = group.efforts.count > 1, open = expanded.contains(group.id)
                Button { if several, expanded.remove(group.id) == nil { expanded.insert(group.id) } } label: {
                    HStack(spacing: 7) {
                        RoundedRectangle(cornerRadius: 2).fill(tones.series(model.color(of: group.model))).frame(width: 9, height: 9)
                        if mixed { ToolIcon(app: group.app, size: 16).foregroundStyle(.primary) }
                        Text(ModelName.display(group.model)).lineLimit(1).truncationMode(.middle)
                        if several {
                            Image(systemName: "chevron.down").font(Layout.font(9, .semibold)).foregroundStyle(.muted).rotationEffect(.degrees(open ? 0 : -90))
                        } else if let effort = group.efforts.first?.effort { Text(effort).foregroundStyle(.muted).lineLimit(1) }
                        Spacer(minLength: 8)
                        amounts(group.tokens, group.cost)
                    }
                    .padding(.horizontal, 12).padding(.vertical, 6).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityValue(several ? open ? "已展开" : "已收起" : "")
                if several, open {
                    ForEach(group.efforts) { item in
                        HStack(spacing: 7) {
                            Text(item.effort ?? "未记录 effort")
                            Spacer(minLength: 8)
                            amounts(item.tokens, item.cost)
                        }
                        .foregroundStyle(.muted).padding(.leading, 12 + 16 + (mixed ? 23 : 0)).padding(.trailing, 12).padding(.vertical, 4)
                        .accessibilityElement(children: .combine)
                    }
                }
            }
        }
        .padding(.vertical, 5)
        .frame(maxWidth: .infinity)
        .card(tones)
    }

    private func amounts(_ tokens: Int, _ cost: Double) -> some View {
        Group {
            Text(UsageFormat.tokens(tokens)).frame(width: Layout.size(70), alignment: .trailing)
            Text(store.settings.money.full(cost, digits: 2)).foregroundStyle(.muted).frame(width: Layout.size(104), alignment: .trailing)
        }
        .monospacedDigit().lineLimit(1)
    }
}

/// 面板会话页顶部的今日用量，显示设置中选定的项目。
struct TodayUsage: View {
    @ObservedObject var store: UsageStore
    @ObservedObject var panel: PanelModel
    @State private var summary: UsageSummary?

    private struct Key: Equatable { var visible: Bool; var revision: Int; var day: Date }

    var body: some View {
        Group {
            if !store.settings.todayItems.isEmpty, let summary {
                Text("今日  " + store.settings.todayItems.map { text($0, summary) }.joined(separator: "  ·  ")).monospacedDigit().foregroundStyle(.muted).lineLimit(1)
            } else {
                Color.clear.frame(height: 0)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .task(id: Key(visible: panel.visible, revision: store.revision, day: Calendar.current.startOfDay(for: panel.now))) {
            guard !store.settings.todayItems.isEmpty, panel.visible || store.client?.backend is DemoBackend, let client = store.client else { return }
            if let latest = try? await client.summary(.today), !Task.isCancelled { summary = latest }
        }
    }

    private func text(_ item: TodayItem, _ s: UsageSummary) -> String {
        switch item {
        case .cost: return store.settings.money.full(s.totalCost.value, digits: 2)
        case .tokens: return UsageFormat.tokens(s.realTotalTokens) + " Tokens"
        case .requests: return UsageFormat.integer(s.totalRequests) + " 次请求"
        case .hitRate: return "缓存命中 " + UsageFormat.percent(s.cacheHitRate)
        }
    }
}
