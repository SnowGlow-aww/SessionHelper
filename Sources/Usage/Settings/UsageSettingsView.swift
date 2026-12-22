import SwiftUI

// 移植自 cc-switch（MIT）的 src/components/usage/UsageSettingsSheet.tsx 与 UsageDisplaySection.tsx

/// 用量设置：数据来源、显示与定价。
struct UsageSettingsView: View {
    @ObservedObject var store: UsageStore
    @StateObject private var model: UsageSettingsModel
    let openPricing: () -> Void

    init(store: UsageStore, openPricing: @escaping () -> Void) {
        self.init(store: store, model: UsageSettingsModel(), openPricing: openPricing)
    }

    init(store: UsageStore, model: @autoclosure @escaping () -> UsageSettingsModel, openPricing: @escaping () -> Void) {
        self.store = store
        _model = StateObject(wrappedValue: model())
        self.openPricing = openPricing
    }

    var body: some View {
        SheetFrame(title: "用量设置") {
            ThemedForm {
                SourceSection(store: store, model: model)
                DisplaySection(store: store, model: model)
                Section("定价") {
                    LabeledContent {
                        Button("管理定价…", action: openPricing)
                    } label: {
                        SettingCaption("按模型设置每百万 Token 的价格，可从 models.dev 或 modelinfo.dev 同步。")
                    }
                }
            }
        }
        .frame(minWidth: 440, idealWidth: 460, minHeight: 360, idealHeight: 680)
        .onAppear { model.refreshAvailability() }
        .alert(model.confirming?.title ?? "", isPresented: $model.isConfirming, presenting: model.confirming) { action in
            switch action {
            case .rebuildCodex: Button("备份并重建", role: .destructive) { model.rebuildCodex(store) }
            case .importCCSwitch: Button("导入") { model.importCCSwitch(store) }
            }
            Button("取消", role: .cancel) {}
        } message: { Text($0.message) }
    }
}

@MainActor
final class UsageSettingsModel: ObservableObject {
    enum Confirmation {
        case rebuildCodex, importCCSwitch

        var title: String { self == .rebuildCodex ? "确认重建 Codex 用量" : "从 CC Switch 导入" }

        var message: String {
            switch self {
            case .rebuildCodex:
                return "此操作会清除现有 Codex 会话明细与汇总，再从本地 Codex 日志重新导入。\n\n已删除日志对应的历史将丢失；缺少父 rollout 的 fork 会暂缓导入。"
            case .importCCSwitch:
                return "将从 CC Switch 的数据库复制用量记录与模型价格。\n\n数据库以只读方式打开，CC Switch 的数据不会改变。供应商只复制名称，用于在统计中显示；其配置、账号与密钥不会读取。\n\n若本应用尚未设置过价格目录，将一并沿用 CC Switch 的定价同步设置，包括是否自动联网更新。"
            }
        }
    }

    @Published var isConfirming = false
    @Published private(set) var confirming: Confirmation?
    @Published private(set) var hasCCSwitch = false
    @Published var rebuilding = false
    @Published var importing = false
    @Published var fetchingRates = false
    @Published var ratesFailed = false
    @Published var syncNotice: SettingNotice?
    @Published var rebuildNotice: SettingNotice?
    @Published var importNotice: SettingNotice?
    /// 导入完成后，可沿用的 CC Switch 显示设置
    @Published var offer: CCSwitchSettings?

    private let database: String
    private let settingsFile: String
    private let get: WebFetch

    init(database: String = CCSwitchSettings.database, settingsFile: String = CCSwitchSettings.file, get: @escaping WebFetch = Web.get) {
        self.database = database
        self.settingsFile = settingsFile
        self.get = get
    }

    func refreshAvailability() { hasCCSwitch = FileManager.default.fileExists(atPath: database) }

    func confirm(_ action: Confirmation) {
        confirming = action
        isConfirming = true
    }

    func sync(_ store: UsageStore) async {
        syncNotice = nil
        await store.syncNow()
        if let problem = store.problem {
            syncNotice = .failure(problem)
        } else if let result = store.lastResult {
            let text = "同步完成：新增 \(UsageFormat.integer(result.imported)) 条，扫描 \(UsageFormat.integer(result.filesScanned)) 个文件，错误 \(result.errors.count) 个。"
            syncNotice = result.errors.isEmpty ? .success(text) : .warning(text)
        }
    }

