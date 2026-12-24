import CryptoKit
import Foundation
@testable import SessionHelper

/// 自动更新：清单的核对、取数、安装包的核对，以及换入、确认与换回。不联网，应用均为临时文件夹中的假应用。

private let signer = Curve25519.Signing.PrivateKey(), key = signer.publicKey.rawRepresentation.base64EncodedString()
private let host = "https://sakimizuki.accr.cc/web"

private func proof(_ version: String, _ sha256: String, _ size: Int, target: String = "mac") -> String {
    try! signer.signature(for: Data("sessionshelper-update\n\(target)\n\(version)\n\(sha256)\n\(size)\n".utf8)).base64EncodedString()
}

private func digest(_ data: Data) -> String { SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined() }

/// 清单；changes 覆盖其中的项
private func manifest(_ version: String, _ package: Data = Data("包".utf8), _ changes: [String: Any] = [:]) -> Data {
    let sum = digest(package)
    let file: [String: Any] = ["version": version, "minimum": "15.0", "arch": ["arm64", "x86_64"], "url": "\(host)/files/SessionsHelper-\(version)-mac-arm64.zip", "sha256": sum, "size": package.count,
                               "date": "2026-12-24T00:00:00Z", "notes": ["zh-Hans": ["修正若干问题"], "en": ["Fixes"]], "proof": proof(version, sum, package.count)]
    return try! JSONSerialization.data(withJSONObject: file.merging(changes) { $1 })
}

private func problem(_ body: () throws -> Void) -> UpdateProblem? { do { try body(); return nil } catch { return .of(error) } }
private func problem(_ body: () async throws -> Void) async -> UpdateProblem? { do { try await body(); return nil } catch { return .of(error) } }

/// 代替网络的假服务器：按地址给出答复，没有备好的视为无法连接。
private final class FakeServer: URLProtocol, @unchecked Sendable {
    /// cut：发出内容之后连接中断；hangs：不再作声
    struct Answer { var status = 200, headers: [String: String] = [:], body = Data(), pieces = 1, moved: String?, cut = false, hangs = false, slow = 0.0 }
    nonisolated(unsafe) static var answers: [String: Answer] = [:]
    nonisolated(unsafe) static var asked: [URLRequest] = []
    private var stopped = false

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() { stopped = true }
    override func startLoading() {
        Self.asked.append(request)
        guard let url = request.url, let answer = Self.answers[url.absoluteString] else { client?.urlProtocol(self, didFailWithError: URLError(.cannotConnectToHost)); return }
        let response = HTTPURLResponse(url: url, statusCode: answer.moved == nil ? answer.status : 302, httpVersion: "HTTP/1.1", headerFields: answer.headers)!
        guard let moved = answer.moved else { return reply(response, answer) }
        client?.urlProtocol(self, wasRedirectedTo: URLRequest(url: URL(string: moved)!), redirectResponse: response)
        // 跟随跳转时，此次答复随即停止；不跟随的，仍须给出跳转的答复
        RunLoop.current.add(Timer(timeInterval: 0.2, repeats: false) { [self] _ in if !stopped { reply(response, answer) } }, forMode: .default)
    }
    private func reply(_ response: HTTPURLResponse, _ answer: Answer) {
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        let step = max(1, answer.body.count / answer.pieces)
        // 每隔 slow 秒发出一段
        if answer.slow > 0 {
            var sent = 0
            return RunLoop.current.add(Timer(timeInterval: answer.slow, repeats: true) { [self] timer in
                if stopped { return timer.invalidate() }
                client?.urlProtocol(self, didLoad: answer.body[sent..<min(sent + step, answer.body.count)])
                sent += step
                if sent >= answer.body.count { timer.invalidate(); client?.urlProtocolDidFinishLoading(self) }
            }, forMode: .default)
        }
        for start in stride(from: 0, to: answer.body.count, by: step) where !stopped { client?.urlProtocol(self, didLoad: answer.body[start..<min(start + step, answer.body.count)]) }
        if answer.hangs { return }
        guard answer.cut else { client?.urlProtocolDidFinishLoading(self); return }
        // 紧接着中断的，先前的内容不会送达
        RunLoop.current.add(Timer(timeInterval: 0.2, repeats: false) { [self] _ in if !stopped { client?.urlProtocol(self, didFailWithError: URLError(.networkConnectionLost)) } }, forMode: .default)
    }

    static let source = UpdateSource(feed: { try await UpdateTransfer.feed(handlers: [FakeServer.self]) }, package: { try await UpdateTransfer.package($0, to: $1, handlers: [FakeServer.self], progress: $2) })
}

/// 以应用本身的代码读取清单、取得安装包、解开并核对，不安装。
func checkReleased(_ folder: String?) async -> Never {
    var status: Int32 = 1
    do {
        let feed = if let folder { try Data(contentsOf: URL(fileURLWithPath: folder + "/updates/mac.json")) } else { try await UpdateTransfer.feed() }
        let release = try UpdateFeed.read(feed), installed = "/Applications/Sessions Helper.app"
        // 视为已安装有开发者签名的版本：安装包没有以同一团队签名的，不能通过
        let installer = UpdateInstaller(app: installed, team: { $0 == installed ? UpdateInstaller.publisher : UpdateInstaller.team(of: $0) }), scratch = try installer.makeFolder()
        defer { installer.discard(scratch) }
        var archive = scratch + "/package.zip"
        if let folder {
            archive = folder + "/files/" + release.url.lastPathComponent
            guard let data = FileManager.default.contents(atPath: archive), data.count == release.size, SHA256.hash(data: data).map({ String(format: "%02x", $0) }).joined() == release.sha256 else { throw UpdateProblem.digest }
        } else { try await UpdateTransfer.package(release, to: archive) }
        let app = try installer.unpack(archive, in: installer.makeFolder(in: scratch), version: release.version)
        guard release.suits("1.0.0"), (NSDictionary(contentsOfFile: app + "/Contents/Info.plist")?[UpdateInstaller.published] as? Bool) == true else { throw UpdateProblem.system }
        print("mac \(release.version)：\(release.size) 字节，\(release.notes)")
        status = 0
    } catch { print("未通过：\(error)") }
    exit(status)
}

