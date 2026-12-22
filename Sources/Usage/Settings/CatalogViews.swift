import SwiftUI

// 移植自 cc-switch（MIT）的 src/components/usage/ModelsDevPickerDialog.tsx 与 ModelsDevAutoSyncPanel.tsx

/// 目录内容的获取状态。
enum CatalogLoad: Equatable {
    case loading
    case failed(String)
    case ready([CatalogEntry])

    var entries: [CatalogEntry] {
        if case .ready(let entries) = self { return entries }
        return []
    }
}

/// 从目录中选择一个模型，导入其价格。
struct CatalogImportView: View {
    let model: PricingModel
    let source: CatalogSource
    let imported: () -> Void

    @State private var load: CatalogLoad
    @State private var filter: CatalogFilter
    @State private var selected: String?
    @State private var importing = false
    @State private var problem: String?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.tones) private var tones

    /// 全部内容近万条：默认只列出最新发布的一批，搜索或筛选时匹配全部
    private static let defaultRows = 50
    private static let maximumRows = 200

    init(model: PricingModel, source: CatalogSource, load: CatalogLoad = .loading, filter: CatalogFilter = .init(), selected: String? = nil, imported: @escaping () -> Void) {
        self.model = model
        self.source = source
        self.imported = imported
        _load = State(initialValue: load)
        _filter = State(initialValue: filter)
        _selected = State(initialValue: selected)
    }

    var body: some View {
        let matches = filter.apply(load.entries)
        let rows = Array(matches.prefix(filter.isActive ? Self.maximumRows : Self.defaultRows))
        VStack(spacing: 0) {
            DialogHeader(title: "从 \(source.rawValue) 导入定价", text: "请选择要导入的模型（价格单位：美元 / 每百万 Token），每次导入一个。")
            CatalogContent(source: source, load: load, retry: { Task { await fetch() } }) {
                CatalogFilterBar(entries: load.entries, filter: $filter)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 10)
                Table(rows, selection: $selected) {
                    TableColumn("模型") { CatalogName(entry: $0, common: false) }
                    TableColumn("输入") { PriceText($0.input) }.width(Layout.size(64))
                    TableColumn("输出") { PriceText($0.output) }.width(Layout.size(64))
                    TableColumn("缓存命中") { PriceText($0.cacheRead) }.width(Layout.size(64))
                    TableColumn("缓存写入") { PriceText($0.cacheWrite) }.width(Layout.size(64))
                }
                .alternatingRowBackgrounds(.disabled).scrollContentBackground(.hidden)
                .overlay { if matches.isEmpty { Text("没有匹配的模型").foregroundStyle(.muted) } }
                CatalogCount(shown: rows.count, total: matches.count, filtering: filter.isActive)
            }
            Rule()
            HStack {
                if let problem { NoticeText(notice: .failure(problem)) }
                Spacer()
                Button("取消", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction).disabled(importing)
                BusyButton("导入", busy: importing) { Task { await run() } }
                    .keyboardShortcut(.defaultAction).buttonStyle(PrimaryButtonStyle())
                    .disabled(!matches.contains { $0.key == selected })
            }
            .padding(12)
        }
        .frame(width: 850, height: 640)
        .background(tones.ground)
        .task { if load == .loading { await fetch() } }
    }

    private func fetch() async {
        load = .loading
        do { load = .ready(try await model.entries(source)) } catch { load = .failed(error.localizedDescription) }
    }

    private func run() async {
        guard let entry = load.entries.first(where: { $0.key == selected }) else { return }
        importing = true
        defer { importing = false }
        do {
            try await model.importEntry(entry)
            dismiss()
            imported()
        } catch {
            problem = error.localizedDescription
        }
    }
}

