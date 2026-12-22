import SwiftUI

// 移植自 cc-switch（MIT）的 src/components/usage/PricingConfigPanel.tsx 与 ModelsDevAutoSyncPanel.tsx

/// 模型定价：价格目录的同步，以及价格表的查找与编辑。
struct PricingView: View {
    @ObservedObject private var store: UsageStore
    @StateObject private var model: PricingModel
    @State private var query: String
    @State private var order = TableOrder(column: "")
    @State private var editing: Editing?
    @State private var deleting: ModelPricing?
    @State private var importing = false
    @Environment(\.tones) private var tones

    private struct Editing: Identifiable {
        var pricing: ModelPricing
        var isNew: Bool
        var id: String { "\(isNew)\(pricing.modelId)" }
    }

    init(store: UsageStore) { self.init(store: store, model: PricingModel(store: store)) }

    init(store: UsageStore, model: @autoclosure @escaping () -> PricingModel, query: String = "") {
        self.store = store
        _model = StateObject(wrappedValue: model())
        _query = State(initialValue: query)
    }

    var body: some View {
        let rows = sorted(PricingRules.filter(model.rows, query: query))
        Page(title: MainPage.pricing.title) { toolbar(rows) } content: {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    // 数据库无法打开时，错误信息只在价格表中显示一次
                    if model.catalog != nil || model.problem == nil { CatalogPanel(model: model) }
                    if let notice = model.notice { NoticeText(notice: notice) }
                    if !model.unpriced.isEmpty { UnpricedHint(models: model.unpriced) { add($0) } }
                    if model.loaded {
                        VStack(alignment: .leading, spacing: 10) {
                            HStack(spacing: 6) {
                                Text(L("价格表")).font(Layout.font(14, .semibold))
                                Badge(text: "\(model.rows.count)")
                                SettingHelp(title: L("成本如何计算"), text: L("每条请求按模型定价计算成本：新增输入、输出、缓存命中、缓存写入各乘以对应单价，再相加。"))
                                Spacer()
                                Text(L("美元 / 每百万 Token")).font(Layout.font(11)).foregroundStyle(.muted)
                            }
                            VStack(spacing: 0) {
                                DataTable(columns: columns, rows: rows, order: $order, tap: edit, menu: { row in
                                    AnyView(Group {
                                        Button(L("编辑…")) { edit(row) }
                                        Button(L("删除…"), role: .destructive) { deleting = row }
                                    })
                                }, delete: { deleting = $0 })
                                placeholder(rows)
                            }
                            .card(tones)
                        }
                    } else {
                        ProgressView().controlSize(.small).frame(maxWidth: .infinity).padding(.vertical, 90)
                    }
                }
                .padding(.horizontal, 20).padding(.top, 2).padding(.bottom, 20)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .task(id: store.revision) { await model.reload() }
        .sheet(item: $editing) { PricingEditView(model: model, pricing: $0.pricing, isNew: $0.isNew) }
        .sheet(isPresented: $importing) {
            if let source = model.catalog?.config.catalog { CatalogImportView(model: model, source: source) {} }
        }
        .alert(L("确认删除"), isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), presenting: deleting) { row in
            Button(L("删除"), role: .destructive) { Task { await model.delete(row.modelId) } }
            Button(L("取消"), role: .cancel) {}
        } message: {
            Text(L("确定要删除 \($0.displayName.isEmpty ? $0.modelId : $0.displayName) 的定价吗？此操作无法撤销。"))
        }
    }

    private func toolbar(_ rows: [ModelPricing]) -> some View {
        Group {
            SearchField(prompt: L("搜索模型 ID 或名称"), text: $query, width: 190, floats: true) {
                let name = query.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !name.isEmpty, model.loaded else { return }
                if let first = rows.first { edit(first) } else { add(name) }
            }
            // 更换目录期间不可导入，以免取用原目录的价格
            if let source = model.catalog?.config.catalog {
                Button(L("从 \(source.rawValue) 导入…")) { importing = true }.disabled(model.savingCatalog).fixedSize()
            }
            Button { add("") } label: { HStack(spacing: 5) { Image(systemName: "plus").font(Layout.font(10, .semibold)); Text(L("新增定价")) } }.disabled(store.client == nil).fixedSize()
        }
        .buttonStyle(GlassButtonStyle())
    }

    private var columns: [DataColumn<ModelPricing>] {
        func price(_ id: String, _ title: String, _ path: KeyPath<ModelPricing, String>) -> DataColumn<ModelPricing> { .init(id, title, width: 72, sorts: true) { UnitPrice($0[keyPath: path]) } }
        return [
            .init("name", L("模型"), width: 170, sorts: true) { Text($0.displayName.isEmpty ? $0.modelId : $0.displayName).fontWeight(.medium).truncationMode(.middle) },
            .init("id", L("模型 ID"), width: 190, sorts: true) { Text($0.modelId).font(.system(size: Layout.points(11), design: .monospaced)).foregroundStyle(.muted).truncationMode(.middle).help($0.modelId) },
            price("input", L("输入"), \.inputCostPerMillion), price("output", L("输出"), \.outputCostPerMillion),
            price("cacheRead", L("缓存命中"), \.cacheReadCostPerMillion), price("cacheWrite", L("缓存写入"), \.cacheCreationCostPerMillion),
            .init("delete", "", width: 24) { row in
                Button { deleting = row } label: { Image(systemName: "trash").font(Layout.font(11)).foregroundStyle(.muted) }
                    .buttonStyle(QuietButtonStyle(padding: 0)).help(L("删除")).accessibilityLabel(L("删除 \(row.displayName.isEmpty ? row.modelId : row.displayName) 的定价"))
            },
        ]
    }

    /// 未点选表头时保持价格表原有的顺序
    private func sorted(_ rows: [ModelPricing]) -> [ModelPricing] {
        let paths: [String: KeyPath<ModelPricing, String>] = ["input": \.inputCostPerMillion, "output": \.outputCostPerMillion, "cacheRead": \.cacheReadCostPerMillion, "cacheWrite": \.cacheCreationCostPerMillion]
        if let path = paths[order.column] {
            return rows.sorted { a, b in
                let (x, y) = (Double(a[keyPath: path]) ?? 0, Double(b[keyPath: path]) ?? 0)
                return x == y ? a.modelId < b.modelId : order.ascending ? x < y : x > y
            }
        }
        guard order.column == "name" || order.column == "id" else { return rows }
        func key(_ row: ModelPricing) -> String { order.column == "id" || row.displayName.isEmpty ? row.modelId : row.displayName }
        return rows.sorted { a, b in
            let result = key(a).localizedStandardCompare(key(b))
            return result == .orderedSame ? a.modelId < b.modelId : (result == .orderedAscending) != order.ascending
        }
    }

    @ViewBuilder
    private func placeholder(_ rows: [ModelPricing]) -> some View {
        let name = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if let problem = model.problem, model.rows.isEmpty {
            VStack(spacing: 10) {
                NoticeText(notice: .failure(problem))
                Button(L("重试")) { Task { await model.reload() } }
            }
            .padding(30)
        } else if model.rows.isEmpty {
            Text(L("暂无定价数据，请点击“新增定价”添加。")).foregroundStyle(.muted)
        } else if rows.isEmpty {
            VStack(spacing: 10) {
                Text(L("没有匹配“\(name)”的模型")).foregroundStyle(.muted)
                Button(L("新增 \(name) 的定价")) { add(name) }
            }
            .lineLimit(2)
            .padding(30)
        }
    }

    private func edit(_ row: ModelPricing) { editing = Editing(pricing: row, isNew: false) }
    private func add(_ modelID: String) { editing = Editing(pricing: PricingEditView.blank(modelID), isNew: true) }
}

