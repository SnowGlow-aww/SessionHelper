import SwiftUI

/// 请求明细：可调整列的显示、顺序与宽度，选中一行时在下方显示费用构成。
struct RequestsView: View {
    @ObservedObject var model: UsageModel
    var title: String
    var close: () -> Void

    @State private var rows: [RequestLog] = []
    @State private var total = 0
    @State private var page = 0
    @State private var chosen: RequestLog.ID?
    @State private var problem: String?
    @State private var names: [String: String] = [:]
    @State private var columns = Self.saved()
    @AppStorage("usage.requestsPerPage") private var size = 100
    @Environment(\.tones) private var tones

    private static let key = "usage.requestColumns"

    private static func saved() -> TableColumnCustomization<RequestLog> {
        UserDefaults.standard.data(forKey: key).flatMap { try? JSONDecoder().decode(TableColumnCustomization<RequestLog>.self, from: $0) } ?? .init()
    }

    private struct Query: Equatable { var range: UsageRange; var app: String?; var session: String?; var page: Int; var size: Int; var revision: Int }

    var body: some View {
        let money = model.store.settings.money
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                Button(action: close) { Image(systemName: "chevron.left") }.help("返回").accessibilityLabel("返回").keyboardShortcut("[", modifiers: .command)
                Text(title).font(Layout.font(18, .semibold)).lineLimit(1)
                Text("请求明细，共 \(UsageFormat.integer(total)) 条").foregroundStyle(.muted)
                Spacer()
                pager
            }
            .frame(minHeight: Layout.size(26))
            if let problem { Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting) }
            table(money)
                .scrollContentBackground(.hidden)
                .alternatingRowBackgrounds(.disabled)
                .card(tones)
                .clipShape(RoundedRectangle(cornerRadius: tones.corner + 2, style: .continuous))
            if let row = rows.first(where: { $0.id == chosen }) { RequestDetail(row: row, money: money) }
        }
        .padding(.horizontal, 16).padding(.bottom, 16)
        .task(id: Query(range: model.range, app: model.app, session: model.selection, page: page, size: size, revision: model.store.revision)) { await load() }
        .onChange(of: columns) { if let data = try? JSONEncoder().encode(columns) { UserDefaults.standard.set(data, forKey: Self.key) } }
    }

    private var pager: some View {
        let pages = max(1, (total + size - 1) / size)
        return HStack(spacing: 8) {
            Picker("每页", selection: $size) { ForEach([50, 100, 200, 500], id: \.self) { Text("每页 \($0) 条").tag($0) } }
                .labelsHidden().fixedSize().onChange(of: size) { page = 0 }
            Button { page -= 1 } label: { Image(systemName: "chevron.left") }.disabled(page == 0).help("上一页").accessibilityLabel("上一页")
            Text("\(page + 1) / \(pages)").monospacedDigit().foregroundStyle(.muted)
            Button { page += 1 } label: { Image(systemName: "chevron.right") }.disabled(page + 1 >= pages).help("下一页").accessibilityLabel("下一页")
        }
    }

    private func table(_ money: MoneyFormat) -> some View {
        Table(rows, selection: $chosen, columnCustomization: $columns) {
            TableColumn("时间") { (row: RequestLog) in Text(UsageDates.moment(row.createdAt)).monospacedDigit() }.width(min: Layout.size(70), ideal: Layout.size(110)).customizationID("time")
            TableColumn("工具") { (row: RequestLog) in ToolIcon(app: row.appType, size: 14).foregroundStyle(.primary).help(UsageApp.name(of: row.appType)) }.width(36).customizationID("app")
            TableColumn("模型") { (row: RequestLog) in Text(ModelName.display(row.pricingModel ?? row.model)).help(row.model) }.width(min: Layout.size(80), ideal: Layout.size(120)).customizationID("model")
            TableColumn("effort") { (row: RequestLog) in Text(row.reasoningEffort ?? "—").foregroundStyle(.muted) }.width(min: Layout.size(44), ideal: Layout.size(60)).customizationID("effort")
            TableColumn("新增输入") { (row: RequestLog) in number(row.freshInputTokens) }.width(min: Layout.size(50), ideal: Layout.size(70)).customizationID("input")
            TableColumn("输出") { (row: RequestLog) in number(row.outputTokens) }.width(min: Layout.size(50), ideal: Layout.size(66)).customizationID("output")
            TableColumn("缓存命中") { (row: RequestLog) in number(row.cacheReadTokens) }.width(min: Layout.size(50), ideal: Layout.size(72)).customizationID("cacheRead")
            TableColumn("缓存写入") { (row: RequestLog) in number(row.cacheCreationTokens) }.width(min: Layout.size(50), ideal: Layout.size(72)).customizationID("cacheWrite")
            TableColumn("耗时") { (row: RequestLog) in Text(row.latencyMs > 0 ? String(format: "%.1f 秒", Double(row.latencyMs) / 1000) : "—").monospacedDigit() }.width(min: Layout.size(50), ideal: Layout.size(66)).customizationID("duration").defaultVisibility(.hidden)
            Group {
                TableColumn("速度") { (row: RequestLog) in
                    let speed = UsageFormat.speed(row.tokensPerSecond) ?? UsageFormat.speed(row.estimatedTokensPerSecond).map { "约 \($0)" }
                    Text(speed.map { "\($0) tok/s" } ?? "—").monospacedDigit()
                }.width(min: Layout.size(60), ideal: Layout.size(84)).customizationID("speed").defaultVisibility(.hidden)
                TableColumn("费用") { (row: RequestLog) in Text(row.isUnpriced ? "未定价" : money.full(row.totalCostUsd.value, digits: 4)).monospacedDigit().fontWeight(.medium) }.width(min: Layout.size(60), ideal: Layout.size(80)).customizationID("cost")
                TableColumn("状态") { (row: RequestLog) in Text("\(row.statusCode)").monospacedDigit().foregroundStyle((200..<300).contains(row.statusCode) ? AnyShapeStyle(.muted) : AnyShapeStyle(.red)) }.width(44).customizationID("status").defaultVisibility(.hidden)
            }
        }
        .font(Layout.font(12))
    }

    private func number(_ value: Int) -> some View { Text(UsageFormat.tokens(value)).monospacedDigit().help(UsageFormat.integer(value)) }

    private func load() async {
        guard let client = model.store.client else { return }
        let (start, end) = model.range.resolve()
        do {
            let result = try await client.logs(LogFilters(appType: model.app, startDate: start, endDate: end, sessionId: model.selection), page: page, pageSize: size)
            guard !Task.isCancelled else { return }
            rows = result.data
            total = result.total
            problem = nil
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
        .monospacedDigit()
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(tones)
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
