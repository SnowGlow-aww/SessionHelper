import CryptoKit
import Foundation

/// 更新未能进行的原因。随记录存盘，因此以名称区分，文字在显示时才取。
enum UpdateProblem: String, Error, Codable, CaseIterable {
    case network, feed, proof, address, unavailable, interrupted, size, digest, disk
    case contents, links, identifier, version, signature, team, system
    case replace, launch, busy, blocked, paused

    var text: String {
        switch self {
        case .network: return L("无法连接更新服务器")
        case .feed: return L("更新信息无法识别")
        case .proof: return L("更新信息未通过核对")
        case .address: return L("更新的地址不受信任")
        case .unavailable: return L("无法下载安装包")
        case .interrupted: return L("下载中断")
        case .size, .digest: return L("下载的文件与更新信息不符")
        case .disk: return L("无法写入磁盘")
        case .contents, .links, .identifier, .version: return L("安装包的内容不正确")
        case .signature, .team: return L("安装包的签名不正确")
        case .system: return L("此版本不适用于本机的系统")
        case .replace: return L("系统不允许替换应用，可在“系统设置 › 隐私与安全性 › App 管理”中允许")
        case .launch: return L("新版本未能启动，已恢复原来的版本")
        case .busy: return L("正在备份或处理数据，请稍后再试")
        case .blocked: return L("有打开的对话框，请关闭后再试")
        case .paused: return L("现有已暂停的进程，请再次点按“立即更新”")
        }
    }

    /// 与安装包本身无关，稍后即可再试，不计入次数。下载中断的须计入：否则网络每次都在途中断开时，会不停地从头下载
    var isPassing: Bool { [.network, .busy, .blocked, .paused].contains(self) }

    static func of(_ error: Error) -> UpdateProblem { error as? UpdateProblem ?? (error is URLError || error is CancellationError ? .network : .disk) }
}

/// 按数字逐段比较的版本号，含有其他字符的不接受。
struct AppVersion: Comparable {
    private let parts: [Int]

    init?(_ text: String) {
        let fields = text.split(separator: ".", omittingEmptySubsequences: false)
        guard fields.count <= 4, fields.allSatisfy({ (1...9).contains($0.utf8.count) && $0.utf8.allSatisfy((48...57).contains) }) else { return nil }
        parts = fields.compactMap { Int($0) } + Array(repeating: 0, count: 4 - fields.count)
    }

    static func < (a: AppVersion, b: AppVersion) -> Bool { a.parts.lexicographicallyPrecedes(b.parts) }
    static func isHigher(_ a: String, than b: String) -> Bool { AppVersion(a).flatMap { a in AppVersion(b).map { a > $0 } } ?? false }

    static var system: AppVersion? {
        let v = ProcessInfo.processInfo.operatingSystemVersion
        return AppVersion("\(v.majorVersion).\(v.minorVersion).\(v.patchVersion)")
    }
}

/// 清单所列的版本，已核对过签名。
struct Release: Equatable {
    var version: String
    var url: URL
    /// 备用的下载处，见 UpdateTransfer.package
    var mirror: URL?
    var sha256: String
    var size: Int
    /// 可用的最低系统版本与架构；没有写明的不限
    var minimum: String?
    var arch: [String]?
    /// 更新内容，键为语言
    var notes: [String: [String]] = [:]

    static let machine: String = {
        #if arch(arm64)
        return "arm64"
        #else
        return "x86_64"
        #endif
    }()

    /// 高于现有的版本，且能在本机运行
    func suits(_ current: String, system: AppVersion? = .system, machine: String = Release.machine) -> Bool {
        guard AppVersion.isHigher(version, than: current), arch?.contains(machine) ?? true else { return false }
        guard let minimum else { return true }
        guard let minimum = AppVersion(minimum), let system else { return false }
        return system >= minimum
    }
}

/// 更新的清单与来源。
enum UpdateFeed {
    static let address = URL(string: "https://sakimizuki.accr.cc/web/updates/mac.json")!
    static let page = URL(string: "https://sakimizuki.accr.cc/web/index.html")!
    /// 核对清单所用的公钥（Ed25519）
    static let key = "5IHlcwAKYF67wdCARlWwRIaPZ3jFJ+oJ2SCyCMV9ryU="
    static let maximumFeed = 256 << 10, maximumPackage = 300 << 20

    /// 只向更新服务器取数，跳转之后亦然
    static func trusts(_ url: URL?) -> Bool { host(url) == address.host }

    /// 备用处只有 GitHub 上本项目发布的文件
    static func mirrors(_ url: URL?) -> Bool { host(url) == "github.com" && url?.path.hasPrefix("/SnowGlow-aww/SessionHelper/releases/download/") == true && url?.path.contains("/../") == false }

    /// GitHub 会转到它存放文件的主机
    static func stores(_ url: URL?) -> Bool { mirrors(url) || host(url)?.hasSuffix(".githubusercontent.com") == true }

