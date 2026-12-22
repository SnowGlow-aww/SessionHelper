import CryptoKit
import Foundation
import IOKit
import SQLite3

struct BackupError: LocalizedError {
    var message: String
    var errorDescription: String? { message }
}

/// 备份与恢复。备份为一个 zip 文件，默认存放在 iCloud 云盘的 SessionHelper 文件夹，由系统负责上传。
/// 每台 Mac 各用一个子文件夹：多台 Mac 共用同一云盘时，清理旧备份不会涉及其他 Mac 的备份。
///
/// 内容：设置、用量数据库、模型定价、干预记录。均不含对话内容。
struct Backup {
    struct Contents: Equatable {
        var settings = true
        var usage = true
        var history = true
    }

    struct Item: Identifiable, Hashable {
        var path: String
        var date: Date
        var size: UInt64
        /// 尚在云端、未下载到本机
        var remote: Bool
        /// 建立此备份的 Mac；直接位于文件夹中的为 nil，视为本机
        var machine: String?
        var id: String { path }
        var name: String { (path as NSString).lastPathComponent }
    }

    /// 应用的数据目录
    var data: String
    /// 备份的存放位置
    var folder: String
    /// 本机的子文件夹名：名称便于辨认，末尾的编号用于区分。名称可能更改，也可能与其他 Mac 相同。
    var machine: String = Backup.machineName

    static let databaseName = "usage.db"
    static let pricingName = "model-pricing.json"
    static let historyName = "interventions.jsonl"
    static let settingsName = "settings.json"
    static let pendingName = "restore-pending"
    static let restoredName = "restore-unconfirmed"

    static var iCloudDrive: String { NSHomeDirectory() + "/Library/Mobile Documents/com~apple~CloudDocs" }
    static var iCloudAvailable: Bool { FileManager.default.fileExists(atPath: iCloudDrive) }

    static let machineName: String = {
        let name = (Host.current().localizedName ?? ProcessInfo.processInfo.hostName).map { "/:\\".contains($0) || $0.isNewline ? "-" : $0 }
        let text = String(name).trimmingCharacters(in: CharacterSet(charactersIn: " ."))
        return (text.isEmpty ? "Mac" : String(text.prefix(80))) + " " + machineID
    }()