    // 以下两项耗时较长，关闭设置后仍会继续执行到完成
    func rebuildCodex(_ store: UsageStore) { Task { await rebuildCodexNow(store) } }
    func importCCSwitch(_ store: UsageStore) { Task { await importCCSwitchNow(store) } }

    func rebuildCodexNow(_ store: UsageStore) async {
        guard let client = store.client, !rebuilding else { return }
        rebuilding = true
        rebuildNotice = nil
        defer { rebuilding = false }
        do {
            let r = try await client.rebuildCodex()
            let text = "重建完成：导入 \(UsageFormat.integer(r.imported)) 条，错误 \(r.errors.count) 个，疑似重复 \(r.suspectedDuplicates) 条，暂缓文件 \(r.deferredFiles) 个。"
            rebuildNotice = r.errors.isEmpty && r.deferredFiles == 0 ? .success(text) : .warning(text)
        } catch {
            rebuildNotice = .failure("Codex 用量重建失败：\(error.localizedDescription)")
        }
        // 重建失败时原有记录可能已经清除，同样需要重新取数
        store.bump()
    }

    func importCCSwitchNow(_ store: UsageStore) async {
        guard let client = store.client, !importing else { return }
        importing = true
        importNotice = nil
        offer = nil
        defer { importing = false }
        do {
            let r = try await client.importCCSwitch(path: database)
            importNotice = .success("导入完成：请求记录 \(UsageFormat.integer(r.requests)) 条，每日汇总 \(UsageFormat.integer(r.dailyRollups)) 条，模型价格 \(UsageFormat.integer(r.pricing)) 条，已扫描文件的记录 \(UsageFormat.integer(r.syncedFiles)) 条。")
            store.bump()
            if let found = CCSwitchSettings(path: settingsFile), !found.changes(from: store.settings).isEmpty { offer = found }
        } catch {
            importNotice = .failure("导入失败：\(error.localizedDescription)")
        }
    }

    func acceptOffer(_ store: UsageStore) {
        guard let offer else { return }
        store.settings = offer.merged(into: store.settings)
        self.offer = nil
        importNotice = .success("已沿用 CC Switch 的显示设置。")
        refreshRatesIfDue(store)
    }

    func refreshRatesIfDue(_ store: UsageStore) {
        guard ExchangeRates.isDue(store.settings) else { return }
        Task { await refreshRates(store) }
    }

    func refreshRates(_ store: UsageStore) async {
        guard !fetchingRates else { return }
        fetchingRates = true
        ratesFailed = false
        defer { fetchingRates = false }
        do {
            let fetched = try await ExchangeRates.fetch(get: get)
            // 写入最新的设置：等待期间用户可能已改动其他项目
            fetched.apply(to: &store.settings)
        } catch {
            ratesFailed = true
        }
    }
}

// MARK: 数据来源

private struct SourceSection: View {
    @ObservedObject var store: UsageStore
    @ObservedObject var model: UsageSettingsModel

    private static let coverage = "覆盖 \(UsageApp.allCases.count) 个应用：\(UsageApp.allCases.map(\.name).joined(separator: "、"))。"