    /// 主机名；不是 HTTPS，或写有端口、用户名的为 nil
    private static func host(_ url: URL?) -> String? {
        guard let parts = url.flatMap({ URLComponents(url: $0, resolvingAgainstBaseURL: true) }), parts.scheme?.lowercased() == "https", [nil, 443].contains(parts.port), parts.user == nil, parts.password == nil else { return nil }
        return parts.host?.lowercased()
    }

    /// 签名所涵盖的内容：把版本与文件绑在一起，旧的安装包不能冒充新版本
    static func statement(version: String, sha256: String, size: Int, target: String = "mac") -> Data {
        Data("sessionshelper-update\n\(target)\n\(version)\n\(sha256)\n\(size)\n".utf8)
    }

    private struct File: Decodable {
        var version, url, sha256, proof: String
        var size: Int
        var mirror: String?, minimum: String?, arch: [String]?, notes: [String: [String]]?
    }

    /// 不存在的地址会转到网页，因此内容不是清单时只报告问题。
    static func read(_ data: Data, key: String = UpdateFeed.key) throws -> Release {
        guard data.count <= maximumFeed, let file = try? JSONDecoder().decode(File.self, from: data), AppVersion(file.version) != nil,
              file.sha256.utf8.count == 64, file.sha256.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else { throw UpdateProblem.feed }
        guard let raw = Data(base64Encoded: key), let signer = try? Curve25519.Signing.PublicKey(rawRepresentation: raw), let proof = Data(base64Encoded: file.proof),
              signer.isValidSignature(proof, for: statement(version: file.version, sha256: file.sha256, size: file.size)) else { throw UpdateProblem.proof }
        guard (1...maximumPackage).contains(file.size) else { throw UpdateProblem.size }
        guard let url = URL(string: file.url), trusts(url) else { throw UpdateProblem.address }
        // 更新内容不在签名之内，只作文字显示，并限制长短
        let notes = (file.notes ?? [:]).mapValues { $0.prefix(20).map { String($0.prefix(300)) } }
        // 备用处同样不在签名之内。不符合的不用，不影响更新
        let mirror = file.mirror.flatMap(URL.init).flatMap { mirrors($0) ? $0 : nil }
        return Release(version: file.version, url: url, mirror: mirror, sha256: file.sha256, size: file.size, minimum: file.minimum, arch: file.arch, notes: notes)
    }
}

/// 取得清单与安装包。测试时替换
struct UpdateSource: Sendable {
    var feed: @Sendable () async throws -> Data = { try await UpdateTransfer.feed() }
    /// 存入给定的路径，并核对大小与 SHA-256；其间报告进度（0 至 1）
    var package: @Sendable (Release, String, @escaping @Sendable (Double) -> Void) async throws -> Void = { try await UpdateTransfer.package($0, to: $1, progress: $2) }
}