    private static let machineID: String = {
        let service = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("IOPlatformExpertDevice"))
        defer { IOObjectRelease(service) }
        let uuid = IORegistryEntryCreateCFProperty(service, "IOPlatformUUID" as CFString, nil, 0)?.takeRetainedValue() as? String ?? ""
        return SHA256.hash(data: Data(("SessionHelper" + uuid).utf8)).prefix(3).map { String(format: "%02x", $0) }.joined()
    }()

    /// 名称中的时间带有时差：前往其他时区后，先后顺序不会错乱。
    private static let stamp = formatter("yyyy-MM-dd HHmmssZ")
    private static let localStamp = formatter("yyyy-MM-dd HHmmss")

    private static func formatter(_ format: String) -> DateFormatter {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = format
        return f
    }

    /// 建立一份备份，返回其路径。settings 为导出的设置文件内容。
    func create(_ contents: Contents, settings: Data, now: Date = Date()) throws -> String {
        let fm = FileManager.default
        let work = NSTemporaryDirectory() + "SessionHelper-backup-\(UUID().uuidString)"
        let payload = work + "/SessionHelper"
        try fm.createDirectory(atPath: payload, withIntermediateDirectories: true)
        defer { try? fm.removeItem(atPath: work) }
        if contents.settings { try settings.write(to: URL(fileURLWithPath: "\(payload)/\(Self.settingsName)")) }
        if contents.usage {
            if fm.fileExists(atPath: "\(data)/\(Self.databaseName)") { try Self.copyDatabase("\(data)/\(Self.databaseName)", to: "\(payload)/\(Self.databaseName)") }
            if fm.fileExists(atPath: "\(data)/\(Self.pricingName)") { try fm.copyItem(atPath: "\(data)/\(Self.pricingName)", toPath: "\(payload)/\(Self.pricingName)") }
        }
        if contents.history, fm.fileExists(atPath: "\(data)/\(Self.historyName)") { try fm.copyItem(atPath: "\(data)/\(Self.historyName)", toPath: "\(payload)/\(Self.historyName)") }
        guard !Files.names(in: payload).isEmpty else { throw BackupError(message: L("没有可备份的内容")) }

        let folder = "\(folder)/\(machine)"
        try fm.createDirectory(atPath: folder, withIntermediateDirectories: true)
        let archive = "\(work)/backup.zip"
        try Self.ditto(["-c", "-k", "--norsrc", "--noextattr", "--keepParent", payload, archive])
        var target = "\(folder)/SessionHelper \(Self.stamp.string(from: now)).zip"
        var suffix = 2
        while fm.fileExists(atPath: target) {
            target = "\(folder)/SessionHelper \(Self.stamp.string(from: now)) \(suffix).zip"
            suffix += 1
        }
        // 先写入同一文件夹的临时文件再改名，云盘不会上传写到一半的文件。
        let partial = "\(folder)/.\(UUID().uuidString).partial"
        do {
            try fm.copyItem(atPath: archive, toPath: partial)
            try fm.moveItem(atPath: partial, toPath: target)
        } catch {
            try? fm.removeItem(atPath: partial)
            throw error
        }
        return target
    }

    /// 已有的备份，新的在前；包括其他 Mac 的。只识别本应用命名的文件。文件夹存在而无法读取时抛出错误。
    func list() throws -> [Item] {
        guard FileManager.default.fileExists(atPath: folder) else { return [] }
        let names = try FileManager.default.contentsOfDirectory(atPath: folder)
        let machines = names.filter { !$0.hasPrefix(".") && !$0.hasSuffix(".zip") }
        return (items(in: folder, machine: nil) + machines.flatMap { items(in: "\(folder)/\($0)", machine: $0) }).sorted { ($0.date, $0.path) > ($1.date, $1.path) }
    }

    private func items(in folder: String, machine: String?) -> [Item] {
        Files.names(in: folder).compactMap { name -> Item? in
            // 尚未下载的云端文件在本机显示为 .<名称>.icloud
            let remote = name.hasPrefix(".") && name.hasSuffix(".icloud")
            let shown = remote ? String(name.dropFirst().dropLast(".icloud".count)) : name
            guard shown.hasPrefix("SessionHelper "), shown.hasSuffix(".zip") else { return nil }
            let text = shown.dropFirst("SessionHelper ".count).dropLast(".zip".count)
            guard let date = Self.stamp.date(from: String(text.prefix(22))) ?? Self.localStamp.date(from: String(text.prefix(17))) else { return nil }
            return Item(path: "\(folder)/\(name)", date: date, size: FileStamp("\(folder)/\(name)")?.size ?? 0, remote: remote, machine: machine)
        }
    }

    /// 直接位于文件夹中的备份没有标明来源，由较早的版本在本机建立。
    func isLocal(_ item: Item) -> Bool {
        guard let from = item.machine, let id = machine.split(separator: " ").last else { return true }
        return from == machine || from.hasSuffix(" " + id)
    }

    /// 本机的备份只保留最近的若干份，其余删除。keep 为刚建立的备份，无论时间先后都保留。
    func prune(keeping count: Int, keep path: String? = nil) throws {
        var remaining = try list().filter(isLocal)
        if let path, let index = remaining.firstIndex(where: { $0.path == path }) { remaining.insert(remaining.remove(at: index), at: 0) }
        for item in remaining.dropFirst(max(1, count)) { try FileManager.default.removeItem(atPath: item.path) }
    }

    /// 检查并展开备份，待下次启动、数据库尚未打开时换入。返回备份中的设置。
    func prepareRestore(_ item: Item, _ contents: Contents) throws -> Data? {
        let fm = FileManager.default
        if item.remote {
            try? fm.startDownloadingUbiquitousItem(at: URL(fileURLWithPath: item.path))
            throw BackupError(message: L("此备份尚在 iCloud 中，已开始下载，请稍后重试"))
        }
        let work = NSTemporaryDirectory() + "SessionHelper-restore-\(UUID().uuidString)"
        defer { try? fm.removeItem(atPath: work) }
        try fm.createDirectory(atPath: work, withIntermediateDirectories: true)
        try Self.ditto(["-x", "-k", item.path, work])
        let payload = work + "/SessionHelper"
        let database = "\(payload)/\(Self.databaseName)"
        if contents.usage, fm.fileExists(atPath: database) { try Self.verifyDatabase(database, current: "\(data)/\(Self.databaseName)") }

        let pending = "\(data)/\(Self.pendingName)"
        try? fm.removeItem(atPath: pending)
        try fm.createDirectory(atPath: pending, withIntermediateDirectories: true)
        var names: [String] = []
        if contents.usage { names += [Self.databaseName, Self.pricingName] }
        if contents.history { names.append(Self.historyName) }
        for name in names where fm.fileExists(atPath: "\(payload)/\(name)") {
            // 只接受普通文件，不接受链接。
            guard try fm.attributesOfItem(atPath: "\(payload)/\(name)")[.type] as? FileAttributeType == .typeRegular else { continue }
            try fm.copyItem(atPath: "\(payload)/\(name)", toPath: "\(pending)/\(name)")
        }
        return contents.settings ? fm.contents(atPath: "\(payload)/\(Self.settingsName)") : nil
    }

    /// 随待恢复的文件一起放置现有的设置，换入时同样移入“恢复前”文件夹。
    func keepSettings(_ settings: Data) throws { try settings.write(to: URL(fileURLWithPath: "\(data)/\(Self.settingsName)")) }

    /// 放弃尚未换入的恢复。
    func cancelRestore() { for name in [Self.pendingName, Self.settingsName] { try? FileManager.default.removeItem(atPath: "\(data)/\(name)") } }

    /// 恢复的数据库无法打开时，换回恢复前的文件。返回是否已换回。
    func undoRestore() -> Bool {
        let marker = "\(data)/\(Self.restoredName)"
        guard let folder = FileManager.default.contents(atPath: marker).map({ String(decoding: $0, as: UTF8.self) }), folder.hasPrefix("恢复前 ") else { return false } // 不译
        let previous = "\(data)/\(folder)", failed = "\(data)/\(folder)（无法使用的备份）" // 不译
        let fm = FileManager.default
        try? fm.removeItem(atPath: marker)
        guard fm.fileExists(atPath: "\(previous)/\(Self.databaseName)") else { return false }
        try? fm.createDirectory(atPath: failed, withIntermediateDirectories: true)
        for name in [Self.databaseName, Self.databaseName + "-wal", Self.databaseName + "-shm", Self.pricingName] {
            if fm.fileExists(atPath: "\(data)/\(name)") { try? fm.moveItem(atPath: "\(data)/\(name)", toPath: "\(failed)/\(name)") }
            if fm.fileExists(atPath: "\(previous)/\(name)") { try? fm.moveItem(atPath: "\(previous)/\(name)", toPath: "\(data)/\(name)") }
        }
        return true
    }

    /// 恢复的数据库已正常打开。
    func confirmRestore() { try? FileManager.default.removeItem(atPath: "\(data)/\(Self.restoredName)") }

    /// 启动时调用：换入待恢复的文件。原有文件移入“恢复前”文件夹，不删除。
    func finishRestore(now: Date = Date()) {
        let fm = FileManager.default
        let pending = "\(data)/\(Self.pendingName)"
        let names = Files.names(in: pending), settings = "\(data)/\(Self.settingsName)"
        guard !names.isEmpty || fm.fileExists(atPath: settings) else {
            try? fm.removeItem(atPath: pending)
            return
        }
        let label = "恢复前 \(Self.stamp.string(from: now))" // 不译
        let previous = "\(data)/\(label)"
        try? fm.createDirectory(atPath: previous, withIntermediateDirectories: true)
        if fm.fileExists(atPath: settings) { try? fm.moveItem(atPath: settings, toPath: "\(previous)/\(Self.settingsName)") }
        if names.contains(Self.databaseName) { try? Data(label.utf8).write(to: URL(fileURLWithPath: "\(data)/\(Self.restoredName)")) }
        for name in names {
            // 数据库的 -wal 与 -shm 属于旧库，须一并移走。
            for old in name == Self.databaseName ? [name, name + "-wal", name + "-shm"] : [name] where fm.fileExists(atPath: "\(data)/\(old)") {
                try? fm.moveItem(atPath: "\(data)/\(old)", toPath: "\(previous)/\(old)")
            }
            try? fm.moveItem(atPath: "\(pending)/\(name)", toPath: "\(data)/\(name)")
        }
        try? fm.removeItem(atPath: pending)
    }

    // MARK: 工具

    /// 数据库正在使用，不能直接复制文件；由 SQLite 生成一致的副本。
    private static func copyDatabase(_ source: String, to target: String) throws {
        var db: OpaquePointer?
        defer { sqlite3_close(db) }
        guard sqlite3_open_v2(source, &db, SQLITE_OPEN_READONLY, nil) == SQLITE_OK else { throw BackupError(message: L("无法打开用量数据库")) }
        sqlite3_busy_timeout(db, 10_000)
        guard sqlite3_exec(db, "VACUUM INTO '\(target.replacingOccurrences(of: "'", with: "''"))'", nil, nil, nil) == SQLITE_OK else {
            throw BackupError(message: L("无法复制用量数据库：\(String(cString: sqlite3_errmsg(db)))"))
        }
    }

    /// 数据库完好、确为用量数据库，且版本不高于现有的数据库（由更新版本的应用建立的无法打开）。
    private static func verifyDatabase(_ path: String, current: String) throws {
        guard query(path, "PRAGMA quick_check") == "ok" else { throw BackupError(message: L("备份中的数据库已损坏")) }
        guard query(path, "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN ('proxy_request_logs', 'usage_daily_rollups')") == "2" else {
            throw BackupError(message: L("备份中的文件不是用量数据库"))
        }
        if let theirs = query(path, "PRAGMA user_version").flatMap({ Int($0) }), let ours = query(current, "PRAGMA user_version").flatMap({ Int($0) }), ours > 0, theirs > ours {
            throw BackupError(message: L("此备份由更新版本的 Sessions Helper 建立，请先更新本机的应用"))
        }
    }

    private static func query(_ path: String, _ sql: String) -> String? {
        var db: OpaquePointer?, statement: OpaquePointer?
        defer {
            sqlite3_finalize(statement)
            sqlite3_close(db)
        }
        guard sqlite3_open_v2(path, &db, SQLITE_OPEN_READONLY, nil) == SQLITE_OK, sqlite3_prepare_v2(db, sql, -1, &statement, nil) == SQLITE_OK,
              sqlite3_step(statement) == SQLITE_ROW, let text = sqlite3_column_text(statement, 0) else { return nil }
        return String(cString: text)
    }

    private static func ditto(_ arguments: [String]) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        process.arguments = arguments
        let errors = Pipe()
        process.standardError = errors
        try process.run()
        let text = String(decoding: errors.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        guard process.terminationStatus == 0 else { throw BackupError(message: L("压缩或解压失败：\(text.trimmingCharacters(in: .whitespacesAndNewlines))")) }
    }
}
