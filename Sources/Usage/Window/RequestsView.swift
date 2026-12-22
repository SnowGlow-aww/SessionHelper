import SwiftUI

/// 请求明细的查询条件；条件不变时不重复查询。
@MainActor
struct RequestQuery: Equatable {
    var range: UsageRange
    var app: String?
    var session: String?
    var page: Int
    var size: Int
    var revision: Int

    init(model: UsageModel, page: Int, size: Int) {
        (range, app, session, revision) = (model.range, model.app, model.selection, model.store.revision)
        (self.page, self.size) = (page, size)
    }

    func load(_ client: UsageClient?) async throws -> PaginatedLogs? {
        let (start, end) = range.resolve()
        return try await client?.logs(LogFilters(appType: app, startDate: start, endDate: end, sessionId: session), page: page, pageSize: size)
    }
}

/// 请求明细可显示的列。
enum RequestColumn: String, CaseIterable, Identifiable, Hashable {
    case time, app, model, effort, cost, input, output, cacheRead, cacheWrite, speed, firstToken, duration, status

    var id: String { rawValue }
    var title: String {
        switch self {
        case .time: return "时间"
        case .app: return "工具"
        case .model: return "模型"
        case .effort: return "effort"
        case .cost: return "费用"
        case .input: return "新增输入"
        case .output: return "输出"
        case .cacheRead: return "缓存命中"
        case .cacheWrite: return "缓存写入"
        case .speed: return "TPS"
        case .firstToken: return "TTFT"
        case .duration: return "耗时"
        case .status: return "状态码"
        }
    }

    static let key = "usage.requestColumnOrder"
    static let standard = "time,app,model,effort,cost,input,output,cacheRead,speed,firstToken"
    static func parse(_ text: String) -> [RequestColumn] {
        let list = text.split(separator: ",").compactMap { RequestColumn(rawValue: String($0)) }
        return list.isEmpty ? parse(standard) : list
    }
}

/// 选择请求明细显示的列及其顺序。
struct RequestColumnsMenu: View {
    @AppStorage(RequestColumn.key) private var stored = RequestColumn.standard
    @State private var shown = false

    var body: some View {
        Button { shown = true } label: { Image(systemName: "square.split.2x1").font(Layout.font(12)).foregroundStyle(.muted) }
            .buttonStyle(QuietButtonStyle(padding: 4)).help("显示的列").accessibilityLabel("显示的列")
            .popover(isPresented: $shown, arrowEdge: .bottom) {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("显示的列与顺序").fontWeight(.semibold)
                        Spacer()
                        Button("恢复默认") { stored = RequestColumn.standard }.controlSize(.small).disabled(stored == RequestColumn.standard)
                    }
                    .padding(.bottom, 4)
                    OrderedItems(all: RequestColumn.allCases, chosen: Binding(get: { RequestColumn.parse(stored) }, set: { stored = $0.map(\.rawValue).joined(separator: ",") }), minimum: 1) { $0.title }
                }
                .font(Layout.font(12)).padding(14).frame(width: Layout.size(230))
            }
    }
}

/// 请求明细：按时间倒序，分页列出；点按一行，在其下显示费用构成。
struct RequestsTable: View {
    @ObservedObject var model: UsageModel
    @State private var rows: [RequestLog] = []
    @State private var total = 0
    @State private var loaded = false
    @State private var page = 0
    @State private var chosen: RequestLog.ID?
    @State private var problem: String?
    @AppStorage("usage.requestPageSize") private var size = 20
    @AppStorage(RequestColumn.key) private var stored = RequestColumn.standard
    @Environment(\.tones) private var tones