    var body: some View {
        Section("数据来源") {
            VStack(alignment: .leading, spacing: 6) {
                // 问号按钮不可放在开关的标题内，否则点击会落到开关上
                LabeledContent {
                    Toggle("自动扫描会话日志", isOn: $store.settings.autoSync).labelsHidden().toggleStyle(.switch).controlSize(.small)
                } label: {
                    HStack(spacing: 4) {
                        Text("自动扫描会话日志")
                        SettingHelp(title: "会话日志是什么", text: "各应用写在本机的会话记录。本应用只从中读取用量，不会修改原文件。")
                    }
                }
                SettingCaption(Self.coverage)
                SettingCaption(store.settings.autoSync
                    ? "启动时与打开用量窗口时各扫描一次，之后按以下间隔扫描。"
                    : "自动扫描已关闭，仅在点击“立即同步”时扫描。")
            }
            if store.settings.autoSync {
                NumberRow(title: "用量窗口打开时的扫描间隔", value: $store.settings.refreshInterval, range: 5...3600, step: 5, unit: "秒")
                NumberRow(title: "其他时候的扫描间隔", value: $store.settings.backgroundMinutes, range: 1...1440, step: 5, unit: "分钟")
            }
            NumberRow(title: "请求明细保留", note: "更早的请求只保留每日合计，费用与用量统计不受影响。", value: $store.settings.retainDays, range: 1...3650, step: 10, unit: "天")
            VStack(alignment: .leading, spacing: 6) {
                LabeledContent("上次同步") {
                    HStack(spacing: 10) {
                        AgoText(date: store.lastSync, missing: "尚未同步")
                        BusyButton("立即同步", busy: store.syncing) { Task { await model.sync(store) } }
                            .disabled(store.client == nil || model.rebuilding || model.importing)
                    }
                }
                if store.client == nil, let problem = store.problem {
                    NoticeText(notice: .failure(problem))
                } else if let notice = model.syncNotice, !store.syncing {
                    NoticeText(notice: notice)
                }
            }
            VStack(alignment: .leading, spacing: 6) {
                LabeledContent {
                    BusyButton("重建 Codex 用量…", busy: model.rebuilding) { model.confirm(.rebuildCodex) }
                        .disabled(store.client == nil || store.syncing || model.importing)
                } label: {
                    HStack(spacing: 4) {
                        Text("Codex 用量维护")
                        SettingHelp(title: "Codex 用量维护做什么", text: "从本地 rollout 日志重新构建 Codex 会话用量。")
                    }
                }
                SettingCaption("重建前会自动备份数据库。若源 JSONL 已删除，对应历史将无法重新导入。")
                if let notice = model.rebuildNotice { NoticeText(notice: notice) }
            }
            VStack(alignment: .leading, spacing: 6) {
                LabeledContent("从 CC Switch 导入") {
                    BusyButton("导入…", busy: model.importing) { model.confirm(.importCCSwitch) }
                        .disabled(!model.hasCCSwitch || store.client == nil || store.syncing || model.rebuilding)
                }
                SettingCaption(model.hasCCSwitch ? "复制 CC Switch 已有的用量记录与模型价格。" : "未找到 CC Switch 的数据库（~/.cc-switch/cc-switch.db）。")
                if let notice = model.importNotice { NoticeText(notice: notice) }
                if let offer = model.offer { OfferView(offer: offer, store: store, model: model) }
            }
        }
    }
}

/// 导入完成后，询问是否沿用 CC Switch 的显示设置。
private struct OfferView: View {
    let offer: CCSwitchSettings
    @ObservedObject var store: UsageStore
    let model: UsageSettingsModel

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("是否沿用 CC Switch 的以下设置？").font(.callout.weight(.medium))
            SettingCaption(offer.changes(from: store.settings).map { "• " + $0 }.joined(separator: "\n"))
            HStack {
                Button("沿用") { model.acceptOffer(store) }
                Button("保留当前设置") { model.offer = nil }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(TrackStyle(), in: RoundedRectangle(cornerRadius: 6))
    }
}

private struct AgoText: View {
    let date: Date?
    let missing: String

    var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { context in
            Text(date.map { UsageFormat.ago($0, now: context.date) } ?? missing).foregroundStyle(.muted).monospacedDigit()
        }
    }
}

// MARK: 显示

private struct DisplaySection: View {
    @ObservedObject var store: UsageStore
    @ObservedObject var model: UsageSettingsModel