/// 选择自动同步哪些模型。
struct CatalogSelectionView: View {
    let model: PricingModel
    @State private var selection: CatalogSelection
    @State private var load: CatalogLoad
    @State private var filter: CatalogFilter
    @State private var saving = false
    @State private var problem: String?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.tones) private var tones

    private static let defaultRows = 80
    private static let maximumRows = 300

    init(model: PricingModel, config: ModelsDevSyncConfig, load: CatalogLoad = .loading, filter: CatalogFilter = .init()) {
        self.model = model
        var selection = CatalogSelection(config: config)
        selection.use(load.entries)
        _selection = State(initialValue: selection)
        _load = State(initialValue: load)
        _filter = State(initialValue: filter)
    }

    var body: some View {
        let matches = filter.apply(load.entries)
        let rows = Array(matches.prefix(filter.isActive ? Self.maximumRows : Self.defaultRows))
        let effective = selection.effective
        VStack(spacing: 0) {
            DialogHeader(title: "选择自动同步定价的模型", text: "可通过搜索与供应商筛选，选择需要自动更新价格的模型；选择结果保存在本机。")
            CatalogContent(source: selection.source, load: load, retry: { Task { await fetch() } }) {
                VStack(alignment: .leading, spacing: 10) {
                    Toggle(isOn: $selection.includeCommon) {
                        Text("自动包含常用模型").fontWeight(.medium)
                        SettingCaption("自动选择 \(selection.common.count) 个近期的 Claude、GPT、Gemini、Grok、DeepSeek、Qwen、MiMo、LongCat、Kimi、MiniMax 与 GLM 模型。")
                    }
                    CatalogFilterBar(entries: load.entries, filter: $filter)
                    HStack {
                        Text("已选择 \(effective.count) 个模型").monospacedDigit().help("规范化后模型 ID 相同的选项只会导入一次。")
                        Spacer()
                        Button("全选筛选结果（\(matches.count)）") { selection.select(matches) }.disabled(matches.isEmpty)
                        Button("清空筛选结果") { selection.deselect(matches) }.disabled(matches.isEmpty)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 10)
                Table(rows) {
                    TableColumn("模型") { entry in
                        Toggle(isOn: Binding(get: { effective.contains(entry.key) }, set: { _ in selection.toggle(entry) })) {
                            CatalogName(entry: entry, common: selection.commonKeys.contains(entry.key))
                        }
                        .toggleStyle(.checkbox)
                    }
                    TableColumn("输入") { PriceText($0.input) }.width(Layout.size(64))
                    TableColumn("输出") { PriceText($0.output) }.width(Layout.size(64))
                    TableColumn("缓存命中") { PriceText($0.cacheRead) }.width(Layout.size(64))
                    TableColumn("缓存写入") { PriceText($0.cacheWrite) }.width(Layout.size(64))
                }
                .alternatingRowBackgrounds(.disabled).scrollContentBackground(.hidden)
                .overlay { if matches.isEmpty { Text("没有匹配的模型").foregroundStyle(.muted) } }
                CatalogCount(shown: rows.count, total: matches.count, filtering: filter.isActive)
            }
            Rule()
            HStack {
                if let problem { NoticeText(notice: .failure(problem)) }
                Spacer()
                Button("取消", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction).disabled(saving)
                BusyButton("保存", busy: saving) { Task { await save() } }
                    .keyboardShortcut(.defaultAction).buttonStyle(PrimaryButtonStyle())
                    .disabled(load.entries.isEmpty)
            }
            .padding(12)
        }
        .frame(width: 900, height: 700)
        .background(tones.ground)
        .task { if load == .loading { await fetch() } }
    }

    private func fetch() async {
        load = .loading
        do {
            let entries = try await model.entries(selection.source)
            selection.use(entries)
            load = .ready(entries)
        } catch {
            load = .failed(error.localizedDescription)
        }
    }

    private func save() async {
        saving = true
        defer { saving = false }
        do {
            try await model.save(selection)
            dismiss()
        } catch {
            problem = error.localizedDescription
        }
    }
}

// MARK: 共用部分

private struct DialogHeader: View {
    let title: String
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(Layout.font(14, .semibold))
            SettingCaption(text)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
    }
}

/// 获取完成后显示内容，此前显示进度，失败时可重试。
private struct CatalogContent<Content: View>: View {
    let source: CatalogSource
    let load: CatalogLoad
    let retry: () -> Void
    @ViewBuilder var content: Content

    var body: some View {
        switch load {
        case .ready:
            content
        case .loading:
            VStack(spacing: 10) {
                ProgressView()
                Text("正在从 \(source.rawValue) 获取…").foregroundStyle(.muted)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed(let message):
            VStack(spacing: 12) {
                NoticeText(notice: .failure(message))
                Button("重试", action: retry)
            }
            .padding(40)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

private struct CatalogFilterBar: View {
    let entries: [CatalogEntry]
    @Binding var filter: CatalogFilter

    var body: some View {
        HStack(spacing: 10) {
            Select(title: "供应商", selection: $filter.providerID, width: 190) {
                Text("全部供应商").tag(String?.none)
                Divider()
                ForEach(CatalogFilter.providers(entries), id: \.id) { Text($0.name).tag(String?.some($0.id)) }
            }
            SearchField(prompt: "搜索模型或供应商", text: $filter.query)
        }
    }
}

private struct CatalogName: View {
    let entry: CatalogEntry
    let common: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            HStack(spacing: 6) {
                Text(entry.modelName).lineLimit(1).layoutPriority(1)
                Text(entry.providerName).foregroundStyle(.muted).lineLimit(1)
                if common {
                    Badge(text: "常用")
                }
                if !entry.releaseDate.isEmpty { Text(entry.releaseDate).font(Layout.font(11)).foregroundStyle(.faint).fixedSize() }
            }
            Text(entry.normalizedID).font(.caption.monospaced()).foregroundStyle(.muted).lineLimit(1).truncationMode(.middle)
        }
        .help(entry.modelID)
        .padding(.vertical, 2)
    }
}

private struct PriceText: View {
    let value: Double?
    init(_ value: Double?) { self.value = value }

    var body: some View {
        Text(ModelCatalog.priceLabel(value)).monospacedDigit().foregroundStyle(value == nil ? .secondary : .primary).help(value == nil ? "目录未公布此项价格" : "")
    }
}

private struct CatalogCount: View {
    let shown: Int
    let total: Int
    let filtering: Bool

    var body: some View {
        if total > shown {
            Text(filtering ? "仅显示前 \(shown) 条，共 \(total) 条结果，请缩小搜索范围。" : "默认显示最新发布的 \(shown) 个模型（共 \(total) 个），输入关键字可搜索全部。")
                .font(Layout.font(12))
                .foregroundStyle(.muted)
                .monospacedDigit()
                .frame(maxWidth: .infinity)
                .padding(.vertical, 7)
        }
    }
}