@MainActor func updateFeedTests() async {
    // 版本号
    let order = ["1.0", "1.0.1", "1.2", "1.10", "2"].map { AppVersion($0)! }
    check(order == order.sorted() && AppVersion("1.1") == AppVersion("1.1.0.0") && ["", "1.", "v1.2", "1.2-beta", "1..2", "-1", "1.2.3.4.5", "１.２", "9999999999"].allSatisfy { AppVersion($0) == nil }, "版本号按数字逐段比较，不接受其他写法")

    // 清单
    func read(_ data: Data) -> Release? { try? UpdateFeed.read(data, key: key) }
    func refusal(_ data: Data, _ signer: String = key) -> UpdateProblem? { problem { _ = try UpdateFeed.read(data, key: signer) } }
    let sum = digest(Data("包".utf8))
    check(read(manifest("1.1.1"))?.suits("1.1.0") == true && read(manifest("1.1.1"))?.notes["en"] == ["Fixes"], "有效的清单")
    check(["1.1.1", "1.2", "2.0.0"].allSatisfy { read(manifest("1.1.1"))?.suits($0) == false } && read(manifest("1.1.1"))?.suits("—") == false, "不高于现有版本的不采用")
    check(["1.2-beta", "v1.2", ""].allSatisfy { refusal(manifest($0)) == .feed }, "版本号无法识别的不采用")
    check(refusal(manifest("1.1.1", changes(["proof": "AAAA"]))) == .proof && refusal(manifest("1.1.1", changes(["proof": "不是"]))) == .proof && refusal(manifest("1.1.1")) == nil && refusal(manifest("1.1.1"), UpdateFeed.key) == .proof, "签名无效，或由其他密钥签发的不采用")
    check(refusal(manifest("1.1.2", changes(["proof": proof("1.1.1", sum, 3)]))) == .proof, "旧版本的签名不能用于新版本")
    check(refusal(manifest("1.1.1", changes(["proof": proof("1.1.1", sum, 3, target: "windows-x86_64")]))) == .proof, "其他系统的签名不能用于本系统")
    check(refusal(manifest("1.1.1", changes(["sha256": digest(Data("别的".utf8))]))) == .proof && refusal(manifest("1.1.1", changes(["size": 4]))) == .proof && refusal(manifest("1.1.1", changes(["sha256": sum.uppercased()]))) == .feed, "文件的摘要与大小均在签名之内")
    let huge = UpdateFeed.maximumPackage + 1
    check(refusal(manifest("1.1.1", changes(["size": huge, "proof": proof("1.1.1", sum, huge)]))) == .size, "安装包超过总上限的不下载")
    let outside = ["http://sakimizuki.accr.cc/a.zip", "https://example.com/a.zip", "https://sakimizuki.accr.cc.example.com/a.zip", "https://sakimizuki.accr.cc@example.com/a.zip", "https://user@sakimizuki.accr.cc/a.zip", "https://sakimizuki.accr.cc:8443/a.zip", "file:///a.zip", "a.zip"]
    check(outside.allSatisfy { refusal(manifest("1.1.1", changes(["url": $0]))) == .address }, "安装包的地址只接受更新服务器的 HTTPS 地址")
    check(["<!DOCTYPE html><html></html>", "[]", "{}", "null", ""].allSatisfy { refusal(Data($0.utf8)) == .feed } && refusal(manifest("1.1.1", changes(["notes": "文字"]))) == .feed, "网页等其他内容不当作清单")
    let release = read(manifest("1.1.1", changes(["minimum": "26.0", "arch": ["arm64"]])))!
    check(release.suits("1.1.0", system: AppVersion("26.0"), machine: "arm64") && !release.suits("1.1.0", system: AppVersion("15.7.2"), machine: "arm64") && !release.suits("1.1.0", system: AppVersion("26.0"), machine: "x86_64"), "系统或架构不符的当作没有更新")
    check(read(manifest("1.1.1", changes(["notes": ["en": Array(repeating: String(repeating: "x", count: 999), count: 99)]])))?.notes["en"].map { [$0.count, $0[0].count] } == [20, 300], "更新内容限制长短")

    // 取数
    let feed = UpdateFeed.address.absoluteString, body = Data((0..<200_000).map { UInt8(truncatingIfNeeded: $0 &* 31) }), package = read(manifest("1.1.1", body))!
    let target = root + "/package.zip"
    func fetch(_ answer: FakeServer.Answer?) async -> UpdateProblem? { FakeServer.answers[feed] = answer; return await problem { _ = try await FakeServer.source.feed() } }
    func download(_ answer: FakeServer.Answer) async -> UpdateProblem? { FakeServer.answers = [package.url.absoluteString: answer]; return await problem { try await FakeServer.source.package(package, target) { _ in } } }
    FakeServer.answers = ["\(host)/index.html": .init(body: Data("<!DOCTYPE html>".utf8)), "\(host)/moved.json": .init(body: manifest("1.1.1")), "https://example.com/mac.json": .init(body: manifest("1.1.1")), "http://sakimizuki.accr.cc/mac.json": .init(body: manifest("1.1.1"))]
    let plain = await fetch(.init(headers: ["Set-Cookie": "a=b"], body: manifest("1.1.1"))), again = await fetch(.init(moved: "\(host)/moved.json")), headers = FakeServer.asked.last?.allHTTPHeaderFields ?? [:]
    check(plain == nil && again == nil && !headers.keys.contains("Cookie") && headers["Accept-Language"] == "*" && headers["User-Agent"] == "SessionHelper", "取得清单，可在同一主机内跳转；不带 Cookie、语言与版本 \([plain, again]) \(headers)")
    let other = await fetch(.init(moved: "https://example.com/mac.json")), insecure = await fetch(.init(moved: "http://sakimizuki.accr.cc/mac.json"))
    check(other == .address && insecure == .address && !FakeServer.asked.contains { $0.url?.host == "example.com" || $0.url?.scheme == "http" }, "不跟随到其他主机或 HTTP 的跳转")
    FakeServer.answers[feed] = .init(moved: "\(host)/index.html")
    let page = await problem { _ = try UpdateFeed.read(await FakeServer.source.feed(), key: key) }
    let missing = await fetch(.init(status: 404)), offline = await fetch(nil), long = await fetch(.init(body: Data(count: UpdateFeed.maximumFeed + 1), pieces: 40))
    check([page, missing, offline, long] == [.feed, .network, .network, .feed], "清单不存在、转到网页、无法连接与过大时只报告问题 \([page, missing, offline, long])")
    let complete = await download(.init(headers: ["Content-Length": "200000"], body: body, pieces: 7))
    check(complete == nil && fm.contents(atPath: target) == body && (try? fm.attributesOfItem(atPath: target)[.posixPermissions] as? Int) == 0o600, "安装包完整存下，只有本人可读写")
    var changed = body; changed[9] ^= 1
    let wrong = await download(.init(body: changed)), short = await download(.init(body: body.dropLast())), announced = await download(.init(headers: ["Content-Length": "200001"], body: body + [0])), endless = await download(.init(body: body + Data(count: 900_000), pieces: 100))
    check([wrong, short, announced, endless] == [.digest, .size, .size, .size] && (fm.contents(atPath: target)?.count ?? 0) <= body.count, "摘要不符、过短与过长的安装包均拒绝，且不多写")

    let absent = await download(.init(status: 404)), failing = await download(.init(status: 503)), cut = await download(.init(body: body.prefix(9000), cut: true))
    FakeServer.answers = [:]
    let silent = await problem { try await FakeServer.source.package(package, target) { _ in } }
    check([absent, failing, cut, silent] == [.unavailable, .unavailable, .interrupted, .network] && !UpdateProblem.unavailable.isPassing && !UpdateProblem.interrupted.isPassing && UpdateProblem.network.isPassing, "安装包不存在与下载中断的计入失败次数，无法连接的不计 \([absent, failing, cut, silent])")
    FakeServer.answers = [package.url.absoluteString: .init(body: body.prefix(9000), hangs: true)]
    let started = ContinuousClock.now, transfer = Task { try await FakeServer.source.package(package, target) { _ in } }
    try? await Task.sleep(for: .milliseconds(300)); transfer.cancel()
    let cancelled = await problem { try await transfer.value }, before = Task { try await FakeServer.source.package(package, target) { _ in } }
    before.cancel()
    let never = await problem { try await before.value }
    check(cancelled == .interrupted && never == .network && started.duration(to: .now) < .seconds(10), "下载可随时取消，尚未开始的亦然 \([cancelled, never])")

    await mirrorTests(target)

    // 设置
    var settings = AppSettings(); settings.updates.mode = .off
    check(AppSettings().updates.mode == .install && AppSettings.merge(try! JSONEncoder().encode(settings)) == settings, "更新方式默认为自动安装，导出后可原样导入")
    check(AppSettings.merge(Data("{\"updates\":{\"mode\":\"often\"},\"panel\":{\"width\":600}}".utf8)).map { [$0.updates.mode == .install, $0.panel.width == 600] } == [true, true], "无法识别的更新方式采用默认值")

    // 通知受免打扰约束
    do {
        let store = SettingsStore(defaults: nil), notifier = Notifier(settings: store), minute = Calendar.current.component(.hour, from: Date()) * 60
        var sent: [String] = []
        notifier.onSend = { sent.append($0.title) }
        let heard = notifier.post(.updated("1.1.1")) && notifier.post(.available("1.1.2", manual: false))
        (store.value.alerts.quietHours, store.value.alerts.quietFrom, store.value.alerts.quietTo) = (true, (minute + 1380) % 1440, (minute + 120) % 1440)
        check(heard && !notifier.post(.updated("1.1.3")) && sent == ["已更新到 1.1.1", "Sessions Helper 1.1.2 可用"], "更新的通知，免打扰时段内暂不发送 \(sent)")
        check(notifier.post(.stopped("1.1.2", .paused)) && sent.last == "Sessions Helper 1.1.2", "用户要求的更新没有进行时，免打扰时段内照常告知")
    }
}