    var body: some View {
        Section("显示") {
            ChoiceRow("币种", selection: $store.settings.currency) {
                ForEach(DisplayCurrency.allCases) { Text($0.settingLabel).tag($0) }
            }
            .onChange(of: store.settings.currency) { model.refreshRatesIfDue(store) }
            if store.settings.currency != .USD {
                ChoiceRow("汇率来源", selection: $store.settings.rateSource) {
                    ForEach(RateSource.allCases, id: \.self) { Text($0.settingLabel).tag($0) }
                }
                .onChange(of: store.settings.rateSource) {
                    model.ratesFailed = false
                    model.refreshRatesIfDue(store)
                }
                if store.settings.rateSource == .auto {
                    AutomaticRate(store: store, model: model)
                } else {
                    ManualRate(store: store, currency: store.settings.currency).id(store.settings.currency)
                }
            }
            VStack(alignment: .leading, spacing: 6) {
                LabeledContent("面板今日用量") {
                    Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
                        GridRow { today(.cost); today(.tokens) }
                        GridRow { today(.requests); today(.hitRate) }
                    }
                }
                SettingCaption("显示在菜单栏面板顶部，最多选择 \(TodayItem.limit) 项；全部取消时不显示。")
            }
            ChoiceRow("趋势图样式", selection: $store.settings.trendChart) {
                ForEach(TrendChartType.allCases, id: \.self) { Text($0.settingLabel).tag($0) }
            }
        }
    }

    /// 已选满时，其余项目不可勾选。
    private func today(_ item: TodayItem) -> some View {
        let items = store.settings.todayItems
        return Toggle(item.settingLabel, isOn: Binding(
            get: { items.contains(item) },
            set: { store.settings.setToday(item, $0) }
        ))
        .toggleStyle(.checkbox)
        .disabled(items.count >= TodayItem.limit && !items.contains(item))
    }
}

private struct AutomaticRate: View {
    @ObservedObject var store: UsageStore
    @ObservedObject var model: UsageSettingsModel

    var body: some View {
        let settings = store.settings
        VStack(alignment: .leading, spacing: 6) {
            LabeledContent("汇率") {
                HStack(spacing: 10) {
                    Text("1 USD = \(ExchangeRates.text(settings.rate(for: settings.currency))) \(settings.currency.rawValue)")
                        .monospacedDigit()
                        .textSelection(.enabled)
                    BusyButton("立即更新", busy: model.fetchingRates) { Task { await model.refreshRates(store) } }
                }
            }
            if model.ratesFailed { NoticeText(notice: .failure(failure)) }
            Text(status).font(Layout.font(12)).foregroundStyle(.muted).fixedSize(horizontal: false, vertical: true)
        }
    }

    private var failure: String {
        store.settings.autoExchangeRates[store.settings.currency.rawValue] == nil ? "自动获取失败，暂用手动填写的汇率或预设汇率。" : "自动获取失败，暂用上次的汇率。"
    }

    private var status: AttributedString {
        let settings = store.settings
        let updated = settings.rateFetchedAt.map { "上次更新：\(UsageFormat.ago($0))。" } ?? "尚未获取到汇率。"
        var text = AttributedString(updated + "每天自动获取一次，仅用于换算显示；费用仍按美元记录。")
        let provider = ExchangeRates.attribution(settings.rateProvider)
        var link = AttributedString("汇率数据由 \(provider.name) 提供。")
        link.link = provider.url
        text.append(link)
        return text
    }
}

private struct ManualRate: View {
    @ObservedObject var store: UsageStore
    /// 固定为本行所属的币种：切换币种后，离开前的保存仍写入原币种
    let currency: DisplayCurrency
    @State private var draft: String
    @State private var invalid = false
    @FocusState private var focused: Bool

    init(store: UsageStore, currency: DisplayCurrency) {
        self.store = store
        self.currency = currency
        _draft = State(initialValue: ExchangeRates.text(store.settings.manualRate(for: currency)))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            LabeledContent("汇率") {
                HStack(spacing: 6) {
                    Text("1 USD =")
                    TextField("汇率", text: $draft)
                        .labelsHidden()
                        .textFieldStyle(.roundedBorder)
                        .multilineTextAlignment(.trailing)
                        .frame(width: Layout.size(96))
                        .focused($focused)
                        .onSubmit(commit)
                    Text(currency.rawValue)
                }
                .monospacedDigit()
            }
            if invalid {
                NoticeText(notice: .failure("请输入大于 0 的数字。"))
            } else {
                SettingCaption("手动填写，仅用于换算显示；费用仍按美元记录。将指针停留在换算后的金额上，可查看美元原值。")
            }
        }
        .onChange(of: draft) { invalid = false }
        .onChange(of: focused) { if !focused { commit() } }
        .onChange(of: store.settings.manualRate(for: currency)) { _, rate in if !focused { draft = ExchangeRates.text(rate) } }
        .onDisappear(perform: commit)
    }

    private func commit() {
        invalid = !store.settings.setManualRate(draft, for: currency)
    }
}
