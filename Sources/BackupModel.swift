import AppKit

/// 定期备份，以及设置中的备份操作。
@MainActor
final class BackupModel: ObservableObject {
    @Published private(set) var items: [Backup.Item] = []
    /// 备份文件夹存在而无法读取
    @Published private(set) var unreadable = false
    @Published private(set) var working = false
    @Published private(set) var lastBackup: Date?
    @Published var message: String?
    @Published private(set) var failed = false
    /// 自动备份首次失败时通知
    var onFailure: ((String) -> Void)?

    private let settings: SettingsStore
    private let usage: UsageStore
    private var timer: Task<Void, Never>?
    private static let key = "lastBackup"
    private static let errorKey = "lastBackupError"
    private var retryAfter = Date.distantPast

    init(settings: SettingsStore, usage: UsageStore, automatic: Bool = true) {
        self.settings = settings
        self.usage = usage
        guard automatic else { return }
        lastBackup = UserDefaults.standard.object(forKey: Self.key) as? Date
        if let error = UserDefaults.standard.string(forKey: Self.errorKey) { report(error, failed: true) }
        timer = Task { [weak self] in
            // 启动后稍候再检查，避开首次扫描。
            try? await Task.sleep(for: .seconds(60))
            while !Task.isCancelled {
                await self?.runIfDue()
                try? await Task.sleep(for: .seconds(600), tolerance: .seconds(60))
            }
        }
    }

    var folder: String {
        let custom = settings.value.backups.folder
        return custom.isEmpty ? Backup.iCloudDrive + "/SessionHelper" : (custom as NSString).expandingTildeInPath
    }

    var usesICloud: Bool { settings.value.backups.folder.isEmpty }

    private var backup: Backup { Backup(data: UsageStore.folder, folder: folder) }

    private func runIfDue() async {
        let options = settings.value.backups
        guard let interval = options.schedule.interval, options.settings || options.usage || options.history else { return }
        // 时钟曾被调快时，上次备份的时间可能晚于现在。
        if let lastBackup, lastBackup <= Date(), Date().timeIntervalSince(lastBackup) < interval { return }
        guard Date() >= retryAfter else { return }
        let known = UserDefaults.standard.string(forKey: Self.errorKey) != nil
        await create()
        if failed, let message {
            retryAfter = Date().addingTimeInterval(3600)
            if !known { onFailure?(message) }
        }
    }

    func create() async {
        guard !working else { return }
        if usesICloud, !Backup.iCloudAvailable {
            record(L("未找到 iCloud 云盘，请在系统设置中登录 iCloud 并开启“iCloud 云盘”，或选择其他文件夹"), failed: true)
            return
        }
        working = true
        defer { working = false }
        let backup = backup, options = settings.value.backups, data = settings.export(usage: usage.settings)
        do {
            try await Task.detached(priority: .utility) {
                let path = try backup.create(.init(settings: options.settings, usage: options.usage, history: options.history), settings: data)
                try backup.prune(keeping: options.keep, keep: path)
            }.value
            lastBackup = Date()
            UserDefaults.standard.set(lastBackup, forKey: Self.key)
            record(L("备份完成"), failed: false)
        } catch {
            record(L("备份失败：\(error.localizedDescription)"), failed: true)
        }
        await refresh()
    }

    func refresh() async {
        let backup = backup
        do {
            items = try await Task.detached { try backup.list() }.value
            unreadable = false
        } catch {
            items = []
            unreadable = true
            report(L("无法读取备份文件夹：\(error.localizedDescription)"), failed: true)
        }
    }

    /// 准备恢复后重新启动：数据库须在尚未打开时换入。
    func restore(_ item: Backup.Item) async {
        guard !working else { return }
        working = true
        defer { working = false }
        let backup = backup
        do {
            let present = settings.export(usage: usage.settings)
            let data = try await Task.detached {
                let data = try backup.prepareRestore(item, .init())
                try backup.keepSettings(present)
                return data
            }.value
            if let data, settings.load(data, usage: usage) == nil {
                backup.cancelRestore()
                throw BackupError(message: L("备份中的设置无法读取"))
            }
            relaunch()
        } catch {
            report(L("恢复失败：\(error.localizedDescription)"), failed: true)
        }
    }

    func revealFolder() {
        try? FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
        NSWorkspace.shared.open(URL(fileURLWithPath: folder))
    }

    private func report(_ text: String, failed: Bool) {
        message = text
        self.failed = failed
    }

    /// 备份的结果；失败的原因在重新启动后仍然显示。
    private func record(_ text: String, failed: Bool) {
        report(text, failed: failed)
        UserDefaults.standard.set(failed ? text : nil, forKey: Self.errorKey)
    }

    func isLocal(_ item: Backup.Item) -> Bool { backup.isLocal(item) }

    private func relaunch() {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.arguments = ["-c", "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open -g \"$2\"", "sh", String(getpid()), Bundle.main.bundlePath]
        try? process.run()
        NSApplication.shared.terminate(nil)
    }
}
