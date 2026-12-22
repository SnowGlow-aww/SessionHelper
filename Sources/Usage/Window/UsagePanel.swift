import SwiftUI

/// 面板的用量页：合计、走势图与模型构成。
struct UsagePanelTab: View {
    @ObservedObject private var store: UsageStore
    @ObservedObject private var panel: PanelModel
    @StateObject private var model: UsageModel
    @State private var expanded: Set<String> = []
    private let openPricing: () -> Void
    @Environment(\.tones) private var tones
    @Environment(\.accessibilityReduceMotion) private var still

    private static let ranges: [UsageRange] = [.today, .week, .month, .all]
    private static let metrics: [UsageMetric] = [.tokens, .cost, .requests, .hitRate, .speed, .firstToken]
    private static let shown = 5

    init(store: UsageStore, panel: PanelModel, openPricing: @escaping () -> Void) {
        self.store = store
        self.panel = panel
        self.openPricing = openPricing
        _model = StateObject(wrappedValue: UsageModel(store: store, compact: true))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Segments(label: L("时间范围"), items: Self.ranges.map { .init(value: $0, title: [L("当天"), L("7 天"), L("30 天"), L("全部")][Self.ranges.firstIndex(of: $0)!]) }, selection: $model.range, fills: true)
            if let problem = store.problem {
                Label(problem, systemImage: "exclamationmark.triangle.fill").font(Layout.font(12)).foregroundStyle(tones.waiting).lineLimit(2).padding(.horizontal, 4)
            }
            if let totals = model.totals {
                tiles(UsageFacts(totals: totals, timing: model.timing("total"), money: store.settings.money))
                if totals.requests > 0 { trend }
                if !unpriced.isEmpty {
                    HStack(spacing: 8) {
                        Text(L("\(unpriced.joined(separator: L("、")))尚无价格，费用未计入")).font(Layout.font(12)).foregroundStyle(tones.waiting).lineLimit(1).truncationMode(.middle)
                        Spacer(minLength: 0)
                        Button(L("设定价格"), action: openPricing).controlSize(.small).fixedSize()
                    }
                    .padding(.horizontal, 4)
                }
                list
            } else {
                Text(model.problem ?? L("正在读取…")).foregroundStyle(.muted).frame(maxWidth: .infinity).padding(.vertical, 60)
            }
        }
        .onAppear { if panel.visible || store.client?.backend is DemoBackend { model.reload() } }
        .onChange(of: panel.visible) { if panel.visible { model.reload() } }
        .onChange(of: store.revision) { if panel.visible { model.reload() } }
    }

    /// 上排附一行小字，下排只有数值。
    private func tiles(_ facts: UsageFacts) -> some View {
        let totals = facts.totals, empty = totals.requests == 0
        return VStack(spacing: 8) {
            HStack(spacing: 8) {
                StatTile(title: "Tokens", value: facts.value(.tokens), detail: empty ? nil : L("输出 \(facts.tokens(totals.output))")).help(facts.explain(.tokens))
                StatTile(title: L("费用"), value: facts.value(.cost), detail: empty ? nil : L("每次 \(facts.average)")).help(facts.explain(.cost))
                StatTile(title: L("请求"), value: facts.value(.requests), detail: empty ? nil : L("每次 \(facts.value(.duration))")).help(facts.explain(.requests))
            }
            HStack(spacing: 8) {
                StatTile(title: L("缓存命中率"), value: facts.value(.hitRate)).help(facts.explain(.hitRate))
                StatTile(title: "TPS", value: facts.figure(.speed, AnyShapeStyle(tones.text))).help(facts.explain(.speed))
                StatTile(title: "TTFT", value: facts.figure(.firstToken, AnyShapeStyle(tones.text))).help(facts.explain(.firstToken))
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var trend: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text(model.unit).font(Layout.font(11)).foregroundStyle(.muted).lineLimit(1)
                Spacer(minLength: 0)
                Segments(label: L("走势图的指标"), items: Self.metrics.map { .init(value: $0, title: $0 == .hitRate ? L("命中率") : $0.title) }, selection: $model.metric, compact: true)
            }
            UsageTrend(bars: model.bars, groups: model.groups, metric: model.metric, money: store.settings.money, style: store.settings.trendChart, height: 138, showsLegend: false)
        }
        .padding(.leading, Layout.inset).padding(.trailing, 12).padding(.top, 11).padding(.bottom, 12)
        .card(tones, translucent: true)
    }

    /// 有用量而没有价格的模型
    private var unpriced: [String] { Array(Set(model.combinations.filter(\.unpriced).map { ModelName.display($0.model) })).sorted() }

    private var list: some View {
        let groups = model.modelGroups, mixed = Set(groups.map(\.app)).count > 1
        return VStack(spacing: 0) {
            if groups.isEmpty {
                Text(store.syncing && store.lastSync == nil ? L("正在首次扫描会话日志，可能需要一两分钟…") : L("所选范围内暂无用量")).foregroundStyle(.muted).frame(maxWidth: .infinity).padding(.vertical, 40)
            }
            ForEach(Array(groups.prefix(Self.shown).enumerated()), id: \.element.id) { index, group in
                let several = group.efforts.count > 1, open = expanded.contains(group.id)
                if index > 0 { Rule().padding(.horizontal, Layout.inset) }
                Button { if several { withAnimation(still ? nil : .easeOut(duration: 0.16)) { if expanded.remove(group.id) == nil { expanded.insert(group.id) } } } } label: {
                    HStack(spacing: 7) {
                        Circle().fill(tones.series(model.color(of: group.model))).frame(width: 9, height: 9)
                        if mixed { ToolIcon(app: group.app, size: 16).foregroundStyle(tones.text) }
                        Text(ModelName.display(group.model)).fontWeight(.medium).lineLimit(1).truncationMode(.middle)
                        if several {
                            Image(systemName: "chevron.right").font(Layout.font(9, .semibold)).foregroundStyle(.muted).rotationEffect(.degrees(open ? 90 : 0))
                        } else if let effort = group.efforts.first?.effort { Text(effort).foregroundStyle(.muted).lineLimit(1) }
                        Spacer(minLength: 8)
                        amounts(group.tokens, group.cost)
                    }
                    .padding(.horizontal, Layout.inset).frame(height: Layout.size(30)).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityValue(several ? open ? L("已展开") : L("已收起") : "")
                if several, open {
                    VStack(spacing: 0) {
                        ForEach(group.efforts) { item in
                            HStack(spacing: 7) {
                                Text(item.effort ?? L("未记录 effort"))
                                Spacer(minLength: 8)
                                amounts(item.tokens, item.cost)
                            }
                            .foregroundStyle(.muted).padding(.leading, Layout.inset + 16 + (mixed ? 23 : 0)).padding(.trailing, Layout.inset).frame(height: Layout.size(24))
                            .accessibilityElement(children: .combine)
                        }
                    }
                    .padding(.bottom, 5)
                }
            }
        }
        .font(Layout.font(12))
        .frame(maxWidth: .infinity)
        .card(tones, translucent: true)
    }

    private func amounts(_ tokens: Int, _ cost: Double) -> some View {
        Group {
            Text(UsageFormat.tokens(tokens)).frame(width: Layout.size(64), alignment: .trailing)
            Text(store.settings.money.full(cost, digits: 2)).foregroundStyle(.muted).frame(width: Layout.size(88), alignment: .trailing)
        }
        .monospacedDigit().lineLimit(1)
    }
}

