import Foundation

/// 定价界面的数据与操作。
@MainActor
final class PricingModel: ObservableObject {
    @Published private(set) var rows: [ModelPricing] = []
    @Published private(set) var loaded = false
    @Published private(set) var problem: String?
    @Published private(set) var unpriced: [ModelStats] = []
    @Published private(set) var catalog: ModelsDevSyncState?
    @Published private(set) var catalogProblem: String?
    @Published private(set) var savingCatalog = false
    @Published private(set) var syncing = false
    @Published var notice: SettingNotice?

    let store: UsageStore
    private let get: WebFetch
    /// 目录在本界面打开期间保留一小时，两个选择对话框共用
    private var cached: (source: CatalogSource, at: Date, entries: [CatalogEntry])?
    private static let cacheAge: TimeInterval = 3600

    init(store: UsageStore, get: @escaping WebFetch = Web.get) {
        self.store = store
        self.get = get
    }

    private func client() throws -> UsageClient {
        guard let client = store.client else { throw UsageError(message: store.problem ?? L("用量数据库尚未打开")) }
        return client
    }

    func reload() async {
        // 价格文件可能在应用之外修改过：读取价格时核心库会先载入文件，随后再读同步设置
        do {
            rows = try await client().pricing()
            problem = nil
        } catch {
            problem = L("加载定价数据失败：\(error.localizedDescription)")
        }
        loaded = true
        await reloadCatalog()
        if let models = try? await client().models(.all) { unpriced = PricingRules.unpriced(models, pricing: rows) }
    }

    private func reloadCatalog() async {
        do {
            catalog = try await client().catalogState()
            catalogProblem = nil
        } catch {
            catalogProblem = L("加载本地定价配置失败：\(error.localizedDescription)")
        }
    }

    // MARK: 价格

    /// 保存一条价格，失败时抛出错误，由编辑界面显示。
    func save(_ pricing: ModelPricing, isNew: Bool) async throws {
        try await client().savePricing(PricingRules.trimmed(pricing))
        notice = .success(isNew ? L("定价已添加。") : L("定价已更新。"))
        store.bump()
    }

    func delete(_ modelID: String) async {
        do {
            try await client().deletePricing(modelID)
            notice = .success(L("定价已删除。"))
            store.bump()
        } catch {
            notice = .failure(L("删除失败：\(error.localizedDescription)"))
        }
    }

    func importEntry(_ entry: CatalogEntry) async throws {
        let client = try client()
        guard let pricing = try await client.resolvePricing([entry]).first else { return }
        try await client.savePricing(pricing)
        notice = .success(L("已导入 \(entry.modelName) 的定价。"))
        store.bump()
    }

    // MARK: 价格目录

    /// 取得目录内容；失败时再试一次。
    func entries(_ source: CatalogSource) async throws -> [CatalogEntry] {
        if let cached, cached.source == source, Date().timeIntervalSince(cached.at) < Self.cacheAge { return cached.entries }
        let loaded: [CatalogEntry]
        do {
            loaded = try await ModelCatalog.fetch(source, get: get)
        } catch {
            try await Task.sleep(for: .seconds(1))
            loaded = try await ModelCatalog.fetch(source, get: get)
        }
        cached = (source, Date(), loaded)
        return loaded
    }

    private func change(_ edit: (inout ModelsDevSyncConfig) -> Void) async throws {
        savingCatalog = true
        defer { savingCatalog = false }
        catalog = try await client().updateCatalogConfig(edit)
    }

    /// 更换目录后，上次同步的时间与错误信息不再适用；已开启自动同步时，随即从新目录同步一次。
    func use(_ source: CatalogSource) async {
        guard let catalog, source != catalog.config.catalog else { return }
        await report {
            try await self.change {
                $0.source = source.rawValue
                $0.lastSyncAt = nil
                $0.lastSyncError = nil
            }
        }
        if self.catalog?.config.catalog == source, self.catalog?.config.autoSyncEnabled == true { await syncCatalog() }
    }

    /// 开启后随即同步一次，此后由后台按间隔执行。
    func setAutoSync(_ on: Bool) async {
        await report { try await self.change { $0.autoSyncEnabled = on } }
        if on, catalog?.config.autoSyncEnabled == true { await syncCatalog() }
    }

    func save(_ selection: CatalogSelection) async throws {
        try await change(selection.apply)
        notice = .success(L("自动定价同步选择已保存。"))
    }

    func syncCatalog() async {
        guard !syncing else { return }
        syncing = true
        notice = nil
        defer { syncing = false }
        do {
            let get = get
            let outcome = try await CatalogSync(client: client(), load: { try await ModelCatalog.fetch($0, get: get) }).run(force: true)
            if !outcome.skipped {
                notice = .success(L("定价同步完成：检查 \(outcome.imported) 个模型，更新 \(outcome.changed) 个。"))
                store.bump()
            }
        } catch {
            notice = .failure(L("定价同步失败：\(error.localizedDescription)"))
        }
        await reloadCatalog()
    }

    func reloadLocalFile() async {
        notice = nil
        await reload()
        if let failure = problem ?? catalogProblem {
            notice = .failure(L("重新加载本地定价文件失败：\(failure)"))
        } else {
            notice = .success(L("本地定价文件已重新加载。"))
            store.bump()
        }
    }

    private func report(_ action: () async throws -> Void) async {
        do { try await action() } catch { notice = .failure(L("保存失败：\(error.localizedDescription)")) }
    }
}
