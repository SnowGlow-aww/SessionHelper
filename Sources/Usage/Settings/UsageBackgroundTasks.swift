import Foundation

/// 到期后在后台更新汇率与模型价格。两者都只在用户开启自动更新时联网。
@MainActor
enum UsageBackgroundTasks {
    private static let runner = BackgroundUpdater()

    /// 每次扫描后调用；未到时间时立即返回。
    static func runIfDue(store: UsageStore) async {
        // 汇率写回设置时 UsageStore 会重建定时任务，并取消正在执行的那一个；放在独立任务中，避免随之中断
        await Task { await runner.run(store) }.value
    }
}

@MainActor
final class BackgroundUpdater {
    /// 失败后隔一段时间再试；不提示，继续使用已有的汇率与价格
    static let retryDelay: TimeInterval = 3600
    /// 用量窗口打开时每隔几秒就会扫描一次，同步设置不必每次都读取
    static let checkInterval: TimeInterval = 300

    private let get: WebFetch
    private let now: () -> Date
    private var running = false
    private var nextRates = Date.distantPast
    private var nextCatalog = Date.distantPast

    init(get: @escaping WebFetch = Web.get, now: @escaping () -> Date = Date.init) {
        self.get = get
        self.now = now
    }

    func run(_ store: UsageStore) async {
        guard !running else { return }
        running = true
        defer { running = false }
        await updateRates(store)
        await updateCatalog(store)
    }

    private func updateRates(_ store: UsageStore) async {
        guard ExchangeRates.isDue(store.settings, now: now()), now() >= nextRates else { return }
        nextRates = now().addingTimeInterval(Self.retryDelay)
        guard let fetched = try? await ExchangeRates.fetch(get: get, now: now) else { return }
        // 写入最新的设置：等待期间用户可能已改动其他项目
        fetched.apply(to: &store.settings)
    }

    private func updateCatalog(_ store: UsageStore) async {
        guard let client = store.client, now() >= nextCatalog else { return }
        nextCatalog = now().addingTimeInterval(Self.checkInterval)
        let get = get
        let sync = CatalogSync(client: client, load: { try await ModelCatalog.fetch($0, get: get) }, now: now)
        do {
            if try await !sync.run(force: false).skipped { store.bump() }
        } catch {
            nextCatalog = now().addingTimeInterval(Self.retryDelay)
        }
    }
}
