import AppKit
import Combine

/// 检查更新，并在不打扰人时安装。
@MainActor
final class UpdateModel: ObservableObject {
    enum Phase: Equatable { case idle, checking, downloading(Double), installing }

    enum Notice: Equatable {
        /// manual：不能在此安装，须从下载页取得
        case available(String, manual: Bool)
        case updated(String)
        /// 用户要求的更新没有进行，而设置页已不在眼前
        case stopped(String, UpdateProblem)
    }

    /// 应用此刻的情形
    struct Surroundings: Equatable {
        /// 开着面板、窗口或弹窗
        var occupied = false
        /// 开着附于窗口的弹窗或模态窗口：系统此时不予退出
        var blocked = false
        /// 已暂停的进程数。退出时会恢复它们运行
        var paused = 0
        /// 正在备份、恢复、导入或重建用量，不可中断
        var working = false
        /// 设置的“通用”页正在眼前
        var showing = false

        var isQuiet: Bool { !occupied && !blocked && paused == 0 && !working }
    }

    /// 存于数据文件夹，跨越重新启动。
    struct Record: Codable, Equatable {
        struct Failure: Codable, Equatable { var version: String, count: Int, last: Date, reason: UpdateProblem }
        /// 已换入而尚未确认能够运行的版本；folder 中是原来的版本。重新启动应用的脚本据此判断新版本是否就绪（见 UpdateInstaller.script）
        struct Pending: Codable, Equatable { var from: String, to: String, folder: String }
        struct Announcement: Codable, Equatable { var version: String, manual: Bool }
        var checked: Date?
        /// 最近取得的清单原文，重新启动后重新核对再用
        var feed: Data?
        var failure: Failure?
        var pending: Pending?
        /// 已提醒过的版本，及当时是否须从下载页取得
        var announced: Announcement?
        /// 安装包的 SHA-256。解开后才知道不能在本机的系统上运行的，当作没有更新
        var unfit: String?
        /// 启动不久、尚未站稳
        var starting = false
        /// 更新完成、尚未通知的版本
        var updated: String?
        /// 现有版本与可用版本的更新内容
        var notes: [String: [String: [String]]] = [:]

        init(checked: Date? = nil, notes: [String: [String: [String]]] = [:]) { (self.checked, self.notes) = (checked, notes) }

        /// 逐项读取：换回原来的版本后，读到的是较新的版本写下的，其中一项无法识别时，其余的仍须处理。
        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            func read<T: Decodable>(_ key: CodingKeys) -> T? { (try? c.decodeIfPresent(T.self, forKey: key)) ?? nil }
            (checked, feed, failure, pending) = (read(.checked), read(.feed), read(.failure), read(.pending))
            (announced, unfit, starting) = (read(.announced), read(.unfit), read(.starting) ?? false)
            (updated, notes) = (read(.updated), read(.notes) ?? [:])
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
    /// 手动更新时至多等候弹窗关闭多久（以半秒计），以及要求退出之后多久仍在运行即视为没有退出
    var patience = (sheet: 120, quit: Duration.seconds(2))

    private var due = Date.distantFuture
    /// 因网络等原因未能安装的，在此之后再试
    private var holdOff = Date.distantPast
    private var launched = Date.distantPast
    /// 本次运行中最近一次检查是否成功。没有的，先检查再安装或提醒：先前得知的版本可能已经撤下
    private var reached = false
    private var settled = false
    private var prepared: (sha256: String, folder: String, app: String)? { didSet { if let old = oldValue?.folder, old != prepared?.folder { installer.discard(old) } } }
    private var loop: Task<Void, Never>?

    static let interval: TimeInterval = 6 * 3600, firstDelay: TimeInterval = 120, retryDelay: TimeInterval = 1800
    /// 同一版本第一、二次安装失败后各等待多久；第三次失败后不再自动安装
    static let failureDelays: [TimeInterval] = [3600, 12 * 3600]
    /// 启动多久之后确认新版本能够运行。首次扫描与读取用量多在此前进行，其间出错退出的仍可换回
    static let settling = Duration.seconds(90)
    /// 启动后运行不到这么久即意外结束的，下次启动后随即检查更新
    static let steady: TimeInterval = 300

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
    /// 先前未能安装的原因，只在仍与可用版本有关时显示
    private var standing: UpdateProblem? { (available.map(failures) ?? 0) > 0 ? record.failure?.reason : nil }
    /// 多次失败或本机不能安装的，只提醒
    var givesUp: Bool { obstacle != nil || (available.map(failures) ?? 0) > Self.failureDelays.count }
    /// 可作为更新提供
    private func fits(_ release: Release) -> Bool { release.suits(current) && release.sha256 != record.unfit }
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

