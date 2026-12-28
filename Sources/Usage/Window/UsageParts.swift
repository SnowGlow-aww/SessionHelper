import SwiftUI

extension Tones {
    /// 区分模型的一组颜色：首个为强调色，其余按固定色相取与之相同的明暗，避开与强调色相近的色相。
    func series(_ index: Int) -> Color { palette.isEmpty ? accent : palette[index % palette.count] }
}

/// 明细表：按模型、按工具或按会话列出，点表头排序。模型之下列出各 effort，可收起。
struct UsageTable: View {
    @ObservedObject var model: UsageModel
    var listing: UsageWindowView.Listing
    var search: String
    var running: Set<String>
    var openPricing: () -> Void
    var select: (String) -> Void
    @State private var collapsed: Set<String> = []
    @State private var limit = 50
    /// 各明细表分别记录排序
    @State private var orders: [UsageWindowView.Listing: TableOrder] = [:]
    @Environment(\.tones) private var tones
    @Environment(\.accessibilityReduceMotion) private var still

    private var order: TableOrder { orders[listing] ?? .init(column: "tokens") }

    private struct Row: Identifiable {
        var id: String
        var app: String?
        var layer: Int?
        var name: String
        var last = 0
        var tokens = 0, requests = 0, cost = 0.0, cached = 0, cacheable = 0
        var timing: UsageTiming?
        var unpriced = false, running = false
        /// 模型只有一种 effort 时写在名称之后
        var note: String?
        var children: [Row] = []
        var isChild = false
        /// 仅有每日合计、无法归到会话的部分
        var isRest = false

        func value(_ column: String) -> Double {
            switch column {
            case "cost": return cost
            case "requests": return Double(requests)
            case "hitRate": return cacheable > 0 ? Double(cached) / Double(cacheable) : -1
            case "speed": return timing?.speed ?? -1
            case "firstToken": return Double(timing?.firstTokenMs ?? -1)
            case "last": return Double(last)
            default: return Double(tokens)
            }
        }
    }

    var body: some View {
        let sorted = rows.sorted(by: before), shown = sorted.prefix(limit)
        let flat = shown.flatMap { row in [row] + (collapsed.contains(row.id) ? [] : row.children.sorted(by: before)) } + (earlier.map { [$0] } ?? [])
        VStack(spacing: 0) {
            DataTable(columns: columns, rows: flat, order: Binding(get: { order }, set: { orders[listing] = $0 }), isChild: \.isChild, tap: tap)
            if sorted.isEmpty { Text(L("没有匹配的会话")).foregroundStyle(.muted).frame(maxWidth: .infinity).padding(.vertical, 40) }
            if sorted.count > limit {
                Rule()
                Button(L("显示其余 \(UsageFormat.integer(sorted.count - limit)) 项")) { limit = .max }.buttonStyle(QuietButtonStyle()).foregroundStyle(.muted).padding(.vertical, 6)
            }
        }
    }

    private func before(_ a: Row, _ b: Row) -> Bool {
        if order.column == "name" { return order.ascending == (a.name.localizedStandardCompare(b.name) == .orderedAscending) && a.name != b.name || a.name == b.name && a.id < b.id }
        let (x, y) = (a.value(order.column), b.value(order.column))
        // 没有数据的一律排在最后
        if (x < 0) != (y < 0) { return y < 0 }
        return x == y ? a.id < b.id : order.ascending ? x < y : x > y
    }

    private var tap: ((Row) -> Void)? {
        switch listing {
        case .sessions: return { if !$0.isRest { select($0.id) } }
        case .models: return { row in
            guard !row.children.isEmpty else { return }
            withAnimation(still ? nil : .easeOut(duration: 0.16)) { if collapsed.remove(row.id) == nil { collapsed.insert(row.id) } }
        }
        default: return nil
        }
    }

