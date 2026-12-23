import AppKit

/// 检查更新，并在不打扰人时安装。
@MainActor
final class UpdateModel: ObservableObject {
    enum Phase: Equatable { case idle, checking, downloading(Double), installing }

    enum Notice: Equatable {
        /// manual：不能在此安装，须从下载页取得
        case available(String, manual: Bool)
        case updated(String)
    }

    /// 应用此刻的情形
    struct Surroundings {
        /// 开着面板、窗口或弹窗
        var occupied = false
        /// 已暂停的进程数。退出时会恢复它们运行
        var paused = 0
        /// 正在备份、恢复、导入或重建用量，不可中断
        var working = false
    }

    /// 存于数据文件夹，跨越重新启动。
    struct Record: Codable, Equatable {
        struct Failure: Codable, Equatable { var version: String, count: Int, last: Date, reason: UpdateProblem }
        /// 已换入而尚未确认能够运行的版本；folder 中是原来的版本
        struct Pending: Codable, Equatable { var from: String, to: String, folder: String }
        var checked: Date?
        var failure: Failure?
        var pending: Pending?
        /// 已提醒过的版本
        var announced: String?
        /// 更新完成、尚未通知的版本
        var updated: String?
        /// 现有版本与可用版本的更新内容
        var notes: [String: [String: [String]]] = [:]

        init(checked: Date? = nil, notes: [String: [String: [String]]] = [:]) { (self.checked, self.notes) = (checked, notes) }