    func start(first: Duration = .seconds(5), settling: Duration = UpdateModel.settling) {
        resume()
        launched = now()
        // 上次启动不久即意外结束的，等不到两分钟：修正它的版本可能已经发布
        due = record.starting ? launched : launched.addingTimeInterval(Self.firstDelay)
        record.starting = true
        NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { [weak self] _ in MainActor.assumeIsolated { self?.leave() } }
        Task { [weak self] in
            try? await Task.sleep(for: settling)
            self?.settled = true
            self?.confirm()
            self?.reportUpdated()
        }
        loop = Task { [weak self] in
            try? await Task.sleep(for: first)
            // 休眠的时间也计入，唤醒后随即补上
            while !Task.isCancelled {
                guard let self else { return }
                await self.tick()
                try? await Task.sleep(for: .seconds(60), tolerance: .seconds(10))
            }
        }
    }

    /// 启动时处理上次的更新：已换成新版本的待确认，被换回的记为失败。
    /// 新版本在确认之前仍可能被换回，因此不清除原来的版本所需的内容：清单、失败的次数与存放它的文件夹。
    func resume() {
        obstacle = installer.obstacle
        let restored = record.pending.map { $0.to != current } ?? false
        if let pending = record.pending {
            if !restored { record.updated = current } else {
                record.pending = nil
                fail(pending.to, .launch)
            }
        }
        // 新版本启动后才失败的，已记下更新完成
        if record.updated != current { record.updated = nil }
        if record.pending == nil {
            installer.sweep()
            if let failure = record.failure, !AppVersion.isHigher(failure.version, than: current) { record.failure = nil }
        }
        available = record.feed.flatMap { try? UpdateFeed.read($0, key: key) }.flatMap { fits($0) ? $0 : nil }
        // 刚被换回的，即使没有可用的清单也须说明
        problem = restored ? record.failure?.reason : standing
    }

    /// 新版本已正常运行：清除 pending 并删除原来的版本，脚本看到其中任一项，即视为就绪而结束。
    /// 记录没有写下（例如磁盘已满），也不能删除的，留待下次。
    func confirm() {
        guard let pending = record.pending, pending.to == current else { return }
        record.pending = nil
        if !installer.retire(pending.folder), !saved { record.pending = pending }
    }

    /// 正常退出。刚启动即退出的，同样说明新版本能够运行
    func leave() {
        confirm()
        record.starting = false
        prepared = nil
    }

    /// 时钟曾被调快的，存下的时刻可能在很久之后，因此超出应有的间隔时同样视为已到。
    private func isPast(_ moment: Date, within delay: TimeInterval) -> Bool {
        let left = moment.timeIntervalSince(now())
        return left <= 0 || left > delay
    }

    private func reportUpdated() {
        if let version = record.updated, record.pending == nil, notify(.updated(version)) { record.updated = nil }
    }

