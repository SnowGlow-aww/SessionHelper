import SwiftUI

// 移植自 cc-switch（MIT）的 src/components/usage/PricingConfigPanel.tsx 与 ModelsDevAutoSyncPanel.tsx

/// 模型定价：价格目录的同步，以及价格表的查找与编辑。
struct PricingView: View {
    @ObservedObject private var store: UsageStore
    @StateObject private var model: PricingModel
    @State private var query: String
    @State private var selected: String?
    @State private var editing: Editing?
    @State private var deleting: ModelPricing?
    @State private var importing = false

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
        let rows = PricingRules.filter(model.rows, query: query)
        SheetFrame(title: "管理定价") {
            VStack(alignment: .leading, spacing: 12) {
                // 数据库无法打开时，错误信息只在价格表中显示一次
                if model.catalog != nil || model.problem == nil { CatalogPanel(model: model) }
                if let notice = model.notice { NoticeText(notice: notice) }
                if !model.unpriced.isEmpty { UnpricedHint(models: model.unpriced) { add($0) } }
                toolbar(rows)
            }
            .padding(16)
            if model.loaded {
                table(rows)
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(minWidth: 680, idealWidth: 760, minHeight: 420, idealHeight: 600)
        .task(id: store.revision) { await model.reload() }
        .sheet(item: $editing) { PricingEditView(model: model, pricing: $0.pricing, isNew: $0.isNew) }
        .sheet(isPresented: $importing) {
            if let source = model.catalog?.config.catalog { CatalogImportView(model: model, source: source) {} }
        }
        .alert("确认删除", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), presenting: deleting) { row in
            Button("删除", role: .destructive) { Task { await model.delete(row.modelId) } }
            Button("取消", role: .cancel) {}
        } message: {
            Text("确定要删除 \($0.displayName.isEmpty ? $0.modelId : $0.displayName) 的定价吗？此操作无法撤销。")
        }
    }

    private func toolbar(_ rows: [ModelPricing]) -> some View {
        HStack(spacing: 10) {
            HStack(spacing: 4) {
                Text("模型定价 · \(model.rows.count)").font(Layout.font(13, .semibold)).monospacedDigit()
                SettingHelp(title: "成本如何计算", text: "每条请求按模型定价计算成本：新增输入、输出、缓存命中、缓存写入各乘以对应单价，再相加。")
            }
            .fixedSize()
            Text("美元 / 每百万 Token").font(Layout.font(12)).foregroundStyle(.muted).fixedSize()
            Spacer(minLength: 0)
            SearchBox(text: $query, prompt: "搜索模型 ID 或名称") {
                let name = query.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !name.isEmpty, model.loaded else { return }
                if let first = rows.first { edit(first) } else { add(name) }
            }
            .frame(minWidth: Layout.size(120), maxWidth: Layout.size(200))
            // 更换目录期间不可导入，以免取用原目录的价格
            if let source = model.catalog?.config.catalog {
                Button("从 \(source.rawValue) 导入…") { importing = true }.disabled(model.savingCatalog).fixedSize()
            }
            Button { add("") } label: { Label("新增定价", systemImage: "plus") }.disabled(store.client == nil).fixedSize()
        }
    }

    private func table(_ rows: [ModelPricing]) -> some View {
        Table(rows, selection: $selected) {
            TableColumn("模型") { row in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(row.displayName.isEmpty ? row.modelId : row.displayName).lineLimit(1)
                    if !row.displayName.isEmpty, row.displayName != row.modelId {
                        Text(row.modelId).font(.caption.monospaced()).foregroundStyle(.muted).lineLimit(1).truncationMode(.middle)
                    }
                }
                .help(row.modelId)
            }
            TableColumn("输入") { UnitPrice($0.inputCostPerMillion) }.width(Layout.size(76))
            TableColumn("输出") { UnitPrice($0.outputCostPerMillion) }.width(Layout.size(76))
            TableColumn("缓存命中") { UnitPrice($0.cacheReadCostPerMillion) }.width(Layout.size(76))
            TableColumn("缓存写入") { UnitPrice($0.cacheCreationCostPerMillion) }.width(Layout.size(76))
            TableColumn("操作") { row in
                let name = row.displayName.isEmpty ? row.modelId : row.displayName
                HStack(spacing: 10) {
                    Button { edit(row) } label: { Image(systemName: "pencil") }.help("编辑").accessibilityLabel("编辑 \(name) 的定价")
                    Button { deleting = row } label: { Image(systemName: "trash") }.help("删除").accessibilityLabel("删除 \(name) 的定价")
                }
                .buttonStyle(.borderless)
            }
            .width(Layout.size(52))
        }
        .contextMenu(forSelectionType: String.self) { ids in
            if let row = rows.first(where: { ids.contains($0.modelId) }) {
                Button("编辑…") { edit(row) }
                Button("删除…", role: .destructive) { deleting = row }
            }
        } primaryAction: { ids in
            if let row = rows.first(where: { ids.contains($0.modelId) }) { edit(row) }
        }
        .onDeleteCommand { deleting = rows.first { $0.modelId == selected } }
        .alternatingRowBackgrounds(rows.isEmpty ? .disabled : .automatic)
        .overlay { placeholder(rows) }
    }

    @ViewBuilder
    private func placeholder(_ rows: [ModelPricing]) -> some View {
        let name = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if let problem = model.problem, model.rows.isEmpty {
            VStack(spacing: 10) {
                NoticeText(notice: .failure(problem))
                Button("重试") { Task { await model.reload() } }
            }
            .padding(30)
        } else if model.rows.isEmpty {
            Text("暂无定价数据，请点击“新增定价”添加。").foregroundStyle(.muted)
        } else if rows.isEmpty {
            VStack(spacing: 10) {
                Text("没有匹配“\(name)”的模型").foregroundStyle(.muted)
                Button("新增 \(name) 的定价") { add(name) }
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
            Menu("添加价格") {
                ForEach(models, id: \.model) { model in
                    Button("\(model.model)（\(UsageFormat.tokens(model.totalTokens)) Token）") { add(model.model) }
                }
            }
            .fixedSize()
        }
    }

    private var text: String {
        let names = models.prefix(Self.named).map(\.model).joined(separator: "、")
        return "\(models.count) 个有用量的模型尚无价格，费用未计入：\(names)\(models.count > Self.named ? " 等" : "")"
    }
}

