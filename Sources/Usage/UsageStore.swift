import Foundation
import SwiftUI

/// 用量数据的入口：打开数据库、定期扫描会话日志、保存设置。视图以 revision 为依据重新取数。
@MainActor
final class UsageStore: ObservableObject {
    @Published var settings: UsageSettings { didSet { if settings != oldValue { save(oldValue) } } }
    /// 数据或价格每次变化时加一
    @Published private(set) var revision = 0
    @Published private(set) var syncing = false
    @Published private(set) var lastSync: Date?
    @Published private(set) var lastResult: SessionSyncResult?
    @Published var problem: String?

    let client: UsageClient?
    /// 用量窗口打开时与在后台时，分别按设置的间隔扫描
    /// 重建视图时，新的先出现、旧的后消失，因此计数而不是记开关。刚扫描过的，打开时不再立即扫描
    var viewers = 0 {
        didSet { if (viewers > 0) != (oldValue > 0) { schedule(immediately: windowOpen && lastSync.map { Date().timeIntervalSince($0) > Double(settings.refreshInterval) } ?? true) } }
    }
    var windowOpen: Bool { viewers > 0 }
    /// 正在进行、不可中断的操作数，例如重建与导入
    var working = 0

    private let defaults: UserDefaults?
    private var timer: Task<Void, Never>?
    private var maintainedOn: Date?
    private var pruning: Task<Void, Never>?
    /// 缩短保留天数后，等待多久再清理：逐级调整时只取最后的值。测试时替换
    var pruneDelay = Duration.seconds(3)
    nonisolated static let key = "usageSettings"

    nonisolated static var folder: String {
        NSSearchPathForDirectoriesInDomains(.applicationSupportDirectory, .userDomainMask, true)[0] + "/SessionHelper"
    }

    /// 正式使用：数据保存在 Application Support/SessionHelper。
    convenience init() {
        var client: UsageClient?
        var problem: String?
        do {
            let path = ProcessInfo.processInfo.environment["SESSIONHELPER_USAGE_DB"] ?? Self.folder + "/usage.db"
            try FileManager.default.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
            let backup = Backup(data: Self.folder, folder: "")
            do { client = UsageClient(backend: try CoreBackend(database: path)) } catch {
                // 恢复的数据库无法打开：换回原有的再试一次。
                guard backup.undoRestore() else { throw error }
                client = UsageClient(backend: try CoreBackend(database: path))
                problem = L("恢复的备份无法使用，已换回原有数据：\(error.localizedDescription)")
            }
            backup.confirmRestore()
        } catch {
            problem = L("无法打开用量数据库：\(error.localizedDescription)")
        }
        self.init(client: client, defaults: .standard)
        self.problem = problem
        schedule(immediately: true)
    }

    /// 演示与测试：不读写设置，也不自动扫描。
    init(client: UsageClient?, defaults: UserDefaults? = nil, settings: UsageSettings? = nil) {
        self.client = client
        self.defaults = defaults
        self.settings = settings ?? defaults?.data(forKey: Self.key).flatMap { try? JSONDecoder().decode(UsageSettings.self, from: $0) } ?? UsageSettings()
    }

    func bump() { revision += 1 }

    func syncNow() async {
        guard let client, !syncing else { return }
        syncing = true
        defer { syncing = false }
        do {
            try await maintain()
            let first = try await client.firstDate() == nil
            // 首次扫描前先取得模型价格：之后补算的费用不含一小时缓存写入的加价，会略微偏低。
            if first { await UsageBackgroundTasks.runIfDue(store: self) }
            let result = try await client.sync()
            // 首次扫描会读入大量旧明细，随即汇总。
            if first, result.imported > 0 { try await client.maintain(retainDays: settings.retainDays) }
            lastResult = result
            lastSync = Date()
            problem = nil
            // 扫描期间缩短了保留天数的，在此清理
            if try await maintain() || result.imported > 0 || revision == 0 { bump() }
            // 联网更新汇率与价格可能较慢，不应使“立即同步”一直处于进行中。
            Task { await UsageBackgroundTasks.runIfDue(store: self) }
        } catch {
            problem = L("同步失败：\(error.localizedDescription)")
        }
    }

    /// 把超过保留天数的明细汇总为每日合计，每天一次。
    @discardableResult
    private func maintain() async throws -> Bool {
        guard let client, maintainedOn.map({ !Calendar.current.isDateInToday($0) }) ?? true else { return false }
        maintainedOn = Date()
        do { try await client.maintain(retainDays: settings.retainDays) } catch { maintainedOn = nil; throw error }
        return true
    }

    /// 缩短保留天数后随即清理，不论是否自动扫描。
    private func prune() {
        pruning?.cancel()
        pruning = Task { [weak self, pruneDelay] in
            guard (try? await Task.sleep(for: pruneDelay)) != nil, let self else { return }
            self.maintainedOn = nil
            guard !self.syncing else { return }
            self.syncing = true
            defer { self.syncing = false }
            do { while try await self.maintain() { self.bump() } } catch { self.problem = L("同步失败：\(error.localizedDescription)") }
        }
    }

    private func save(_ old: UsageSettings) {
        if let data = try? JSONEncoder().encode(settings) { defaults?.set(data, forKey: Self.key) }
        if settings.retainDays < old.retainDays { prune() }
        // 只有与扫描有关的改动才重新计时。
        if old.autoSync != settings.autoSync || old.refreshInterval != settings.refreshInterval || old.backgroundMinutes != settings.backgroundMinutes { schedule(immediately: false) }
    }

    private func schedule(immediately: Bool) {
        timer?.cancel()
        guard defaults != nil, client != nil else { return }
        guard settings.autoSync else {
            // 不扫描日志时，汇率与价格仍按各自的间隔更新。
            timer = Task { [weak self] in
                while !Task.isCancelled {
                    if let self { await UsageBackgroundTasks.runIfDue(store: self) }
                    try? await Task.sleep(for: .seconds(1800), tolerance: .seconds(180))
                }
            }
            return
        }
        let interval = windowOpen ? TimeInterval(settings.refreshInterval) : TimeInterval(settings.backgroundMinutes * 60)
        timer = Task { [weak self] in
            if immediately { await self?.syncNow() }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(interval), tolerance: .seconds(interval / 10))
                if Task.isCancelled { return }
                await self?.syncNow()
            }
        }
    }
}