    /// 每分钟一次。
    func tick() async {
        if settled { confirm() }
        if record.starting, now().timeIntervalSince(launched) > Self.steady { record.starting = false }
        reportUpdated()
        guard mode != .off, phase == .idle else { return }
        if isPast(due, within: Self.interval) { await check(quietly: true) }
        // 检查期间可能已改为不检查
        guard mode != .off, phase == .idle, reached, let release = available else { return }
        if installsItself {
            let count = failures(release), delay = count == 0 ? 0 : Self.failureDelays[count - 1]
            if count > 0, !isPast(record.failure!.last.addingTimeInterval(delay), within: delay) { return }
            if isPast(holdOff, within: Self.retryDelay), surroundings().isQuiet { await install(release, asked: false) }
        } else if record.announced?.version != release.version || givesUp && record.announced?.manual == false, notify(.available(release.version, manual: givesUp)) {
            // 先前只说在设置中更新的，不再自动安装时另提醒一次
            record.announced = .init(version: release.version, manual: givesUp)
        }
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
            let data = try await source.feed(), release = try UpdateFeed.read(data, key: key)
            available = fits(release) ? release : nil
            (record.feed, record.checked, reached) = (data, now(), true)
            record.notes = record.notes.filter { $0.key == current }
            if available != nil || release.version == current { record.notes[release.version] = release.notes }
            problem = standing
            due = now().addingTimeInterval(Self.interval)
        } catch {
            if !quietly { problem = .of(error) }
            reached = false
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
            let fresh = try await prepare(release, asked: asked), installer = installer
            phase = .installing
            let folder = try await Task.detached { try installer.stage(fresh) }.value
            // 稍候弹窗关闭：确认更新用的弹窗也可能尚未收起
            for _ in 0..<patience.sheet where asked && surroundings().blocked { try? await Task.sleep(for: .milliseconds(500)) }
            // 下载期间情形可能已经改变。自此至退出不再让出，其间不会再变
            let around = surroundings()
            guard asked ? !around.working && !around.blocked && (around.paused == 0 || resuming) : around.isQuiet && installsItself && available == release else {
                installer.discard(folder)
                if asked { throw around.working ? UpdateProblem.busy : around.blocked ? .blocked : .paused }
                phase = .idle
                return
            }
            try await replace(release, folder)
        } catch {
            var reason = UpdateProblem.of(error)
            // 改为其他方式而取消了下载
            let dropped = !asked && mode != .install && (reason == .network || reason == .interrupted)
            // 仍能取得清单的并非断网，而是安装包取不到
            if !dropped, reason == .network, (try? await source.feed()) != nil { reason = .unavailable }
            phase = .idle
            if dropped { return }
            if reason == .system { return dismiss(release, asked: asked) }
            if asked || !reason.isPassing { problem = reason }
            if reason.isPassing {
                holdOff = now().addingTimeInterval(Self.retryDelay)
                // 断网的，先检查，能够连接再下载
                if reason == .network { (reached, due) = (false, min(due, holdOff)) }
            } else {
                prepared = nil
                fail(release.version, reason)
            }
            guard asked else { return }
            if !surroundings().showing { _ = notify(.stopped(release.version, reason)) } else if reason == .paused { (problem, confirming) = (nil, true) }
        }
    }

    /// 换入并退出。成功时不会返回。
    private func replace(_ release: Release, _ folder: String) async throws {
        let helper: Process
        do {
            // 上次的更新尚未确认的，先确认：此后只记得这一次的
            confirm()
            guard record.pending == nil else { throw UpdateProblem.disk }
            try installer.swap(folder)
        } catch { installer.discard(folder); throw error }
        record.pending = .init(from: current, to: release.version, folder: folder)
        do {
            // 新版本须凭此记录确认自己能够运行，没有存下的不可继续
            guard saved, let path else { throw UpdateProblem.disk }
            helper = try installer.relaunch(folder, record: path)
        } catch {
            record.pending = nil
            try installer.swap(folder)
            installer.discard(folder)
            throw error
        }
        quit()
        // 仍在运行，说明系统没有予以退出，例如恰好出现了弹窗：换回原来的版本。换不回的，由脚本在退出后打开新版本
        try? await Task.sleep(for: patience.quit)
        guard installer.isWaiting else { return }
        try installer.swap(folder)
        helper.terminate()
        record.pending = nil
        installer.discard(folder)
        throw UpdateProblem.blocked
    }

    /// 不能在本机的系统上运行的，当作没有更新。
    private func dismiss(_ release: Release, asked: Bool) {
        (record.unfit, available, prepared) = (release.sha256, nil, nil)
        if asked { problem = .system }
    }

    /// 下载并核对。等候期间保留，届时不必重新下载。
    private func prepare(_ release: Release, asked: Bool) async throws -> String {
        if let prepared, prepared.sha256 == release.sha256, FileManager.default.fileExists(atPath: prepared.app) { return prepared.app }
        phase = .downloading(0)
        let installer = installer, source = source, folder = try installer.makeFolder(), archive = folder + "/package.zip", content = folder + "/content"
        do {
            let transfer = Task { try await source.package(release, archive) { [weak self] part in Task { @MainActor in if case .downloading = self?.phase { self?.phase = .downloading(part) } } } }
            // 自动安装改为其他方式的，随即停止
            let change = asked ? nil : settings.$value.first { $0.updates.mode != .install }.sink { _ in transfer.cancel() }
            defer { change?.cancel() }
            try await transfer.value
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