/// 备用的下载处：只在更新服务器过慢或失败时启用，核对与前者相同
@MainActor private func mirrorTests(_ target: String) async {
    let body = Data((0..<200_000).map { UInt8(truncatingIfNeeded: $0 &* 31) }), github = "https://github.com/SnowGlow-aww/SessionHelper/releases/download/v1.1.1/a.zip", store = "https://release-assets.githubusercontent.com/a?token=1"
    func read(_ mirror: Any) -> Release? { try? UpdateFeed.read(manifest("1.1.1", body, changes(["mirror": mirror])), key: key) }
    let outside = ["http://github.com/SnowGlow-aww/SessionHelper/releases/download/a.zip", "https://github.com/other/SessionHelper/releases/download/a.zip", "https://github.com/SnowGlow-aww/SessionHelper/releases/download/../../../../other/a.zip", "https://github.com.example.com/SnowGlow-aww/SessionHelper/releases/download/a.zip", "https://github.com@example.com/a.zip", "https://github.com:8443/SnowGlow-aww/SessionHelper/releases/download/a.zip", store, "", "a.zip"]
    let release = read(github)!, main = release.url.absoluteString
    check(release.mirror?.absoluteString == github && outside.allSatisfy { read($0).map { $0.mirror == nil } == true }, "备用处只接受本项目在 GitHub 上发布的文件，不符合的不用，更新照常")

    let fm = FileManager.default, patience = UpdateTransfer.Patience(first: 0.3, every: 0.1, most: 5)
    var parts: [Double] = []
    func download(_ first: FakeServer.Answer?, _ second: FakeServer.Answer?) async -> UpdateProblem? {
        (FakeServer.answers, FakeServer.asked, parts) = ([:], [], [])
        FakeServer.answers[main] = first
        FakeServer.answers[github] = .init(moved: store)
        FakeServer.answers[store] = second
        try? fm.removeItem(atPath: target)
        let shown = Shown(), found = await problem { try await UpdateTransfer.package(release, to: target, handlers: [FakeServer.self], patience: patience) { shown.add($0) } }
        parts = shown.parts
        return found
    }
    func asked(_ url: String) -> Bool { FakeServer.asked.contains { $0.url?.absoluteString == url } }
    var whole: Bool { fm.contents(atPath: target) == body && !fm.fileExists(atPath: target + ".mirror") && (try? fm.attributesOfItem(atPath: target)[.posixPermissions] as? Int) == 0o600 }
    let good = FakeServer.Answer(body: body, pieces: 4), slow = FakeServer.Answer(body: body, pieces: 1000, slow: 0.1)
    let quick = await download(good, good)
    check(quick == nil && whole && !asked(github), "更新服务器正常时，不向备用处取数")
    let steady = await download(.init(body: body, pieces: 10, slow: 0.1), good)
    check(steady == nil && whole && !asked(github), "稍慢而不久即可完成的，同样不用 \(FakeServer.asked.count)")
    let began = ContinuousClock.now, late = await download(slow, good)
    check(late == nil && whole && asked(store) && began.duration(to: .now) < .seconds(5) && parts == parts.sorted() && parts.last == 1, "过慢时同时从备用处下载，先完成的为准，进度不倒退 \(parts.suffix(3))")
    let silent = await download(.init(body: body.prefix(9000), hangs: true), good)
    check(silent == nil && whole, "没有进展的同样如此")
    let results = [await download(nil, good), await download(.init(status: 404), good), await download(.init(body: body.prefix(9000), cut: true), good), await download(.init(body: body.dropLast()), good), await download(.init(moved: "https://example.com/a.zip"), good)]
    check(results.allSatisfy { $0 == nil } && whole, "无法连接、不存在、中断与内容不符时，随即改用备用处 \(results)")

    var changed = body; changed[9] ^= 1
    let forged = await download(.init(body: body, pieces: 70, slow: 0.1), .init(body: changed))
    check(forged == nil && whole && asked(store), "备用处的内容不符时不采用，仍以更新服务器的为准 \(String(describing: forged))")
    let endless = await download(nil, .init(body: body + Data(count: 900_000), pieces: 100))
    check(endless == .network && fm.contents(atPath: target)?.isEmpty != false, "备用处的内容过长时同样不采用 \(String(describing: endless))")
    let both = [await download(.init(status: 404), nil), await download(.init(body: changed), .init(status: 404)), await download(nil, nil)]
    check(both == [.unavailable, .digest, .network] && !fm.fileExists(atPath: target + ".mirror"), "两处都失败时，报告更新服务器的原因 \(both)")
    FakeServer.answers[store] = .init(moved: "https://example.com/a.zip")
    FakeServer.answers["https://example.com/a.zip"] = good
    let led = await problem { try await UpdateTransfer.package(release, to: target, handlers: [FakeServer.self], patience: patience) { _ in } }
    check(led == .network && !FakeServer.asked.contains { $0.url?.host == "example.com" }, "备用处不跟随到其他主机")

    FakeServer.answers = [main: .init(body: body.prefix(9000), hangs: true), github: .init(moved: store), store: .init(body: body.prefix(9000), hangs: true)]
    let transfer = Task { try await UpdateTransfer.package(release, to: target, handlers: [FakeServer.self], patience: patience) { _ in } }
    try? await Task.sleep(for: .milliseconds(900)); let from = ContinuousClock.now; transfer.cancel()
    let cancelled = await problem { try await transfer.value }
    check(cancelled == .interrupted && from.duration(to: .now) < .seconds(3) && !fm.fileExists(atPath: target + ".mirror"), "两处同时下载时也可随时取消 \(String(describing: cancelled))")
}

private final class Shown: @unchecked Sendable {
    private let lock = NSLock()
    private var all: [Double] = []
    var parts: [Double] { lock.withLock { all } }
    func add(_ part: Double) { lock.withLock { all.append(part) } }
}

private func changes(_ values: [String: Any]) -> [String: Any] { values }
private func manifest(_ version: String, _ changes: [String: Any]) -> Data { manifest(version, Data("包".utf8), changes) }

// MARK: 安装

private let base = root + "/update"

/// 建立一个临时签名的假应用。mode 见 runFakeApp；nil 为不能运行的，只供核对
private func makeApp(_ path: String, _ version: String, mode: String? = nil, identifier: String = "com.amia.sessionhelper", signed: Bool = true, published: Bool = true, minimum: String = "15.0") {
    try! fm.createDirectory(atPath: path + "/Contents/MacOS", withIntermediateDirectories: true)
    try! fm.createDirectory(atPath: path + "/Contents/Resources", withIntermediateDirectories: true)
    let info: [String: Any] = ["CFBundleIdentifier": identifier, "CFBundleShortVersionString": version, "CFBundleExecutable": "SessionHelper", "CFBundlePackageType": "APPL", "LSUIElement": true, "TestMode": mode ?? "", "TestKey": key, "LSMinimumSystemVersion": minimum, "SessionHelperPackage": published]
    try! PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0).write(to: URL(fileURLWithPath: path + "/Contents/Info.plist"))
    try! fm.copyItem(atPath: mode == nil ? "/usr/bin/true" : CommandLine.arguments[0], toPath: path + "/Contents/MacOS/SessionHelper")
    write(path + "/Contents/Resources/内容.txt", version)
    if signed { tool("/usr/bin/codesign", ["--force", "--sign", "-", path]) }
}

@discardableResult private func tool(_ path: String, _ arguments: [String]) -> Int32 {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: path)
    process.arguments = arguments
    process.standardError = FileHandle.nullDevice
    try! process.run()
    process.waitUntilExit()
    return process.terminationStatus
}