private struct UnitPrice: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(PricingRules.unitPrice(text)).monospacedDigit() }
}

/// 有用量但没有价格的模型，其费用按 0 计入，需要提示。
private struct UnpricedHint: View {
    let models: [ModelStats]
    let add: (String) -> Void
    private static let named = 3

    var body: some View {
        HStack(spacing: 10) {
            NoticeText(notice: .warning(text))
            Spacer(minLength: 0)
            Menu(L("添加价格")) {
                ForEach(models, id: \.model) { model in
                    Button(L("\(model.model)（\(UsageFormat.tokens(model.totalTokens)) Token）")) { add(model.model) }
                }
            }
            .fixedSize()
        }
    }

    private var text: String {
        let names = models.prefix(Self.named).map(\.model).joined(separator: L("、"))
        return models.count > Self.named ? L("\(models.count) 个有用量的模型尚无价格，费用未计入：\(names) 等") : L("\(models.count) 个有用量的模型尚无价格，费用未计入：\(names)")
    }
}

/// 价格目录：来源、自动同步、同步范围与本地定价文件。
private struct CatalogPanel: View {
    @ObservedObject var model: PricingModel
    @State private var confirmingEnable = false
    @State private var choosing = false
    @Environment(\.tones) private var tones

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let state = model.catalog {
                content(state)
            } else if let problem = model.catalogProblem {
                HStack {
                    NoticeText(notice: .failure(problem))
                    Spacer()
                    Button(L("重试")) { Task { await model.reload() } }
                }
            } else {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, minHeight: 36)
            }
        }
        .padding(.horizontal, 18).padding(.vertical, 14)
        .card(tones)
        .sheet(isPresented: $choosing) {
            if let config = model.catalog?.config { CatalogSelectionView(model: model, config: config) }
        }
    }

    @ViewBuilder
    private func content(_ state: ModelsDevSyncState) -> some View {
        let config = state.config, source = config.catalog
        let busy = model.savingCatalog || model.syncing
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 4) {
                    Text(config.autoSyncEnabled ? L("\(source.rawValue) 同步 · 已开启") : L("\(source.rawValue) 同步 · 已关闭")).font(Layout.font(13, .semibold)).lineLimit(1)
                    SettingHelp(title: L("\(source.rawValue) 同步如何工作"), text: L("开启后，在后台获取所选模型的最新价格，最多每 6 小时一次；可以自动包含常用模型。"))
                }
                Text(lastSync(config))
                    .font(Layout.font(12))
                    .foregroundStyle(.muted)
                    .lineLimit(1)
                    .help(config.lastSyncAt.map { Date(timeIntervalSince1970: $0 / 1000).formatted(Date.FormatStyle(date: .abbreviated, time: .standard, locale: Language.current.locale)) } ?? "")
            }
            Spacer(minLength: 0)
            Select(title: L("定价数据源"), selection: Binding(get: { source }, set: { next in Task { await model.use(next) } })) {
                ForEach(CatalogSource.allCases) { Text($0.rawValue).tag($0) }
            }
            .disabled(busy)
            Toggle(L("自动同步 \(source.rawValue) 定价"), isOn: Binding(get: { config.autoSyncEnabled }, set: { on in
                if on { confirmingEnable = true } else { Task { await model.setAutoSync(false) } }
            }))
            .labelsHidden()
            .toggleStyle(.switch).controlSize(.small)
            .help(L("自动同步 \(source.rawValue) 定价"))
            .disabled(busy)
            Button(L("选择模型…")) { choosing = true }.disabled(busy)
            BusyButton(L("立即同步"), busy: model.syncing) { Task { await model.syncCatalog() } }.disabled(busy)
            Menu {
                Section(L("本地定价文件：\((state.configPath as NSString).abbreviatingWithTildeInPath)")) {
                    Button(L("在访达中显示")) { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: state.configPath)]) }
                    Button(L("重新加载文件")) { Task { await model.reloadLocalFile() } }
                }
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .help(L("更多定价操作"))
            .accessibilityLabel(L("更多定价操作"))
        }
        .alert(L("是否开启自动同步定价？"), isPresented: $confirmingEnable) {
            Button(L("开启自动同步")) { Task { await model.setAutoSync(true) } }
            Button(L("取消"), role: .cancel) {}
        } message: {
            Text(L("开启后，将在后台定期从 \(source.rawValue) 更新所选模型的价格（最多每 6 小时一次）。同一模型 ID 的内置价格与手动设置的价格都会被覆盖。"))
        }
        if let error = config.lastSyncError { NoticeText(notice: .failure(L("上次自动同步失败：\(error)"))) }
        if source == .modelInfoDev {
            Text(LocalizedStringKey(L("数据来自 [ModelInfo（modelinfo.dev）](https://modelinfo.dev)，以 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) 许可发布。"))).font(Layout.font(12)).foregroundStyle(.muted)
        }
    }

    private func lastSync(_ config: ModelsDevSyncConfig) -> String {
        let time = config.lastSyncAt.map { L("上次同步：\(UsageFormat.ago(Date(timeIntervalSince1970: $0 / 1000)))") } ?? L("从未同步")
        return config.includeCommonModels ? L("\(time) · 含常用模型") : time
    }
}
