import Foundation

// 移植自 cc-switch（MIT）的 src/lib/modelsDevAutoSync.ts 与 src/components/usage/ModelsDevAutoSyncPanel.tsx

extension ModelsDevSyncConfig {
    var catalog: CatalogSource { CatalogSource(saved: source) }

    var arguments: [String: Any] {
        ["source": catalog.rawValue, "autoSyncEnabled": autoSyncEnabled, "includeCommonModels": includeCommonModels, "selectedModelKeys": selectedModelKeys,
         "excludedCommonModelKeys": excludedCommonModelKeys, "lastSyncAt": lastSyncAt.map { Int($0) } ?? NSNull(), "lastSyncError": lastSyncError ?? NSNull()]
    }
}

extension UsageClient {
    func catalogState() async throws -> ModelsDevSyncState { try await run("get_models_dev_sync_config") }

    /// 读取最新设置后只改动需要改动的部分，不覆盖后台同步刚写入的时间与错误信息。
    func updateCatalogConfig(_ change: (inout ModelsDevSyncConfig) -> Void) async throws -> ModelsDevSyncState {
        var state = try await catalogState()
        change(&state.config)
        try await perform("save_models_dev_sync_config", ["config": state.config.arguments])
        return state
    }

    /// 返回更新的行数；目录已更换或自动同步已关闭时为 nil，结果未写入。
    fileprivate func recordCatalogSync(_ source: CatalogSource, force: Bool, result: [String: Any]) async throws -> Int? {
        try await run("record_models_dev_sync_result", ["expectedSource": source.rawValue, "force": force, "result": result])
    }

    /// 转为要保存的价格；存在未公布的缓存价格时，先读取现有价格以便沿用。
    func resolvePricing(_ entries: [CatalogEntry]) async throws -> [ModelPricing] {
        let needsCurrent = entries.contains { $0.cacheRead == nil || $0.cacheWrite == nil }
        return ModelCatalog.pricing(entries, current: needsCurrent ? try await pricing() : [])
    }
}

/// 从公开目录更新模型价格。
struct CatalogSync {
    struct Outcome: Equatable {
        var skipped = true
        /// 写入的模型数
        var imported = 0
        /// 价格有变化的模型数
        var changed = 0
        var syncedAt: Double?
    }

    /// 自动同步的最短间隔
    static let interval: TimeInterval = 6 * 3600

    var client: UsageClient
    var load: (CatalogSource) async throws -> [CatalogEntry] = { try await ModelCatalog.fetch($0) }
    var now: () -> Date = Date.init

    private var milliseconds: Double { (now().timeIntervalSince1970 * 1000).rounded() }

    /// force 为真表示用户手动同步：不检查开关与间隔。
    func run(force: Bool) async throws -> Outcome {
        let initial = try await client.catalogState().config
        let source = initial.catalog
        let recent = initial.lastSyncAt.map { milliseconds - $0 < Self.interval * 1000 } ?? false
        if !force, !initial.autoSyncEnabled || recent { return Outcome(syncedAt: initial.lastSyncAt) }

        do {
            let entries = try await load(source)
            // 下载期间设置可能已改变，以最新的为准
            let latest = try await client.catalogState().config
            if latest.catalog != source || !force && !latest.autoSyncEnabled { return Outcome(syncedAt: latest.lastSyncAt) }
            let pricing = try await client.resolvePricing(ModelCatalog.selection(entries, config: latest, source: source))
            let syncedAt = milliseconds
            let rows = pricing.map { ["modelId": $0.modelId, "displayName": $0.displayName, "inputCostPerMillion": $0.inputCostPerMillion, "outputCostPerMillion": $0.outputCostPerMillion,
                                      "cacheReadCostPerMillion": $0.cacheReadCostPerMillion, "cacheCreationCostPerMillion": $0.cacheCreationCostPerMillion] }
            guard let changed = try await client.recordCatalogSync(source, force: force, result: ["status": "success", "syncedAt": Int(syncedAt), "entries": rows]) else { return Outcome() }
            return Outcome(skipped: false, imported: pricing.count, changed: changed, syncedAt: syncedAt)
        } catch {
            if let latest = try? await client.catalogState().config, latest.catalog != source { return Outcome(syncedAt: latest.lastSyncAt) }
            do {
                if try await client.recordCatalogSync(source, force: force, result: ["status": "failure", "error": error.localizedDescription]) == nil { return Outcome() }
            } catch {
                // 错误信息未能保存时，仍以原先的错误为准
            }
            throw error
        }
    }
}

/// “选择模型”对话框中的勾选状态。
struct CatalogSelection {
    let source: CatalogSource
    var includeCommon: Bool
    private(set) var selected: Set<String>
    /// 两个目录的排除记录都保留：排除按模型 ID 生效，不分目录
    private(set) var excluded: Set<String>
    private(set) var common: [CatalogEntry] = []
    private(set) var commonKeys: Set<String> = []

    init(config: ModelsDevSyncConfig) {
        source = config.catalog
        includeCommon = config.includeCommonModels
        selected = Set(config.selectedModelKeys.filter(config.catalog.owns))
        excluded = Set(config.excludedCommonModelKeys)
    }

    mutating func use(_ entries: [CatalogEntry]) {
        common = ModelCatalog.commonModels(entries, source: source)
        commonKeys = Set(common.map(\.key))
    }

    /// 实际会同步的模型：手动选择的，加上未被排除的常用模型。
    var effective: Set<String> {
        guard includeCommon else { return selected }
        let excludedIDs = ModelCatalog.excludedIDs(excluded)
        return selected.union(common.lazy.filter { !excludedIDs.contains($0.normalizedID) }.map(\.key))
    }

    mutating func toggle(_ entry: CatalogEntry) {
        guard effective.contains(entry.key) else { return select([entry]) }
        selected.remove(entry.key)
        if includeCommon, commonKeys.contains(entry.key) { excluded.insert(entry.key) } else { excluded.remove(entry.key) }
    }

    mutating func select(_ entries: [CatalogEntry]) {
        selected.formUnion(entries.map(\.key))
        excluded.subtract(entries.map(\.key))
    }

    mutating func deselect(_ entries: [CatalogEntry]) {
        selected.subtract(entries.map(\.key))
        if includeCommon { excluded.formUnion(entries.lazy.map(\.key).filter(commonKeys.contains)) }
    }

    /// 写回设置；另一目录中已选择的模型原样保留。
    func apply(to config: inout ModelsDevSyncConfig) {
        let others = config.selectedModelKeys.filter { !source.owns($0) }
        config.source = source.rawValue
        config.includeCommonModels = includeCommon
        config.selectedModelKeys = Set(others + selected).sorted()
        config.excludedCommonModelKeys = excluded.sorted()
    }
}