/// 与 build.sh 打包的方式相同
private func pack(_ source: String, _ archive: String, whole: Bool = true) -> Data {
    tool("/usr/bin/ditto", ["-c", "-k", "--norsrc", "--noextattr"] + (whole ? ["--keepParent"] : []) + [source, archive])
    return fm.contents(atPath: archive)!
}

private func version(_ app: String) -> String? { (NSDictionary(contentsOfFile: app + "/Contents/Info.plist"))?["CFBundleShortVersionString"] as? String }

/// 假应用的可执行文件即本测试程序的副本，在 main.swift 开头转到这里，因此不可使用其中的全局变量。确认所需的时间为正式的百分之一。
/// good 与应用一样启动更新的部分；broken 立即退出；early 启动片刻后意外退出；migrate 改变数据库的结构后退出；silent 一直没有动静；
/// slow 启动缓慢；sealed 不能写下记录；full 有一段时间不能写入，如同磁盘已满；brief 启动片刻后正常退出；stiff 与 good 相同，但不会互换。
@MainActor func runFakeApp(_ executable: String) async -> Never {
    let app = String(executable[..<executable.range(of: "/Contents/MacOS/")!.lowerBound]), parent = (app as NSString).deletingLastPathComponent
    let info = NSDictionary(contentsOfFile: app + "/Contents/Info.plist"), mode = info?["TestMode"] as? String, current = version(app)!
    func log(_ line: String, in folder: String = parent) {
        let file = open(folder + "/log", O_WRONLY | O_CREAT | O_APPEND, 0o600)
        _ = Data((line + "\n").utf8).withUnsafeBytes { Darwin.write(file, $0.baseAddress, $0.count) }
        close(file)
    }
    if CommandLine.arguments.contains("--exchange") {
        // 此时位于存放旧版本的文件夹中
        if mode == "stiff" { exit(1) }
        log("互换", in: (parent as NSString).deletingLastPathComponent)
        exit(UpdateInstaller.exchange(CommandLine.arguments) == true ? 0 : 1)
    }
    log("启动 \(current)")
    let data = parent + "/data"
    if mode == "silent" { try? await Task.sleep(for: .seconds(30)) }
    if mode == "slow" { sleep(5) }
    if mode == "sealed" || mode == "full" { chmod(data, 0o555) }
    if mode == "full" { chmod(parent, 0o555) }
    if mode == "broken" { sqlite(data, "INSERT INTO t VALUES ('新增')") }
    if mode == "migrate" { sqlite(data, "PRAGMA user_version = 99; DROP TABLE t; CREATE TABLE u (a)") }
    let model = UpdateModel(settings: SettingsStore(defaults: nil), current: current, installer: UpdateInstaller(app: app, scratch: parent + "/scratch"), source: UpdateSource(feed: { throw UpdateProblem.network }), key: info?["TestKey"] as! String, path: data + "/update.json")
    model.notify = { log("通知 \($0)"); return true }
    if mode == "broken" || mode == "migrate" { model.resume(); exit(1) }
    model.start(settling: UpdateModel.settling / 100)
    // 此时尚未检查，设置页显示的即为这些
    if model.available != nil || model.problem != nil { log("可用 \(model.available?.version ?? "") \(model.problem?.rawValue ?? "")") }
    if mode == "early" { try? await Task.sleep(for: .milliseconds(300)); exit(1) }
    if mode == "brief" { try? await Task.sleep(for: .milliseconds(300)); model.leave(); exit(0) }
    if mode == "full" {
        try? await Task.sleep(for: .seconds(6))
        chmod(data, 0o755); chmod(parent, 0o755)
        await model.tick()
    }
    try? await Task.sleep(for: .seconds(2.5))
    exit(0)
}

@discardableResult private func sqlite(_ folder: String, _ command: String) -> String {
    let process = Process(), out = Pipe()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
    process.arguments = [folder + "/usage.db", command]
    process.standardOutput = out
    try! process.run()
    let text = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
    process.waitUntilExit()
    return text.split(separator: "\n").joined(separator: " ")
}

@MainActor func updateInstallTests() async {
    try! fm.createDirectory(atPath: base, withIntermediateDirectories: true)
    testPackages()
    await testDecisions()
    await testChanges()
    await testReplacement()
}