    private var columns: [DataColumn<Row>] {
        let english = Language.current == .english // 英文的表头较长
        let money = model.store.settings.money, total = max(rows.reduce(0) { $0 + $1.tokens }, 1)
        var list = [DataColumn<Row>("name", listing.heading, width: listing == .sessions ? (english ? 210 : 236) : english ? 180 : 210, sorts: true) { name($0) }]
        if listing == .sessions { list.append(.init("last", L("最近使用"), width: 96, sorts: true) { Text($0.isRest ? "—" : UsageDates.moment($0.last)).foregroundStyle(.muted) }) }
        list.append(.init("tokens", "Tokens", width: 66, sorts: true, number: true) { Text(UsageFormat.tokens($0.tokens)).help(UsageFormat.integer($0.tokens)) })
        if listing != .sessions {
            list.append(.init("share", L("占比"), width: 90, help: L("占所选范围内 Tokens 的比例。"), number: true) { row in
                let share = Double(row.tokens) / Double(total)
                HStack(spacing: 8) {
                    Capsule().fill(tones.track).frame(width: Layout.size(40), height: 4)
                        .overlay(alignment: .leading) { Capsule().fill(tones.series(row.layer ?? 0).opacity(row.isChild ? 0.55 : 1)).frame(width: max(3, Layout.size(40) * share), height: 4) }
                    // 宽度固定，各行的细条才能对齐
                    Text(share < 0.001 ? "<0.1%" : UsageFormat.percent(share)).frame(width: Layout.size(42), alignment: .trailing)
                }
            })
        }
        list += [
            .init("cost", L("费用"), width: 76, sorts: true, number: true) { cost($0, money) },
            .init("requests", L("请求"), width: english ? 66 : 58, sorts: true, number: true) { Text(UsageFormat.integer($0.requests)) },
            .init("hitRate", L("命中率"), width: english ? 80 : 58, help: L("命中缓存的输入占全部输入的比例。"), sorts: true, number: true) { Text($0.cacheable > 0 ? UsageFormat.percent(Double($0.cached) / Double($0.cacheable)) : "—") },
            .init("speed", "TPS", width: 72, help: L("每秒输出的 Token：总输出 ÷ 总耗时。带约等号的由会话日志的时间戳推算；没有计时的写“—”。"), sorts: true, number: true) { row in
                if let speed = row.timing?.speed.flatMap({ UsageFormat.speed($0) }) {
                    Text((row.timing?.estimated == true ? "≈" : "") + speed) + Text(" tok/s").font(Layout.font(10)).foregroundStyle(.muted)
                } else { Text("—").foregroundStyle(.faint) }
            },
            .init("firstToken", "TTFT", width: 56, help: L("从发出请求到收到首个 Token 的时间，取中位数。"), sorts: true, number: true) { row in
                if let first = UsageFormat.firstToken(row.timing?.firstTokenMs.map(Double.init)) { Text((row.timing?.estimated == true ? "≈" : "") + first) } else { Text("—").foregroundStyle(.faint) }
            },
        ]
        return list
    }

    private func name(_ row: Row) -> some View {
        HStack(spacing: 8) {
            if let layer = row.layer, !row.isChild { Circle().fill(tones.series(layer)).frame(width: 8, height: 8) }
            if let app = row.app, !row.isChild { ToolIcon(app: app, size: 16).foregroundStyle(tones.text).help(UsageApp.name(of: app)) }
            Text(row.name).fontWeight(row.isChild || row.isRest ? .regular : .medium).foregroundStyle(row.isRest ? AnyShapeStyle(.muted) : row.isChild ? AnyShapeStyle(.muted) : AnyShapeStyle(tones.text)).truncationMode(.middle)
            if let note = row.note { Text(note).foregroundStyle(.muted) }
            if !row.children.isEmpty {
                Image(systemName: "chevron.down").font(Layout.font(9, .semibold)).foregroundStyle(.muted).rotationEffect(.degrees(collapsed.contains(row.id) ? -90 : 0))
                    .accessibilityLabel(collapsed.contains(row.id) ? L("已收起") : L("已展开"))
            }
            if row.running { Circle().fill(tones.running).frame(width: 6, height: 6).accessibilityLabel(L("运行中")) }
        }
        .padding(.leading, row.isChild ? row.app == nil ? 16 : 40 : 0)
        .help(row.isRest ? L("超过明细保留天数的请求只保留每日合计，无法归到会话。保留天数可在用量设置中修改。") : "")
    }