    var body: some View {
        let money = model.store.settings.money
        VStack(spacing: 0) {
            DataTable(columns: RequestColumn.parse(stored).map { column($0, money) }, rows: rows, order: .constant(.init(column: "")), tap: { chosen = chosen == $0.id ? nil : $0.id }) { row in
                if chosen == row.id { RequestDetail(row: row, money: money) }
            }
            if let problem { Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting).padding(.vertical, 24) }
            else if rows.isEmpty { Text(loaded ? "所选范围内没有请求明细" : "正在读取…").foregroundStyle(.muted).frame(maxWidth: .infinity).padding(.vertical, 40) }
            Pager(total: total, unit: "条", page: $page, size: $size, sizes: [20, 50, 100, 200])
        }
        .task(id: RequestQuery(model: model, page: page, size: size)) { await load() }
        .onChange(of: model.range) { page = 0 }
        .onChange(of: model.app) { page = 0 }
        .onChange(of: model.selection) { page = 0 }
    }

    private func column(_ item: RequestColumn, _ money: MoneyFormat) -> DataColumn<RequestLog> {
        func number(_ value: Int) -> some View { Text(UsageFormat.tokens(value)).help(UsageFormat.integer(value)) }
        func estimate(_ text: String?, _ exact: Bool) -> String? { text.map { (exact ? "" : "≈") + $0 } }
        switch item {
        case .time: return .init(item.id, item.title, width: 100) { Text(UsageDates.moment($0.createdAt)) }
        case .app: return .init(item.id, item.title, width: 32) { ToolIcon(app: $0.appType, size: 16).foregroundStyle(tones.text).help(UsageApp.name(of: $0.appType)) }
        case .model: return .init(item.id, item.title, width: 104) { Text(ModelName.display($0.pricingModel ?? $0.model)).fontWeight(.medium).truncationMode(.middle).help($0.model) }
        case .effort: return .init(item.id, item.title, width: 48) { Text($0.reasoningEffort ?? "—").foregroundStyle(.muted) }
        case .cost: return .init(item.id, item.title, width: 62) { Text($0.isUnpriced ? "未定价" : money.full($0.totalCostUsd.value, digits: 4)).fontWeight(.medium) }
        case .input: return .init(item.id, item.title, width: 56) { number($0.freshInputTokens) }
        case .output: return .init(item.id, item.title, width: 46) { number($0.outputTokens) }
        case .cacheRead: return .init(item.id, item.title, width: 56) { number($0.cacheReadTokens) }
        case .cacheWrite: return .init(item.id, item.title, width: 56) { number($0.cacheCreationTokens) }
        case .speed: return .init(item.id, item.title, width: 72) { row in
            let speed = UsageFormat.speed(row.tokensPerSecond) ?? UsageFormat.speed(row.estimatedTokensPerSecond).map { "≈" + $0 }
            if let speed { Text(speed) + Text(" tok/s").font(Layout.font(10)).foregroundStyle(.muted) } else { Text("—").foregroundStyle(.faint) }
        }
        case .firstToken: return .init(item.id, item.title, width: 44) { row in
            Text(estimate(UsageFormat.firstToken(row.firstTokenMs.map(Double.init)), !row.isFromSessionLog) ?? "—").foregroundStyle(row.firstTokenMs == nil ? AnyShapeStyle(.faint) : AnyShapeStyle(tones.text))
        }
        case .duration: return .init(item.id, item.title, width: 58) { Text($0.latencyMs > 0 ? UsageFormat.seconds(Double($0.latencyMs) / 1000) : "—") }
        case .status: return .init(item.id, item.title, width: 44) { Text("\($0.statusCode)").foregroundStyle((200..<300).contains($0.statusCode) ? AnyShapeStyle(.muted) : AnyShapeStyle(.red)) }
        }
    }

    private func load() async {
        do {
            guard let result = try await RequestQuery(model: model, page: page, size: size).load(model.store.client), !Task.isCancelled else { return }
            (rows, total, problem, loaded) = (result.data, result.total, nil, true)
            if rows.isEmpty, page > 0 { page = max(0, (total - 1) / size) }
        } catch {
            if !Task.isCancelled { problem = "读取请求明细失败：\(error.localizedDescription)" }
        }
    }
}

/// 一次请求的费用构成。
private struct RequestDetail: View {
    var row: RequestLog
    var money: MoneyFormat
    @Environment(\.tones) private var tones

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 28) {
                part("新增输入", row.freshInputTokens, row.inputCostUsd)
                part("输出", row.outputTokens, row.outputCostUsd)
                part("缓存命中", row.cacheReadTokens, row.cacheReadCostUsd)
                part("缓存写入", row.cacheCreationTokens, row.cacheCreationCostUsd)
                VStack(alignment: .leading, spacing: 2) {
                    Text("合计").font(Layout.font(11)).foregroundStyle(.muted)
                    Text(money.full(row.totalCostUsd.value, digits: 6)).fontWeight(.semibold)
                    Text(row.costMultiplier.value == 1 || row.costMultiplier.value == 0 ? " " : "倍率 \(row.costMultiplier.text)").font(Layout.font(11)).foregroundStyle(.muted)
                }
                Spacer(minLength: 0)
            }
            Text(facts).font(Layout.font(11)).foregroundStyle(.muted).textSelection(.enabled)
            if let error = row.errorMessage, !error.isEmpty { Text(error).font(Layout.font(11)).foregroundStyle(.red).textSelection(.enabled).lineLimit(4) }
        }
        .font(Layout.font(12)).monospacedDigit()
        .padding(.horizontal, 14).padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tones.inner.fill(tones.fill))
        .padding(.horizontal, 12).padding(.bottom, 10)
    }

    private var facts: String {
        var parts = [UsageDates.moment(row.createdAt), row.model]
        if let asked = row.requestModel, asked != row.model { parts.append("请求模型 \(asked)") }
        if let effort = row.reasoningEffort { parts.append("effort \(effort)") }
        if row.latencyMs > 0 { parts.append(String(format: "耗时 %.1f 秒", Double(row.latencyMs) / 1000)) }
        if let first = UsageFormat.firstToken(row.firstTokenMs.map(Double.init)) { parts.append("首字 \(first)") }
        let tiers = (row.pricingTier ?? "").split(separator: ",").compactMap { ["fast": "快速模式加价", "long_context": "长上下文加价", "peak": "高峰时段价格", "off_peak": "空闲时段价格"][String($0)] }
        return (parts + tiers).joined(separator: "  ·  ")
    }

    private func part(_ name: String, _ tokens: Int, _ cost: Money) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(name).font(Layout.font(11)).foregroundStyle(.muted)
            Text(UsageFormat.integer(tokens))
            Text(money.full(cost.value, digits: 6)).font(Layout.font(11)).foregroundStyle(.muted)
        }
    }
}