/// 安装包的核对
private func testPackages() {
    let installed = base + "/installed/Sessions Helper.app", scratch = base + "/scratch"
    makeApp(installed, "1.1.0")
    try! fm.createDirectory(atPath: scratch, withIntermediateDirectories: true)
    let installer = UpdateInstaller(app: installed, scratch: scratch)
    var count = 0
    /// 打包后解开核对，返回拒绝的原因
    func verify(_ installer: UpdateInstaller = installer, whole: Bool = true, _ prepare: (String) -> Void) -> UpdateProblem? {
        count += 1
        let source = "\(base)/case\(count)", archive = source + ".zip"
        try! fm.createDirectory(atPath: source, withIntermediateDirectories: true)
        prepare(source)
        let names = Files.names(in: source)
        _ = pack(names.count == 1 && whole ? "\(source)/\(names[0])" : source, archive, whole: names.count == 1 && whole)
        return problem {
            let folder = try installer.makeFolder()
            defer { installer.discard(folder) }
            _ = try installer.unpack(archive, in: folder, version: "1.1.1")
        }
    }
    let name = "/Sessions Helper.app"
    check(verify { makeApp($0 + name, "1.1.1") } == nil, "核对无误的安装包")
    check(verify { makeApp($0 + name, "1.1.1", identifier: "com.example.other") } == .identifier, "其他应用不接受")
    check(verify { makeApp($0 + name, "1.1.0") } == .version, "其中的版本与清单不同的不接受")
    check(verify { makeApp($0 + name, "1.1.1"); makeApp($0 + "/另一个.app", "1.1.1") } == .contents && verify { write($0 + "/说明.txt", "x") } == .contents && verify { makeApp($0 + name, "1.1.1"); write($0 + "/说明.txt", "x") } == .contents, "只接受恰有一个应用的安装包")
    check(verify { makeApp($0 + name, "1.1.1", signed: false); tool("/usr/bin/codesign", ["--remove-signature", $0 + name + "/Contents/MacOS/SessionHelper"]) } == .signature && verify { makeApp($0 + name, "1.1.1"); write($0 + name + "/Contents/Resources/内容.txt", "改过") } == .signature
          && verify { makeApp($0 + name, "1.1.1"); write($0 + name + "/Contents/Resources/多出.txt", "x") } == .signature, "没有签名、签名后改动或增加了文件的不接受")
    func linked(_ target: String) -> UpdateProblem? {
        verify { makeApp($0 + name, "1.1.1", signed: false); try! fm.createSymbolicLink(atPath: $0 + name + "/Contents/Resources/链接", withDestinationPath: target); tool("/usr/bin/codesign", ["--force", "--sign", "-", $0 + name]) }
    }
    check(linked("内容.txt") == nil && linked("/etc/hosts") == .links && linked("../../../../../etc/hosts") == .links && linked("../../..") == .links && linked("没有") == .links, "链接只能指向应用之内")
    var built = installer
    built.team = { $0 == installed ? "TEAM123456" : nil }
    check(verify(built) { makeApp($0 + name, "1.1.1") } == .team, "已安装的应用带有开发者签名时，不接受其他签名的")
    var signed = installer, first = installer
    signed.team = { _ in UpdateInstaller.publisher }
    first.team = { $0 == installed ? nil : UpdateInstaller.publisher }
    check([signed, first].allSatisfy { verify($0) { makeApp($0 + name, "1.1.1") } == nil } && signed.obstacle == nil, "以发布所用的证书签名的，可由同样签名的与以前没有开发者签名的版本更新")

    // 清单中没有写明系统与架构，或与应用不符时，以应用本身为准
    check(verify { makeApp($0 + name, "1.1.1", minimum: "99.0") } == .system && verify { makeApp($0 + name, "1.1.1", minimum: "不明") } == .system, "不能在本机的系统上运行的不接受")
    let other = Release.machine == "arm64" ? "x86_64" : "arm64e"
    check(verify { makeApp($0 + name, "1.1.1", signed: false); tool("/usr/bin/lipo", ["/usr/bin/true", "-thin", other, "-output", $0 + name + "/Contents/MacOS/SessionHelper"]); tool("/usr/bin/codesign", ["--force", "--sign", "-", $0 + name]) } == .system, "架构不符的不接受")

    // 越出文件夹的路径：以 Python 写出 ditto 自己不会生成的压缩文件
    let evil = base + "/evil.zip", victim = base + "/victim"
    try! fm.createDirectory(atPath: victim, withIntermediateDirectories: true)
    let script = "import sys, zipfile, stat\\nz = zipfile.ZipFile(sys.argv[1], 'w')\\nz.writestr('A.app/../../../victim/one', 'x')\\nz.writestr(sys.argv[2] + '/two', 'x')\\nlink = zipfile.ZipInfo('A.app/link')\\nlink.create_system = 3\\nlink.external_attr = (stat.S_IFLNK | 0o777) << 16\\nz.writestr(link, sys.argv[2])\\nz.writestr('A.app/link/three', 'x')\\nz.close()"
    tool("/usr/bin/python3", ["-I", "-c", script.replacingOccurrences(of: "\\n", with: "\n"), evil, victim])
    let refused = problem { let folder = try installer.makeFolder(); _ = try installer.unpack(evil, in: folder, version: "1.1.1") }
    check(fm.fileExists(atPath: evil) && refused == .contents && Files.names(in: victim).isEmpty, "越出文件夹的路径与经由链接的写入均不生效")

    // 能否安装
    check(installer.obstacle == nil && built.obstacle == .built && UpdateInstaller(app: "/private/var/folders/x/AppTranslocation/y/d/Sessions Helper.app").obstacle == .place && UpdateInstaller(app: base + "/没有打包").obstacle == .place && UpdateInstaller(app: "/System/Applications/Clock.app").obstacle != nil, "只读的位置、直接运行的程序与自行构建的应用不自动安装")
    let own = base + "/own/Sessions Helper.app"
    makeApp(own, "1.1.0", published: false)
    check(UpdateInstaller(app: own).obstacle == .built, "自行构建的应用即使没有开发者签名，也不以公开的版本替换")
    let parent = base + "/installed"
    try! fm.setAttributes([.posixPermissions: 0o555], ofItemAtPath: parent)
    let locked = installer.obstacle, staged = problem { _ = try installer.stage(installed) }
    try! fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: parent)
    check(locked == .folder && staged == .replace, "没有权限更改所在的文件夹时不自动安装")

    // 换入与换回
    let fresh = base + "/fresh/Sessions Helper.app"
    makeApp(fresh, "1.1.1")
    let folder = try! installer.stage(fresh)
    var seen = [version(installed)]
    try! installer.swap(folder); seen.append(version(installed)); seen.append(version("\(folder)/Sessions Helper.app"))
    try! installer.swap(folder); seen.append(version(installed))
    check(seen == ["1.1.0", "1.1.1", "1.1.0", "1.1.0"] && version(fresh) == "1.1.1", "新旧版本互换，再次互换即换回 \(seen)")
    try! fm.setAttributes([.posixPermissions: 0o555], ofItemAtPath: parent)
    let retired = installer.retire(folder), intact = version("\(folder)/Sessions Helper.app")
    try! fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: parent)
    check(!retired && intact == "1.1.1", "不能删除的版本保持完整，不会只删去一部分")
    installer.sweep()
    check(Files.names(in: parent) == ["Sessions Helper.app"] && Files.names(in: scratch).isEmpty && problem { try installer.swap(folder) } == .replace && version(installed) == "1.1.0", "清除留下的文件夹；没有新版本时不能互换，原有应用不变")
}