    private var rows: [Row] {
        switch listing {
        case .models, .requests:
            // 不同工具可能使用同一模型，此时以图标区分
            let groups = model.modelGroups, mixed = Set(groups.map(\.app)).count > 1
            return groups.map { group in
                let app = mixed ? group.app : nil, layer = model.color(of: group.model)
                let children = group.efforts.map { item in
                    Row(id: item.id, app: app, layer: layer, name: item.effort ?? L("未记录 effort"), tokens: item.tokens, requests: item.requests, cost: item.cost, cached: item.cached, cacheable: item.cacheable,
                        timing: model.timing("effort", item.app, item.model, item.effort ?? ""), unpriced: item.unpriced, isChild: true)
                }
                return Row(id: group.id, app: app, layer: layer, name: ModelName.display(group.model), tokens: group.tokens, requests: group.requests, cost: group.cost, cached: group.cached, cacheable: group.cacheable,
                           timing: model.timing("model", group.app, group.model), unpriced: group.unpriced,
                           note: children.count == 1 ? group.efforts[0].effort : nil, children: children.count > 1 ? children : [])
            }
        case .tools:
            return Dictionary(grouping: model.combinations, by: \.app).map { app, items in
                func sum(_ path: KeyPath<UsageModel.Combination, Int>) -> Int { items.reduce(0) { $0 + $1[keyPath: path] } }
                return Row(id: app, app: app, name: UsageApp.name(of: app), tokens: sum(\.tokens), requests: sum(\.requests), cost: items.reduce(0) { $0 + $1.cost }, cached: sum(\.cached), cacheable: sum(\.cacheable), timing: model.timing("app", app))
            }
        case .sessions:
            let text = search.trimmingCharacters(in: .whitespaces)
            let list = model.sessions.map { session in
                Row(id: session.sessionId, app: session.appType, name: model.name(of: session), last: session.lastAt, tokens: session.totalTokens, requests: session.requestCount, cost: session.totalCost.value,
                    cached: session.cacheReadTokens, cacheable: session.cacheableInputTokens, timing: model.timing("session", session.sessionId), running: running.contains(session.sessionId))
            }
            return text.isEmpty ? list : list.filter { $0.name.localizedCaseInsensitiveContains(text) }
        }
    }

    /// 已并入每日合计、无法归到会话的用量。
    private var earlier: Row? {
        guard listing == .sessions, search.isEmpty, let totals = model.totals else { return nil }
        func rest(_ total: Int, _ path: KeyPath<SessionStats, Int>) -> Int { max(0, total - model.sessions.reduce(0) { $0 + $1[keyPath: path] }) }
        let row = Row(id: "", name: L("较早的用量"), tokens: rest(totals.tokens, \.totalTokens), requests: rest(totals.requests, \.requestCount), cost: max(0, totals.cost - model.sessions.reduce(0) { $0 + $1.totalCost.value }),
                      cached: rest(totals.cached, \.cacheReadTokens), cacheable: rest(totals.cacheable, \.cacheableInputTokens), isRest: true)
        return row.requests > 0 ? row : nil
    }

    @ViewBuilder private func cost(_ row: Row, _ money: MoneyFormat) -> some View {
        if row.unpriced {
            Button(L("设定价格"), action: openPricing).buttonStyle(.plain).foregroundStyle(tones.accentText).help(L("此模型尚无价格，费用未计入"))
        } else {
            Text(money.full(row.cost, digits: 2)).help(L("\(MoneyFormat().full(row.cost, digits: 4)) 美元"))
        }
    }
}
