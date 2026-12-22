import SwiftUI

extension Tones {
    /// 区分模型的一组颜色：首个为强调色，其余按固定色相取与之相同的明暗，避开与强调色相近的色相。
    func series(_ index: Int) -> Color { palette.isEmpty ? accent : palette[index % palette.count] }
}

/// 明细表：按模型、按工具或按会话列出，以所选指标排序。模型之下列出各 effort，可收起。
struct UsageTable: View {
    @ObservedObject var model: UsageModel
    var listing: UsageWindowView.Listing
    var running: Set<String>
    var openPricing: () -> Void
    var select: (String) -> Void
    @State private var search = ""
    @State private var collapsed: Set<String> = []
    @State private var limit = 50
    @Environment(\.tones) private var tones
    @Environment(\.accessibilityReduceMotion) private var still

    private struct Row: Identifiable {
        var id: String
        var app: String?
        var layer: Int?
        var name: String
        var detail = ""
        var tokens = 0, requests = 0, cost = 0.0
        var timing: UsageTiming?
        var unpriced = false, running = false, opens = false
        /// 模型只有一种 effort 时写在名称之后
        var note: String?
        var children: [Row] = []
        var isChild = false
        func value(_ metric: UsageMetric) -> Double { metric == .cost ? cost : metric == .requests ? Double(requests) : Double(tokens) }
    }

    var body: some View {
        let rows = rows.sorted { ($0.value(model.metric), $1.id) > ($1.value(model.metric), $0.id) }, peak = max(rows.first?.value(model.metric) ?? 0, .leastNonzeroMagnitude), earlier = earlier
        VStack(spacing: 0) {
            line(HStack {
                Text(listing.title)
                if listing == .sessions, model.sessions.count > 12 {
                    TextField("搜索会话", text: $search).textFieldStyle(.plain).padding(.horizontal, 8).padding(.vertical, 3)
                        .background(tones.track, in: RoundedRectangle(cornerRadius: max(3, tones.corner - 3), style: .continuous)).frame(maxWidth: Layout.size(150))
                }
            }, Text(listing == .sessions ? "最近使用" : ""), Color.clear.frame(height: 1), Text("Tokens"), Text("请求"), Text("TPS").help("每秒输出的 Token"), Text("TTFT").help("首字延迟的中位数"), Text("费用"))
                .font(Layout.font(11)).foregroundStyle(.muted).padding(.vertical, 8)
            ForEach(rows.prefix(limit)) { row in
                Rule()
                if row.opens {
                    Button { select(row.id) } label: { content(row, peak).contentShape(Rectangle()) }.buttonStyle(.plain)
                } else if !row.children.isEmpty {
                    Button { withAnimation(still ? nil : .easeOut(duration: 0.16)) { if collapsed.remove(row.id) == nil { collapsed.insert(row.id) } } } label: { content(row, peak).contentShape(Rectangle()) }
                        .buttonStyle(.plain)
                        .accessibilityValue(collapsed.contains(row.id) ? "已收起" : "已展开")
                    if !collapsed.contains(row.id) { VStack(spacing: 0) { ForEach(row.children) { content($0, peak) } }.padding(.bottom, 6) }
                } else { content(row, peak) }
            }
            if let earlier { Rule(); content(earlier, nil).foregroundStyle(.muted).help("超过明细保留天数的请求只保留每日合计，无法归到会话。保留天数可在用量设置中修改。") }
            if rows.count > limit {
                Rule()
                Button("显示其余 \(rows.count - limit) 项") { limit = .max }.buttonStyle(.plain).foregroundStyle(.muted).padding(.vertical, 9)
            }
        }
        .monospacedDigit()
        .padding(.horizontal, 14)
        .card(tones)
    }

    /// peak 为占比条的满值；nil 为不画占比条
    private func content(_ row: Row, _ peak: Double?) -> some View {
        let money = model.store.settings.money, color = tones.series(row.layer ?? 0)
        return line(HStack(spacing: 7) {
            if let layer = row.layer, !row.isChild { RoundedRectangle(cornerRadius: 2).fill(tones.series(layer)).frame(width: 9, height: 9) }
            if let app = row.app, !row.isChild { ToolIcon(app: app, size: 16).foregroundStyle(.primary).help(UsageApp.name(of: app)) }
            Text(row.name).lineLimit(1).truncationMode(.middle)
            if let note = row.note { Text(note).foregroundStyle(.muted).lineLimit(1) }
            if !row.children.isEmpty {
                Image(systemName: "chevron.down").font(Layout.font(9, .semibold)).foregroundStyle(.muted).rotationEffect(.degrees(collapsed.contains(row.id) ? -90 : 0))
            }
            if row.running { Circle().fill(tones.running).frame(width: 6, height: 6).accessibilityLabel("运行中") }
        }.padding(.leading, row.isChild ? row.app == nil ? 16 : 39 : 0), Text(row.detail).foregroundStyle(.muted).lineLimit(1),
            GeometryReader { box in
                if let peak { Capsule().fill(color.opacity(row.isChild ? 0.5 : 1)).frame(width: max(2, box.size.width * row.value(model.metric) / peak), height: row.isChild ? 4 : 6).frame(maxHeight: .infinity) }
            }.frame(height: Layout.size(14)),
            Text(UsageFormat.tokens(row.tokens)).fontWeight(row.isChild ? .regular : .medium).help(UsageFormat.integer(row.tokens)), Text(UsageFormat.integer(row.requests)),
            Text(row.timing?.speed.flatMap { UsageFormat.speed($0) } ?? "—"), Text(UsageFormat.firstToken(row.timing?.firstTokenMs.map(Double.init)) ?? "—"), cost(row, money))
            .padding(.vertical, row.isChild ? 4 : 8)
            .foregroundStyle(row.isChild ? AnyShapeStyle(.muted) : AnyShapeStyle(.primary))
    }