/// 何时检查、安装与提醒。安装包故意不对，因此不会真的换入。
@MainActor private func testDecisions() async {
    /// lost：能取得清单，而安装包取不到
    final class Counter: @unchecked Sendable { var feeds = 0, packages = 0, offline = false, lost = false, latest = "1.1.1", during: @MainActor () -> Void = {} }
    let folder = base + "/decisions", app = folder + "/Sessions Helper.app"
    makeApp(app, "1.1.0")
    try! fm.createDirectory(atPath: folder + "/scratch", withIntermediateDirectories: true)
    var package = Data("不是压缩文件".utf8), omitted: [String] = []
    func make(_ path: String, _ counter: Counter, _ mode: AppSettings.UpdateMode = .install, built: Bool = false) -> (UpdateModel, SettingsStore) {
        let settings = SettingsStore(defaults: nil), content = package, missing = omitted
        settings.value.updates.mode = mode
        var installer = UpdateInstaller(app: app, scratch: folder + "/scratch")
        if built { installer.team = { _ in "TEAM123456" } }
        let source = UpdateSource(feed: {
            counter.feeds += 1
            await counter.during()
            if counter.offline { throw UpdateProblem.network }
            let file = (try! JSONSerialization.jsonObject(with: manifest(counter.latest, content)) as! [String: Any]).filter { !missing.contains($0.key) }
            return try! JSONSerialization.data(withJSONObject: file)
        }, package: { _, path, _ in
            counter.packages += 1
            if counter.offline || counter.lost { throw URLError(.timedOut) }
            FileManager.default.createFile(atPath: path, contents: content)
        })
        let model = UpdateModel(settings: settings, current: "1.1.0", installer: installer, source: source, key: key, path: "\(folder)/\(path).json")
        model.quit = { check(false, "不应退出") }
        return (model, settings)
    }
    let origin = Date(timeIntervalSince1970: 1_800_000_000)
    var clock = origin, notices: [UpdateModel.Notice] = [], around = UpdateModel.Surroundings(), hears = true
    func use(_ model: UpdateModel) {
        (clock, notices, around, hears) = (origin, [], .init(), true)
        model.now = { clock }
        model.notify = { if hears { notices.append($0) }; return hears }
        model.surroundings = { around }
    }
    /// 只由测试推进时间
    func start(_ model: UpdateModel) { model.start(first: .seconds(3600), settling: .seconds(3600)) }
    func at(_ minutes: Double, _ model: UpdateModel) async { clock = origin.addingTimeInterval(minutes * 60); await model.tick() }

    // 等待与重试
    let retries = Counter(), (model, _) = make("retries", retries)
    use(model); start(model)
    await at(1, model)
    let early = retries.feeds
    around.paused = 1
    await at(2, model)
    check(early == 0 && retries.feeds == 1 && model.available?.version == "1.1.1" && model.installsItself && retries.packages == 0, "启动两分钟后检查；有已暂停的进程时等候")
    around = .init(occupied: true); await at(3, model)
    around = .init(working: true); await at(4, model)
    around = .init(blocked: true); await at(4.5, model)
    check(retries.packages == 0 && retries.feeds == 1, "开着窗口、弹窗或正在备份时等候，其间不重复检查")
    around = .init(); await at(5, model)
    check(retries.packages == 1 && model.record.failure?.count == 1 && model.record.failure?.reason == .contents && model.problem == .contents && model.phase == .idle && notices.isEmpty, "条件满足后安装；失败时记下原因")
    await at(6, model); await at(60, model)
    let soon = retries.packages
    await at(66, model); await at(600, model)
    check([soon, retries.packages] == [1, 2], "失败后隔一小时再试，再失败则隔更久")
    let (restarted, _) = make("retries", retries)
    use(restarted); restarted.resume()
    check(restarted.record == model.record && restarted.problem == .contents, "失败的次数与原因在重新启动后仍在")
    use(model); await at(66 + 12 * 60, model); await at(66 + 13 * 60, model); await at(66 + 200 * 60, model)
    check(retries.packages == 3 && model.givesUp && !model.installsItself && notices == [.available("1.1.1", manual: true)], "三次失败后不再自动安装，改为提醒一次 \(notices)")
    check(version(app) == "1.1.0" && Files.names(in: folder + "/scratch").isEmpty && !Files.names(in: folder).contains { $0.hasPrefix(".") }, "失败后原有应用不变，不留下临时文件")
    retries.latest = "1.1.2"; around.occupied = true; await at(66 + 207 * 60, model)
    check(model.available?.version == "1.1.2" && model.problem == nil && model.installsItself, "有了更新的版本后，不再显示先前版本的原因，并重新计次")
    /// 重新启动之后显示的版本与原因
    func afterwards() -> [String?] { let (next, _) = make("retries", retries); next.resume(); return [next.available?.version, next.problem?.rawValue] }
    let newer = afterwards()
    retries.latest = "1.1.0"; await at(66 + 214 * 60, model)
    check(model.available == nil && model.problem == nil && newer == ["1.1.2", nil] && afterwards() == [nil, nil], "新版本撤下后，不再显示其原因；重新启动后亦然 \(newer)")

    // 间隔
    let same = Counter(), (current, _) = make("same", same)
    same.latest = "1.1.0"
    use(current); start(current)
    await at(2, current); await at(2 + 359, current)
    let once = same.feeds
    await at(2 + 360, current)
    check([once, same.feeds] == [1, 2], "每六小时检查一次 \([once, same.feeds])")
    check(current.available == nil && current.record.checked == clock && current.notes == ["修正若干问题"], "已是最新版本时，仍可看到这一版的更新内容")

    // 断网
    let lost = Counter(), (offline, _) = make("offline", lost)
    use(offline); start(offline); lost.offline = true
    await at(2, offline); await at(3, offline)
    check(lost.feeds == 1 && offline.problem == nil && offline.record.checked == nil, "定时检查失败时不作声")
    await offline.check()
    let shown = offline.problem
    lost.offline = false; around.occupied = true; await at(40, offline)
    check(shown == .network && offline.problem == nil && lost.feeds == 3, "手动检查失败时说明原因，此后检查成功的不再显示")
    lost.offline = true; around.occupied = false; await at(50, offline); await at(60, offline); await at(81, offline)
    check(lost.packages == 1 && lost.feeds == 5 && offline.record.failure == nil && offline.problem == nil, "断网时不计入失败次数，恢复连接后才再下载")
    lost.offline = false; await at(112, offline)
    check(lost.packages == 2 && lost.feeds == 6, "恢复连接后再试")

    // 安装包一直取不到
    let missing = Counter(), (stuck, _) = make("missing", missing)
    missing.lost = true
    use(stuck); start(stuck)
    for minutes in stride(from: 5.0, to: 30 * 24 * 60, by: 5) { await at(minutes, stuck) }
    check(missing.packages == 3 && notices == [.available("1.1.1", manual: true)] && stuck.problem == .unavailable, "安装包一直取不到时，至多下载三次，此后给出下载页 \(missing.packages) \(notices)")

    // 时钟曾被调快
    let future = Counter(), (ahead, _) = make("ahead", future)
    use(ahead)
    let years = 4 * 365 * 24 * 60.0
    clock = origin.addingTimeInterval(years * 60); start(ahead)
    await at(years + 2, ahead)
    let failed = future.packages
    await at(1, ahead)
    check(future.feeds == 2 && [failed, future.packages] == [1, 2], "时钟调回后照常检查与重试 \(future.feeds) \(future.packages)")

    // 仅提醒、不检查、不能安装
    let reminded = Counter(), (reminder, choice) = make("notify", reminded, .notify)
    use(reminder); start(reminder); clock += 120
    hears = false; await reminder.tick(); let silent = notices
    hears = true; await reminder.tick(); await reminder.tick()
    check(silent.isEmpty && notices == [.available("1.1.1", manual: false)] && reminded.packages == 0 && reminder.notes == ["修正若干问题"], "仅提醒时每个版本提醒一次；免打扰时段过后补发")
    choice.value.updates.mode = .install
    for minutes in stride(from: 5.0, to: 3 * 24 * 60, by: 30) { await at(minutes, reminder) }
    check(reminded.packages == 3 && notices == [.available("1.1.1", manual: false), .available("1.1.1", manual: true)], "提醒过的版本不能自动安装时，另提醒一次前往下载页 \(notices)")
    let idle = Counter(), (off, _) = make("off", idle, .off)
    use(off); start(off); clock += 86400; await off.tick()
    let unasked = idle.feeds
    await off.check()
    check(unasked == 0 && idle.feeds == 1 && off.available != nil, "关闭后不自动检查，仍可手动检查")
    let (reopened, _) = make("off", idle, .off)
    use(reopened); start(reopened)
    check(reopened.available?.version == "1.1.1" && reopened.notes == ["修正若干问题"] && idle.feeds == 1, "重新启动后，仍显示先前得知的新版本")
    let turned = Counter(), (turning, switching) = make("turning", turned, .notify)
    turned.during = { switching.value.updates.mode = .off }
    use(turning); start(turning); await at(2, turning)
    check(turned.feeds == 1 && turning.available != nil && notices.isEmpty, "检查期间改为关闭的，不再提醒")
    let own = Counter(), (built, _) = make("built", own, built: true)
    use(built); start(built); clock += 120; await built.tick(); await built.update()
    check(built.obstacle == .built && own.packages == 0 && notices == [.available("1.1.1", manual: true)], "自行构建的应用只提醒，并给出下载页")

    // 先前得知的版本可能已经撤下，启动后先检查
    let known = Counter(), (first, _) = make("known", known)
    use(first); around.occupied = true; start(first); await at(2, first); first.leave()
    let (second, _) = make("known", known)
    use(second); start(second); await at(1, second)
    let hasty = known.packages
    known.latest = "1.1.0"; await at(2, second)
    check(hasty == 0 && known.feeds == 2 && known.packages == 0 && second.available == nil, "启动后先检查，再安装先前得知的版本")

    // 启动不久即意外结束
    let crashing = Counter(), (crashed, _) = make("crashing", crashing)
    use(crashed); around.occupied = true; start(crashed)
    let (again, _) = make("crashing", crashing)
    use(again); around.occupied = true; start(again); await at(0, again)
    let atOnce = crashing.feeds
    again.leave()
    let (calm, _) = make("crashing", crashing)
    use(calm); around.occupied = true; start(calm); await at(1, calm)
    let waited = crashing.feeds
    await at(6, calm)
    check([atOnce, waited, crashing.feeds] == [1, 1, 2] && !calm.record.starting, "上次启动不久即意外结束的，启动后随即检查；正常退出的照常等候")

    // 手动更新
    let manual = Counter(), (asked, _) = make("manual", manual)
    use(asked); await asked.check()
    around = .init(occupied: true, paused: 2); await asked.update()
    let confirming = asked.confirming
    around.working = true; await asked.update(resuming: true)
    check(confirming && manual.packages == 0 && asked.problem == .busy && asked.record.failure == nil, "手动更新：有已暂停的进程时先确认，正在备份时不进行")

    // 清单没有写明系统与架构，而应用不能在本机运行
    let odd99 = folder + "-99/Sessions Helper.app"
    makeApp(odd99, "1.1.1", minimum: "99.0")
    (package, omitted) = (pack(odd99, folder + "-99.zip"), ["minimum", "arch"])
    let unfit = Counter(), (old, _) = make("unfit", unfit)
    use(old); start(old)
    for minutes in stride(from: 2.0, to: 2 * 24 * 60, by: 30) { await at(minutes, old) }
    let quietly = old.problem
    await old.check()
    let (reborn, _) = make("unfit", unfit)
    reborn.resume()
    check(unfit.packages == 1 && old.available == nil && quietly == nil && old.problem == nil && notices.isEmpty && version(app) == "1.1.0" && reborn.available == nil, "不能在本机运行的版本当作没有更新，不反复下载 \(unfit.packages)")

    // 看护的脚本已不在（例如随关机而结束）时，由应用自己删除原来的版本
    let former = folder + "/.SessionHelper-update-x"
    write(former + "/Sessions Helper.app/内容.txt", "1.0")
    write(folder + "/alone.json", "{\"pending\":{\"from\":\"1.0\",\"to\":\"1.1.0\",\"folder\":\"\(former)\"}}")
    let (alone, _) = make("alone", Counter())
    use(alone); alone.resume()
    let waits = fm.fileExists(atPath: former)
    alone.confirm()
    check(waits && alone.record.pending == nil && alone.record.updated == "1.1.0" && !Files.names(in: folder).contains { $0.hasPrefix(".") }, "确认之后，原来的版本随即删除")

    // 记录中无法识别的项
    write(folder + "/odd.json", "{\"pending\":{\"from\":\"1.1.0\",\"to\":\"1.1.1\",\"folder\":\"/没有\"},\"failure\":{\"version\":\"1.1.1\",\"count\":1,\"last\":0,\"reason\":\"以后才有的\"},\"notes\":7,\"feed\":\"e30=\"}")
    let (odd, _) = make("odd", Counter())
    use(odd); odd.resume()
    check(odd.record.pending == nil && odd.record.failure?.reason == .launch && odd.available == nil && odd.problem == .launch, "记录中有无法识别的项时，其余的仍然处理")
}