        /// 逐项读取：换回原来的版本后，读到的是较新的版本写下的，其中一项无法识别时，其余的仍须处理。
        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            func read<T: Decodable>(_ key: CodingKeys) -> T? { (try? c.decodeIfPresent(T.self, forKey: key)) ?? nil }
            (checked, failure, pending) = (read(.checked), read(.failure), read(.pending))
            (announced, updated, notes) = (read(.announced), read(.updated), read(.notes) ?? [:])
        }
    }

    @Published private(set) var phase = Phase.idle
    @Published private(set) var available: Release?
    @Published private(set) var problem: UpdateProblem?
    @Published private(set) var obstacle: UpdateInstaller.Obstacle?
    @Published private(set) var record: Record { didSet { if record != oldValue { saved = save() } } }
    private var saved = true
    /// 手动更新会恢复已暂停的进程，须先确认
    @Published var confirming = false

    let current: String
    private let settings: SettingsStore
    private let installer: UpdateInstaller
    private let source: UpdateSource
    private let key: String
    private let path: String?
    /// 以下各项由应用设定，测试时替换
    var surroundings: () -> Surroundings = { Surroundings() }
    /// 发出通知；此刻不宜通知的返回假，稍后再试
    var notify: (Notice) -> Bool = { _ in false }
    var quit: () -> Void = { NSApplication.shared.terminate(nil) }
    var now: () -> Date = Date.init

    private var due = Date.distantFuture
    /// 因网络等原因未能安装的，在此之后再试
    private var holdOff = Date.distantPast
    private var prepared: (sha256: String, folder: String, app: String)? { didSet { if let old = oldValue?.folder, old != prepared?.folder { installer.discard(old) } } }
    private var loop: Task<Void, Never>?

    static let interval: TimeInterval = 6 * 3600, firstDelay: TimeInterval = 120, retryDelay: TimeInterval = 1800
    /// 同一版本第一、二次安装失败后各等待多久；第三次失败后不再自动安装
    static let failureDelays: [TimeInterval] = [3600, 12 * 3600]

    init(settings: SettingsStore, current: String, installer: UpdateInstaller, source: UpdateSource = UpdateSource(), key: String = UpdateFeed.key, path: String?) {
        (self.settings, self.current, self.installer, self.source, self.key, self.path) = (settings, current, installer, source, key, path)
        record = path.flatMap { FileManager.default.contents(atPath: $0) }.flatMap { try? JSONDecoder().decode(Record.self, from: $0) } ?? Record()
    }

    /// 截图与测试：固定内容，不联网，也不安装。
    init(settings: SettingsStore, current: String, available: Release? = nil) {
        (self.settings, self.current, self.available, path, key) = (settings, current, available, nil, "")
        installer = UpdateInstaller(app: "")
        source = UpdateSource(feed: { throw UpdateProblem.network }, package: { _, _, _ in throw UpdateProblem.network })
        record = Record(checked: Date(), notes: available.map { [$0.version: $0.notes] } ?? [:])
    }

    // MARK: 状态

    private var mode: AppSettings.UpdateMode { settings.value.updates.mode }
    private func failures(_ release: Release) -> Int { record.failure?.version == release.version ? record.failure!.count : 0 }
    /// 多次失败或本机不能安装的，只提醒
    var givesUp: Bool { obstacle != nil || (available.map(failures) ?? 0) > Self.failureDelays.count }
    /// 会在适当的时候自行安装
    var installsItself: Bool { mode == .install && available != nil && !givesUp }
    /// 可用版本的更新内容；没有时为现有版本的
    var notes: [String] {
        guard let all = record.notes[available?.version ?? current] else { return [] }
        return all[Language.current.rawValue] ?? all[Language.chinese.rawValue] ?? []
    }

    private func save() -> Bool {
        guard let path, let data = try? JSONEncoder().encode(record) else { return false }
        try? FileManager.default.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        return (try? data.write(to: URL(fileURLWithPath: path), options: .atomic)) != nil
    }

    // MARK: 定时

    func start(settling: Duration = .seconds(3)) {
        resume()
        due = now().addingTimeInterval(Self.firstDelay)
        // 刚启动即退出的，同样说明新版本能够运行
        NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { [weak self] _ in MainActor.assumeIsolated { self?.confirm() } }
        loop = Task { [weak self] in
            try? await Task.sleep(for: settling)
            self?.confirm()
            // 休眠的时间也计入，唤醒后随即补上
            while !Task.isCancelled {
                guard let self else { return }
                await self.tick()
                try? await Task.sleep(for: .seconds(60), tolerance: .seconds(10))
            }
        }
    }

    /// 启动时处理上次的更新：已换成新版本的待确认，被换回的记为失败。
    func resume() {
        obstacle = installer.obstacle
        if let pending = record.pending {
            if pending.to == current { record.updated = current } else {
                record.pending = nil
                fail(pending.to, .launch)
            }
        }
        // 新版本启动后才失败的，已记下更新完成
        if record.updated != current { record.updated = nil }
        // 尚未确认时，其中有原来的版本
        if record.pending == nil { installer.sweep() }
        if let failure = record.failure {
            if let new = AppVersion(failure.version), let old = AppVersion(current), new > old { problem = failure.reason } else { record.failure = nil }
        }
    }

    /// 新版本已正常运行：留下标记，原来的版本随即由重新启动它的脚本删除，或在下次启动时删除。
    func confirm() {
        guard let pending = record.pending, pending.to == current else { return }
        FileManager.default.createFile(atPath: "\(pending.folder)/\(UpdateInstaller.marker)", contents: nil)
        record.pending = nil
    }

    /// 每分钟一次。
    func tick() async {
        if let version = record.updated, record.pending == nil, notify(.updated(version)) { record.updated = nil }
        guard mode != .off, phase == .idle else { return }
        if now() >= due { await check(quietly: true) }
        guard let release = available, phase == .idle else { return }
        if installsItself {
            let retry = failures(release) == 0 ? .distantPast : record.failure!.last.addingTimeInterval(Self.failureDelays[failures(release) - 1])
            if now() >= max(retry, holdOff), isQuiet { await install(release, asked: false) }
        } else if record.announced != release.version, notify(.available(release.version, manual: givesUp)) {
            record.announced = release.version
        }
    }

    private var isQuiet: Bool {
        let around = surroundings()
        return !around.occupied && around.paused == 0 && !around.working
    }

    // MARK: 检查

    /// quietly 为定时检查：失败时不作声，稍后再试。
    func check(quietly: Bool = false) async {
        guard phase == .idle else { return }
        phase = .checking
        defer { phase = .idle }
        if !quietly { problem = nil }
        obstacle = installer.obstacle
        do {
            let release = try UpdateFeed.read(await source.feed(), key: key)
            available = release.suits(current) ? release : nil
            record.checked = now()
            record.notes = record.notes.filter { $0.key == current }
            if available != nil || release.version == current { record.notes[release.version] = release.notes }
            if !quietly, failures(release) > 0 { problem = record.failure?.reason }
            due = now().addingTimeInterval(Self.interval)
        } catch {
            if !quietly { problem = .of(error) }
            due = now().addingTimeInterval(Self.retryDelay)
        }
    }

    // MARK: 安装

    /// 点按“立即更新”。有已暂停的进程时，先请用户确认。
    func update(resuming: Bool = false) async {
        guard let available else { return }
        if !resuming, surroundings().paused > 0 { confirming = true } else { await install(available, asked: true, resuming: resuming) }
    }

    /// asked 为用户要求的，不等候窗口关闭；resuming 为已同意恢复暂停的进程。
    private func install(_ release: Release, asked: Bool, resuming: Bool = false) async {
        guard phase == .idle, obstacle == nil else { return }
        problem = nil
        do {
            if asked, surroundings().working { throw UpdateProblem.busy }
            let fresh = try await prepare(release), installer = installer
            phase = .installing
            let folder = try await Task.detached { try installer.stage(fresh) }.value
            // 下载期间情形可能已经改变。自此至退出不再让出，其间不会再变
            let around = surroundings()
            if asked ? around.working || around.paused > 0 && !resuming : !isQuiet {
                installer.discard(folder)
                if asked, around.working { throw UpdateProblem.busy }
                if asked { confirming = true }
                phase = .idle
                return
            }
            do { try installer.swap(folder) } catch { installer.discard(folder); throw error }
            record.pending = .init(from: current, to: release.version, folder: folder)
            do {
                // 新版本须凭此记录确认自己能够运行，没有存下的不可继续
                guard saved else { throw UpdateProblem.disk }
                try installer.relaunch(folder)
            } catch {
                record.pending = nil
                try installer.swap(folder)
                installer.discard(folder)
                throw error
            }
            quit()
        } catch {
            let reason = UpdateProblem.of(error)
            phase = .idle
            if asked || !reason.isPassing { problem = reason }
            if reason.isPassing { holdOff = now().addingTimeInterval(Self.retryDelay) } else {
                prepared = nil
                fail(release.version, reason)
            }
        }
    }

    /// 下载并核对。等候期间保留，届时不必重新下载。
    private func prepare(_ release: Release) async throws -> String {
        if let prepared, prepared.sha256 == release.sha256, FileManager.default.fileExists(atPath: prepared.app) { return prepared.app }
        phase = .downloading(0)
        let installer = installer, folder = try installer.makeFolder(), archive = folder + "/package.zip", content = folder + "/content"
        do {
            try await source.package(release, archive) { [weak self] part in Task { @MainActor in if case .downloading = self?.phase { self?.phase = .downloading(part) } } }
            phase = .installing
            let app = try await Task.detached {
                do { try FileManager.default.createDirectory(atPath: content, withIntermediateDirectories: false) } catch { throw UpdateProblem.disk }
                defer { installer.discard(archive) }
                return try installer.unpack(archive, in: content, version: release.version)
            }.value
            prepared = (release.sha256, folder, app)
            return app
        } catch {
            installer.discard(folder)
            throw error
        }
    }

    private func fail(_ version: String, _ reason: UpdateProblem) {
        record.failure = .init(version: version, count: (record.failure?.version == version ? record.failure!.count : 0) + 1, last: now(), reason: reason)
    }
}