    private var rows: [Row] {
        switch listing {
        case .models:
            // 不同工具可能使用同一模型，此时以图标区分
            let groups = model.modelGroups, mixed = Set(groups.map(\.app)).count > 1
            return groups.map { group in
                let app = mixed ? group.app : nil, layer = model.color(of: group.model)
                let children = group.efforts.map { item in
                    Row(id: item.id, app: app, layer: layer, name: item.effort ?? "未记录 effort", tokens: item.tokens, requests: item.requests, cost: item.cost, timing: model.timing("effort", item.app, item.model, item.effort ?? ""), unpriced: item.unpriced, isChild: true)
                }
                return Row(id: group.id, app: app, layer: layer, name: ModelName.display(group.model), tokens: group.tokens, requests: group.requests, cost: group.cost, timing: model.timing("model", group.app, group.model), unpriced: group.unpriced,
                           note: children.count == 1 ? group.efforts[0].effort : nil, children: children.count > 1 ? children : [])
            }
        case .tools:
            return Dictionary(grouping: model.combinations, by: \.app).map { app, items in
                Row(id: app, app: app, name: UsageApp.name(of: app), tokens: items.reduce(0) { $0 + $1.tokens }, requests: items.reduce(0) { $0 + $1.requests }, cost: items.reduce(0) { $0 + $1.cost }, timing: model.timing("app", app))
            }
        case .sessions:
            let text = search.trimmingCharacters(in: .whitespaces)
            let list = model.sessions.map { session in
                Row(id: session.sessionId, app: session.appType, name: model.name(of: session), detail: UsageDates.moment(session.lastAt),
                    tokens: session.totalTokens, requests: session.requestCount, cost: session.totalCost.value, timing: model.timing("session", session.sessionId), running: running.contains(session.sessionId), opens: true)
            }
            return text.isEmpty ? list : list.filter { $0.name.localizedCaseInsensitiveContains(text) }
        }
    }

    /// 已并入每日合计、无法归到会话的用量。
    private var earlier: Row? {
        guard listing == .sessions, search.isEmpty, let totals = model.totals else { return nil }
        let rest = Row(id: "", name: "较早的用量", detail: "仅有每日合计", tokens: totals.tokens - model.sessions.reduce(0) { $0 + $1.totalTokens },
                       requests: totals.requests - model.sessions.reduce(0) { $0 + $1.requestCount }, cost: max(0, totals.cost - model.sessions.reduce(0) { $0 + $1.totalCost.value }))
        return rest.requests > 0 ? rest : nil
    }

    @ViewBuilder private func cost(_ row: Row, _ money: MoneyFormat) -> some View {
        if row.unpriced {
            Button("设定价格", action: openPricing).buttonStyle(.plain).foregroundStyle(tones.accentText).help("此模型尚无价格，费用未计入")
        } else {
            Text(money.full(row.cost, digits: 2)).help(MoneyFormat().full(row.cost, digits: 4) + " 美元")
        }
    }

    private func line(_ a: some View, _ b: some View, _ c: some View, _ d: some View, _ e: some View, _ speed: some View, _ first: some View, _ f: some View) -> some View {
        HStack(spacing: 0) {
            a.frame(width: Layout.size(250), alignment: .leading).padding(.trailing, 8)
            b.frame(width: Layout.size(listing == .sessions ? 118 : 0), alignment: .leading)
            c.frame(maxWidth: .infinity, alignment: .leading).padding(.trailing, 14)
            d.frame(width: Layout.size(74), alignment: .trailing)
            e.frame(width: Layout.size(66), alignment: .trailing)
            speed.frame(width: Layout.size(48), alignment: .trailing)
            first.frame(width: Layout.size(56), alignment: .trailing)
            f.frame(width: Layout.size(104), alignment: .trailing)
        }
    }
}