/// 下载期间情形改变，以及不能退出时。安装包有效，假应用不会运行。
@MainActor private func testChanges() async {
    @MainActor final class Scene { var around = UpdateModel.Surroundings(), notices: [UpdateModel.Notice] = [], quits = 0, during: (SettingsStore) async throws -> Void = { _ in }, quit: () -> Void = {} }
    let folder = base + "/changes", app = folder + "/Sessions Helper.app", fresh = folder + "-new/Sessions Helper.app"
    // 换回时须由它的可执行文件互换
    makeApp(app, "1.1.0", mode: "good"); makeApp(fresh, "1.1.1")
    try! fm.createDirectory(atPath: folder + "/scratch", withIntermediateDirectories: true)
    try! fm.createDirectory(atPath: folder + "/data", withIntermediateDirectories: true)
    let archive = pack(fresh, folder + "-new.zip")
    /// 旧进程以 sleep 代替
    let old = Process()
    old.executableURL = URL(fileURLWithPath: "/bin/sleep"); old.arguments = ["120"]
    try! old.run()
    defer { old.terminate() }
    func attempt(asked: Bool, _ prepare: (Scene, UpdateModel) -> Void) async -> (scene: Scene, model: UpdateModel) {
        let scene = Scene(), settings = SettingsStore(defaults: nil)
        var installer = UpdateInstaller(app: app, scratch: folder + "/scratch")
        (installer.process, installer.opener) = (old.processIdentifier, ["/usr/bin/true"])
        try? fm.removeItem(atPath: folder + "/data/update.json")
        let source = UpdateSource(feed: { manifest("1.1.1", archive) }, package: { _, path, _ in try await scene.during(settings); FileManager.default.createFile(atPath: path, contents: archive) })
        let model = UpdateModel(settings: settings, current: "1.1.0", installer: installer, source: source, key: key, path: folder + "/data/update.json")
        model.surroundings = { scene.around }
        model.notify = { scene.notices.append($0); return true }
        model.quit = { scene.quits += 1; scene.quit() }
        model.patience = (sheet: 3, quit: .milliseconds(300))
        prepare(scene, model)
        await model.check()
        if asked { await model.update() } else { await model.tick() }
        return (scene, model)
    }
    /// 原有应用未改动，也没有留下文件
    func untouched(_ result: (scene: Scene, model: UpdateModel), quits: Int = 0) -> Bool {
        result.scene.quits == quits && version(app) == "1.1.0" && result.model.phase == .idle && result.model.record.pending == nil && !Files.names(in: folder).contains { $0.hasPrefix(".") }
    }

    var kept: [Bool] = []
    for around in [UpdateModel.Surroundings(occupied: true), .init(paused: 1), .init(working: true), .init(blocked: true)] {
        let result = await attempt(asked: false) { scene, _ in scene.during = { _ in scene.around = around } }
        kept.append(untouched(result) && result.model.problem == nil && result.model.record.failure == nil && result.scene.notices.isEmpty)
    }
    check(kept == [true, true, true, true], "自动安装：下载期间打开窗口、暂停进程或开始备份的，不更换应用 \(kept)")
    kept = []
    for mode in [AppSettings.UpdateMode.notify, .off] {
        let result = await attempt(asked: false) { scene, _ in scene.during = { $0.value.updates.mode = mode } }
        kept.append(untouched(result) && result.model.problem == nil && result.model.record.failure == nil)
    }
    let began = ContinuousClock.now, dropped = await attempt(asked: false) { scene, _ in scene.during = { $0.value.updates.mode = .off; try await Task.sleep(for: .seconds(20)) } }
    check(kept == [true, true] && untouched(dropped) && dropped.model.problem == nil && dropped.model.record.failure == nil && began.duration(to: .now) < .seconds(10), "下载期间改为仅提醒或关闭的，随即停止，不更换应用 \(kept)")

    let busy = await attempt(asked: true) { scene, _ in scene.during = { _ in scene.around.working = true } }
    let covered = await attempt(asked: true) { scene, _ in scene.during = { _ in scene.around.blocked = true } }
    check(untouched(busy) && busy.model.problem == .busy && untouched(covered) && covered.model.problem == .blocked && covered.scene.notices == [.stopped("1.1.1", .blocked)], "手动更新：下载期间开始备份或打开弹窗的，不更换应用，并说明原因")
    let unseen = await attempt(asked: true) { scene, _ in scene.during = { _ in scene.around.paused = 1 } }
    let seen = await attempt(asked: true) { scene, _ in scene.during = { _ in scene.around = .init(occupied: true, paused: 1, showing: true) } }
    check(untouched(unseen) && !unseen.model.confirming && unseen.model.problem == .paused && unseen.scene.notices == [.stopped("1.1.1", .paused)], "手动更新：下载期间有进程被暂停而设置页已关闭的，以通知告知")
    check(untouched(seen) && seen.model.confirming && seen.model.problem == nil && seen.scene.notices.isEmpty, "手动更新：设置页仍开着的，请用户确认")

    // 系统不予退出
    let refused = await attempt(asked: true) { _, _ in }
    try? await Task.sleep(for: .milliseconds(300))
    check(untouched(refused, quits: 1) && refused.model.problem == .blocked && refused.model.record.failure == nil && old.isRunning && !Processes.any(under: folder), "应用没有退出时，换回原来的版本并结束等候的脚本 \(String(describing: refused.model.problem))")

    // 旧进程迟迟不退出。查看之间不停顿，五秒内即多于通常数分钟的次数
    var waiting = UpdateInstaller(app: app)
    (waiting.process, waiting.opener, waiting.pace) = (old.processIdentifier, ["/usr/bin/true"], 0)
    let helper = try! waiting.relaunch(folder + "/没有", record: folder + "/没有")
    try? await Task.sleep(for: .seconds(5))
    check(helper.isRunning, "旧进程不论多久才退出，脚本都一直等候")
    helper.terminate()

    // 记录不能写下
    chmod(folder + "/data", 0o555)
    let sealed = await attempt(asked: true) { _, _ in }
    chmod(folder + "/data", 0o755)
    check(untouched(sealed) && sealed.model.problem == .disk, "记录没有写下时不更换应用")

    // 弹窗关闭之后继续
    let closed = await attempt(asked: true) { scene, model in
        model.patience.sheet = 40
        scene.during = { _ in
            scene.around.blocked = true
            Task { @MainActor in try? await Task.sleep(for: .seconds(1.2)); scene.around.blocked = false }
        }
        scene.quit = { old.terminate() }
    }
    check(closed.scene.quits == 1 && version(app) == "1.1.1" && closed.model.record.pending?.to == "1.1.1", "弹窗关闭后继续更新")
    for _ in 0..<60 where Processes.any(under: folder) { try? await Task.sleep(for: .milliseconds(500)) }
    check(version(app) == "1.1.0" && !Processes.any(under: folder), "新版本始终没有运行时换回")
}