/// 价格目录：来源、自动同步、同步范围与本地定价文件。
private struct CatalogPanel: View {
    @ObservedObject var model: PricingModel
    @State private var confirmingEnable = false
    @State private var choosing = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let state = model.catalog {
                content(state)
            } else if let problem = model.catalogProblem {
                HStack {
                    NoticeText(notice: .failure(problem))
                    Spacer()
                    Button("重试") { Task { await model.reload() } }
                }
            } else {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, minHeight: 36)
            }
        }
        .padding(12)
        .background(TrackStyle(), in: RoundedRectangle(cornerRadius: 8))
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
                    Text("\(source.rawValue) 同步 · \(config.autoSyncEnabled ? "已开启" : "已关闭")").font(Layout.font(13, .semibold)).lineLimit(1)
                    SettingHelp(title: "\(source.rawValue) 同步如何工作", text: "开启后，在后台获取所选模型的最新价格，最多每 6 小时一次；可以自动包含常用模型。")
                }
                Text(lastSync(config))
                    .font(Layout.font(12))
                    .foregroundStyle(.muted)
                    .lineLimit(1)
                    .help(config.lastSyncAt.map { Date(timeIntervalSince1970: $0 / 1000).formatted(date: .abbreviated, time: .standard) } ?? "")
            }
            Spacer(minLength: 0)
            Picker("定价数据源", selection: Binding(get: { source }, set: { next in Task { await model.use(next) } })) {
                ForEach(CatalogSource.allCases) { Text($0.rawValue).tag($0) }
            }
            .labelsHidden()
            .fixedSize()
            .disabled(busy)
            Toggle("自动同步 \(source.rawValue) 定价", isOn: Binding(get: { config.autoSyncEnabled }, set: { on in
                if on { confirmingEnable = true } else { Task { await model.setAutoSync(false) } }
            }))
            .labelsHidden()
            .toggleStyle(.switch)
            .controlSize(.small)
            .help("自动同步 \(source.rawValue) 定价")
            .disabled(busy)
            Button("选择模型…") { choosing = true }.disabled(busy)
            BusyButton("立即同步", busy: model.syncing) { Task { await model.syncCatalog() } }.disabled(busy)
            Menu {
                Section("本地定价文件：\((state.configPath as NSString).abbreviatingWithTildeInPath)") {
                    Button("在访达中显示") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: state.configPath)]) }
                    Button("重新加载文件") { Task { await model.reloadLocalFile() } }
                }
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .help("更多定价操作")
            .accessibilityLabel("更多定价操作")
        }
        .alert("是否开启自动同步定价？", isPresented: $confirmingEnable) {
            Button("开启自动同步") { Task { await model.setAutoSync(true) } }
            Button("取消", role: .cancel) {}
        } message: {
            Text("开启后，将在后台定期从 \(source.rawValue) 更新所选模型的价格（最多每 6 小时一次）。同一模型 ID 的内置价格与手动设置的价格都会被覆盖。")
        }
        if let error = config.lastSyncError { NoticeText(notice: .failure("上次自动同步失败：\(error)")) }
        if source == .modelInfoDev {
            Text("数据来自 [ModelInfo（modelinfo.dev）](https://modelinfo.dev)，以 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) 许可发布。").font(Layout.font(12)).foregroundStyle(.muted)
        }
    }

    private func lastSync(_ config: ModelsDevSyncConfig) -> String {
        let time = config.lastSyncAt.map { "上次同步：\(UsageFormat.ago(Date(timeIntervalSince1970: $0 / 1000)))" } ?? "从未同步"
        return config.includeCommonModels ? "\(time) · 含常用模型" : time
    }
}