/// 面板标题旁的今日用量，显示设置中选定的项目。
struct TodayUsage: View {
    @ObservedObject var store: UsageStore
    @ObservedObject var panel: PanelModel
    @State private var summary: UsageSummary?

    private struct Key: Equatable { var visible: Bool; var revision: Int; var day: Date }

    var body: some View {
        Group {
            if !store.settings.todayItems.isEmpty, let summary {
                Text(L("今日  \(store.settings.todayItems.map { text($0, summary) }.joined(separator: "  ·  "))")).font(Layout.font(12)).monospacedDigit().foregroundStyle(.muted).lineLimit(1)
            } else {
                Color.clear.frame(width: 0, height: 0)
            }
        }
        .task(id: Key(visible: panel.visible, revision: store.revision, day: Calendar.current.startOfDay(for: panel.now))) {
            guard !store.settings.todayItems.isEmpty, panel.visible || store.client?.backend is DemoBackend, let client = store.client else { return }
            if let latest = try? await client.summary(.today), !Task.isCancelled { summary = latest }
        }
    }

    private func text(_ item: TodayItem, _ s: UsageSummary) -> String {
        switch item {
        case .cost: return store.settings.money.full(s.totalCost.value, digits: 2)
        case .tokens: return UsageFormat.tokens(s.realTotalTokens) + " Tokens"
        case .requests: return L("\(UsageFormat.integer(s.totalRequests)) 次请求")
        case .hitRate: return L("缓存命中 \(UsageFormat.percent(s.cacheHitRate))")
        }
    }
}