/// 从检查到换入、重新启动与确认，以及新版本不能启动时换回。
@MainActor private func testReplacement() async {
    typealias Outcome = (version: String?, log: [String], record: UpdateModel.Record?, left: [String], database: String)
    /// 依次为：最后的版本、运行的记录、存下的记录、残留的文件夹、数据库的内容。failed 为此前失败的次数，until 为运行记录应有的行数
    func update(_ name: String, app title: String = "Sessions Helper", from: String = "good", to mode: String, silent: Int = 1200, asked: Bool = false, failed: Int = 0, until: Int) async -> Outcome {
        let folder = "\(base)/\(name)", data = folder + "/data", app = "\(folder)/\(title).app", package = "\(folder)-new/Sessions Helper.app"
        makeApp(app, "1.1.0", mode: from)
        makeApp(package, "1.1.1", mode: mode)
        for name in ["scratch", "data"] { try! fm.createDirectory(atPath: "\(folder)/\(name)", withIntermediateDirectories: true) }
        sqlite(data, "PRAGMA journal_mode = WAL; PRAGMA user_version = 7; CREATE TABLE t (a); INSERT INTO t VALUES ('原有')")
        if failed > 0 { write(data + "/update.json", "{\"failure\":{\"version\":\"1.1.1\",\"count\":\(failed),\"last\":0,\"reason\":\"interrupted\"}}") }
        let archive = pack(package, "\(folder)-new.zip"), release = try! UpdateFeed.read(manifest("1.1.1", archive), key: key)
        FakeServer.answers = [UpdateFeed.address.absoluteString: .init(body: manifest("1.1.1", archive)), release.url.absoluteString: .init(body: archive, pieces: 30)]
        let old = Process()
        old.executableURL = URL(fileURLWithPath: "/bin/sleep"); old.arguments = ["60"]
        try! old.run()
        defer { if old.isRunning { old.terminate() } }
        var installer = UpdateInstaller(app: app, scratch: folder + "/scratch")
        // 直接运行可执行文件，不经系统登记
        installer.opener = ["/bin/sh", "-c", "\"$0/Contents/MacOS/SessionHelper\" >/dev/null 2>&1 &"]
        (installer.process, installer.patience) = (old.processIdentifier, (absent: 6, silent: silent))
        let model = UpdateModel(settings: SettingsStore(defaults: nil), current: "1.1.0", installer: installer, source: FakeServer.source, key: key, path: data + "/update.json")
        var quits = 0, paused = 1
        model.surroundings = { .init(occupied: asked, paused: paused) }
        model.quit = { quits += 1; model.leave(); old.terminate() }
        await model.check()
        if asked { await model.update(resuming: true) } else {
            await model.tick()
            check(quits == 0 && model.installsItself && version(app) == "1.1.0", "有已暂停的进程时不安装")
            paused = 0
            await model.tick()
        }
        check(quits == 1 && model.record.pending?.to == "1.1.1" && model.phase == .installing, "下载、核对并换入后退出（\(name)）")
        func lines() -> [String] { (try? String(contentsOfFile: folder + "/log", encoding: .utf8))?.split(separator: "\n").map(String.init) ?? [] }
        // 等到假应用与看护的脚本都已结束
        for _ in 0..<150 where lines().count < until || Processes.any(under: folder + "/") { try? await Task.sleep(for: .milliseconds(200)) }
        chmod(data, 0o755); chmod(folder, 0o755)
        let left = Files.names(in: folder).filter { $0.hasPrefix(".") } + Files.names(in: folder + "/scratch")
        return (version(app), lines(), fm.contents(atPath: data + "/update.json").flatMap { try? JSONDecoder().decode(UpdateModel.Record.self, from: $0) }, left, sqlite(data, "PRAGMA user_version; SELECT a FROM t"))
    }
    /// 换回之后，必定记下失败，不留下未确认的更新；不必再次检查，即说明原因并仍提供该版本
    func isRestored(_ result: Outcome, swapped: Bool = true, count: Int = 1, database: String = "7 原有") -> Bool {
        result.version == "1.1.0" && result.log == ["启动 1.1.1"] + (swapped ? ["互换"] : []) + ["启动 1.1.0", "可用 1.1.1 launch"]
            && result.record?.failure.map { [$0.version, String($0.count), $0.reason.rawValue] } == ["1.1.1", String(count), "launch"]
            && result.record?.pending == nil && result.record?.updated == nil && result.left.isEmpty && result.database == database
    }
    let done = ["启动 1.1.1", "通知 updated(\"1.1.1\")"]
    let good = await update("good", to: "good", until: 2)
    check(good.version == "1.1.1" && good.log == done && good.record?.pending == nil && good.record?.updated == nil && good.record?.notes["1.1.1"]?["en"] == ["Fixes"] && good.left.isEmpty && good.database == "7 原有", "新版本启动后确认并通知，原来的版本随即删除 \(good)")
    let broken = await update("broken", to: "broken", asked: true, until: 4)
    check(isRestored(broken, database: "7 原有 新增"), "新版本启动后随即退出时，换回并打开原来的版本；数据库结构未变的不动 \(broken)")
    let early = await update("early", to: "early", failed: 1, until: 4)
    check(isRestored(early, count: 2), "新版本启动片刻后意外退出时，同样换回，失败的次数接着先前的计算 \(early)")
    let migrate = await update("migrate", to: "migrate", until: 4)
    check(isRestored(migrate), "新版本改变了数据库的结构而未能运行时，数据库一并换回 \(migrate)")
    let stiff = await update("stiff", from: "stiff", to: "broken", until: 3)
    check(isRestored(stiff, swapped: false, database: "7 原有 新增"), "不能一步互换时，改为依次移动 \(stiff)")
    let silent = await update("silent", to: "silent", silent: 6, until: 4)
    check(isRestored(silent), "新版本一直没有动静时结束它并换回 \(silent)")
    // ps 须能认出这样的路径，否则会当作新版本没有运行
    let slow = await update("slow", app: "会话助手 が é", to: "slow", until: 2)
    check(slow.version == "1.1.1" && slow.log == done && slow.record?.failure == nil, "应用的路径含有汉字等字符时，启动缓慢的新版本不会被换回 \(slow)")
    let sealed = await update("sealed", to: "sealed", until: 2)
    check(sealed.version == "1.1.1" && sealed.log == done && sealed.left.isEmpty, "新版本不能写下记录时，仍视为就绪，不会被换回 \(sealed)")
    let full = await update("full", to: "full", silent: 6, until: 2)
    check(full.version == "1.1.1" && full.log == done && full.record?.pending == nil && full.record?.failure == nil && full.left.isEmpty, "磁盘已满时，正在运行的新版本不会被结束，可以写入后再确认 \(full)")
    let brief = await update("brief", to: "brief", until: 1)
    check(brief.version == "1.1.1" && brief.log == ["启动 1.1.1"] && brief.record?.pending == nil && brief.record?.failure == nil && brief.left.isEmpty, "新版本启动不久即正常退出的，不会被换回，也不再打开 \(brief)")
}

private extension Processes {
    /// 是否仍有从该文件夹运行的进程，或以它为参数的脚本
    static func any(under folder: String) -> Bool {
        let process = Process(), out = Pipe()
        process.executableURL = URL(fileURLWithPath: "/bin/ps"); process.arguments = ["-axww", "-o", "args="]; process.standardOutput = out
        try! process.run()
        let text = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        return text.contains(folder)
    }
}