/// 一次取数：不保存 Cookie 与缓存，只接受来自更新服务器或备用处的内容，边收边限制大小。
final class UpdateTransfer: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let limit: Int
    private let trusts: (URL?) -> Bool
    private let receive: (Data) throws -> Void
    private var total = 0
    private var problem: Error?
    private var finish: CheckedContinuation<Int, Error>?
    private var ended: Result<Int, Error>?

    private init(limit: Int, trusts: @escaping (URL?) -> Bool, receive: @escaping (Data) throws -> Void) { (self.limit, self.trusts, self.receive) = (limit, trusts, receive) }

    /// handlers 供测试以假的服务器代替网络
    static func feed(_ url: URL = UpdateFeed.address, handlers: [AnyClass]? = nil) async throws -> Data {
        var data = Data()
        do { _ = try await run(url, limit: UpdateFeed.maximumFeed, within: 60, trusts: UpdateFeed.trusts, handlers) { data.append($0) } } catch UpdateProblem.size { throw UpdateProblem.feed } catch UpdateProblem.unavailable { throw UpdateProblem.network }
        return data
    }

    /// 何时同时从备用处下载：first 秒之后，照已有的速度还需 most 秒以上
    struct Patience: Sendable { var first = 10.0, every = 1.0, most = 60.0 }

    /// 先从更新服务器下载；过慢或失败时同时从备用处下载同一文件，先下载完并通过核对的为准。两处都失败时，报告前者的原因。
    static func package(_ release: Release, to path: String, handlers: [AnyClass]? = nil, patience: Patience = Patience(), progress: @escaping @Sendable (Double) -> Void = { _ in }) async throws {
        enum Outcome { case done(String), failed(Error, main: Bool), slow, enough }
        let meter = Meter(size: release.size, progress: progress), second = path + ".mirror"
        defer { try? FileManager.default.removeItem(atPath: second) }
        let result: Result<String, Error> = await withTaskGroup(of: Outcome.self) { group in
            func start(_ url: URL, _ file: String, main: Bool) {
                group.addTask {
                    do { try await fetch(release, from: url, to: file, trusts: main ? UpdateFeed.trusts : UpdateFeed.stores, handlers) { meter.add($0, main: main) } } catch { return .failed(error, main: main) }
                    return .done(file)
                }
            }
            start(release.url, path, main: true)
            // 尚未启用的备用处；启用后没有
            var mirror = release.mirror, running = 1, reason: Error?
            if mirror != nil {
                group.addTask {
                    var wait = patience.first
                    while (try? await Task.sleep(for: .seconds(wait))) != nil {
                        if meter.isSlow(patience.most) { return .slow }
                        wait = patience.every
                    }
                    return .enough
                }
            }
            defer { group.cancelAll() }
            for await outcome in group {
                switch outcome {
                case .done(let file): return .success(file)
                case .enough: continue
                case .slow: break
                case .failed(let error, let main):
                    running -= 1
                    if main { reason = error }
                    // 磁盘已满或已取消的，换一处也无济于事
                    if Task.isCancelled || error as? UpdateProblem == .disk { return .failure(error) }
                }
                if let url = mirror { (mirror, running) = (nil, running + 1); start(url, second, main: false) }
                if running == 0 { break }
            }
            return .failure(reason ?? UpdateProblem.network)
        }
        if try result.get() == second, rename(second, path) != 0 { throw UpdateProblem.disk }
    }

    /// 两处各自收到的字节数。进度取较多的一处，不会倒退
    private final class Meter: @unchecked Sendable {
        private let size: Int, progress: @Sendable (Double) -> Void, lock = NSLock(), began = ContinuousClock.now
        private var received = [0, 0], shown = 0
        init(size: Int, progress: @escaping @Sendable (Double) -> Void) { (self.size, self.progress) = (size, progress) }

        func add(_ count: Int, main: Bool) {
            lock.withLock {
                received[main ? 0 : 1] += count
                let percent = received.max()! * 100 / size
                if percent > shown { shown = percent; progress(Double(percent) / 100) }
            }
        }

        /// 照更新服务器至今的平均速度，还需 most 秒以上
        func isSlow(_ most: Double) -> Bool {
            let main = Double(lock.withLock { received[0] }), elapsed = (ContinuousClock.now - began) / .seconds(1)
            return main == 0 || (Double(size) - main) / main * elapsed > most
        }
    }

    /// 从一处下载，并核对大小与 SHA-256；count 得到每次收到的字节数
    private static func fetch(_ release: Release, from url: URL, to path: String, trusts: @escaping (URL?) -> Bool, _ handlers: [AnyClass]?, count: @escaping (Int) -> Void) async throws {
        guard FileManager.default.createFile(atPath: path, contents: nil, attributes: [.posixPermissions: 0o600]), let file = FileHandle(forWritingAtPath: path) else { throw UpdateProblem.disk }
        defer { try? file.close() }
        var hash = SHA256(), received = 0, total = 0
        do {
            total = try await run(url, limit: release.size, within: 1800, trusts: trusts, handlers) { data in
                do { try file.write(contentsOf: data) } catch { throw UpdateProblem.disk }
                hash.update(data: data)
                received += data.count
                count(data.count)
            }
        } catch UpdateProblem.network where received > 0 { throw UpdateProblem.interrupted }
        guard total == release.size else { throw UpdateProblem.size }
        guard hash.finalize().map({ String(format: "%02x", $0) }).joined() == release.sha256 else { throw UpdateProblem.digest }
    }

    private static func run(_ url: URL, limit: Int, within seconds: TimeInterval, trusts: @escaping (URL?) -> Bool, _ handlers: [AnyClass]?, receive: @escaping (Data) throws -> Void) async throws -> Int {
        guard trusts(url) else { throw UpdateProblem.address }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 30
        configuration.timeoutIntervalForResource = seconds
        configuration.httpShouldSetCookies = false
        configuration.httpCookieAcceptPolicy = .never
        configuration.urlCache = nil
        configuration.urlCredentialStorage = nil
        // 不写明时，系统会附上版本与用户的语言偏好
        configuration.httpAdditionalHeaders = ["User-Agent": "SessionHelper", "Accept-Language": "*"]
        if let handlers { configuration.protocolClasses = handlers }
        let transfer = UpdateTransfer(limit: limit, trusts: trusts, receive: receive), session = URLSession(configuration: configuration, delegate: transfer, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        let task = session.dataTask(with: URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { finish in
                // 与各项回调同在一个队列中；尚未开始即已取消的，回调可能在此之前到来
                session.delegateQueue.addOperation {
                    if let ended = transfer.ended { finish.resume(with: ended) } else { transfer.finish = finish; task.resume() }
                }
            }
        } onCancel: { task.cancel() }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        let allowed = trusts(request.url)
        if !allowed { problem = UpdateProblem.address }
        completionHandler(allowed ? request : nil)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse, completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        if problem == nil {
            if !trusts(response.url) { problem = UpdateProblem.address }
            else if (response as? HTTPURLResponse)?.statusCode != 200 { problem = UpdateProblem.unavailable }
            else if response.expectedContentLength > Int64(limit) { problem = UpdateProblem.size }
        }
        completionHandler(problem == nil ? .allow : .cancel)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard problem == nil else { return }
        total += data.count
        do {
            guard total <= limit else { throw UpdateProblem.size }
            try receive(data)
        } catch {
            problem = error
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let result = (problem ?? error.map { _ in UpdateProblem.network }).map(Result.failure) ?? .success(total)
        if let finish { finish.resume(with: result) } else { ended = result }
        finish = nil
    }
}
