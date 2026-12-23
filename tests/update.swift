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
    struct Answer { var status = 200, headers: [String: String] = [:], body = Data(), pieces = 1, moved: String? }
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
        for start in stride(from: 0, to: answer.body.count, by: step) where !stopped { client?.urlProtocol(self, didLoad: answer.body[start..<min(start + step, answer.body.count)]) }
        client?.urlProtocolDidFinishLoading(self)
    }

    static let source = UpdateSource(feed: { try await UpdateTransfer.feed(handlers: [FakeServer.self]) }, package: { try await UpdateTransfer.package($0, to: $1, handlers: [FakeServer.self], progress: $2) })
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
    }
}

private func changes(_ values: [String: Any]) -> [String: Any] { values }
private func manifest(_ version: String, _ changes: [String: Any]) -> Data { manifest(version, Data("包".utf8), changes) }

// MARK: 安装

private let base = root + "/update"

/// 建立一个临时签名的假应用。mode 见 runFakeApp；nil 为不能运行的，只供核对
private func makeApp(_ path: String, _ version: String, mode: String? = nil, identifier: String = "com.amia.sessionhelper", signed: Bool = true) {
    try! fm.createDirectory(atPath: path + "/Contents/MacOS", withIntermediateDirectories: true)
    try! fm.createDirectory(atPath: path + "/Contents/Resources", withIntermediateDirectories: true)
    let info: [String: Any] = ["CFBundleIdentifier": identifier, "CFBundleShortVersionString": version, "CFBundleExecutable": "SessionHelper", "CFBundlePackageType": "APPL", "LSUIElement": true, "TestMode": mode ?? ""]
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

/// 假应用的可执行文件即本测试程序的副本，在 main.swift 开头转到这里，因此不可使用其中的全局变量。good 与应用一样启动更新的部分，broken 在确认之前退出，silent 一直没有动静。
@MainActor func runFakeApp(_ executable: String) async -> Never {
    let app = String(executable[..<executable.range(of: "/Contents/MacOS/")!.lowerBound]), parent = (app as NSString).deletingLastPathComponent
    let mode = (NSDictionary(contentsOfFile: app + "/Contents/Info.plist"))?["TestMode"] as? String, current = version(app)!
    func log(_ line: String) {
        let file = open(parent + "/log", O_WRONLY | O_CREAT | O_APPEND, 0o600)
        _ = Data((line + "\n").utf8).withUnsafeBytes { Darwin.write(file, $0.baseAddress, $0.count) }
        close(file)
    }
    log("启动 \(current)")
    if mode == "silent" { try? await Task.sleep(for: .seconds(30)) }
    let model = UpdateModel(settings: SettingsStore(defaults: nil), current: current, installer: UpdateInstaller(app: app, scratch: parent + "/scratch"), source: UpdateSource(feed: { throw UpdateProblem.network }), path: parent + "/update.json")
    model.notify = { log("通知 \($0)"); return true }
    if mode == "broken" { model.resume(); exit(1) }
    model.start(settling: .milliseconds(300))
    try? await Task.sleep(for: .seconds(1.5))
    exit(0)
}

@MainActor func updateInstallTests() async {
    try! fm.createDirectory(atPath: base, withIntermediateDirectories: true)
    testPackages()
    await testDecisions()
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

    // 越出文件夹的路径：以 Python 写出 ditto 自己不会生成的压缩文件
    let evil = base + "/evil.zip", victim = base + "/victim"
    try! fm.createDirectory(atPath: victim, withIntermediateDirectories: true)
    let script = "import sys, zipfile, stat\\nz = zipfile.ZipFile(sys.argv[1], 'w')\\nz.writestr('A.app/../../../victim/one', 'x')\\nz.writestr(sys.argv[2] + '/two', 'x')\\nlink = zipfile.ZipInfo('A.app/link')\\nlink.create_system = 3\\nlink.external_attr = (stat.S_IFLNK | 0o777) << 16\\nz.writestr(link, sys.argv[2])\\nz.writestr('A.app/link/three', 'x')\\nz.close()"
    tool("/usr/bin/python3", ["-I", "-c", script.replacingOccurrences(of: "\\n", with: "\n"), evil, victim])
    let refused = problem { let folder = try installer.makeFolder(); _ = try installer.unpack(evil, in: folder, version: "1.1.1") }
    check(fm.fileExists(atPath: evil) && refused == .contents && Files.names(in: victim).isEmpty, "越出文件夹的路径与经由链接的写入均不生效")

    // 能否安装
    check(installer.obstacle == nil && built.obstacle == .built && UpdateInstaller(app: "/private/var/folders/x/AppTranslocation/y/d/Sessions Helper.app").obstacle == .place && UpdateInstaller(app: base + "/没有打包").obstacle == .place && UpdateInstaller(app: "/System/Applications/Clock.app").obstacle != nil, "只读的位置、直接运行的程序与自行构建的应用不自动安装")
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
    installer.sweep()
    check(Files.names(in: parent) == ["Sessions Helper.app"] && Files.names(in: scratch).isEmpty && problem { try installer.swap(folder) } == .replace && version(installed) == "1.1.0", "清除留下的文件夹；没有新版本时不能互换，原有应用不变")
}

/// 何时检查、安装与提醒。安装包故意不对，因此不会真的换入。
@MainActor private func testDecisions() async {
    final class Counter: @unchecked Sendable { var feeds = 0, packages = 0, offline = false }
    let folder = base + "/decisions", app = folder + "/Sessions Helper.app"
    makeApp(app, "1.1.0")
    try! fm.createDirectory(atPath: folder + "/scratch", withIntermediateDirectories: true)
    let package = Data("不是压缩文件".utf8)
    func make(_ path: String, _ counter: Counter, _ mode: AppSettings.UpdateMode = .install, built: Bool = false, latest: String = "1.1.1") -> (UpdateModel, SettingsStore) {
        let settings = SettingsStore(defaults: nil)
        settings.value.updates.mode = mode
        var installer = UpdateInstaller(app: app, scratch: folder + "/scratch")
        if built { installer.team = { _ in "TEAM123456" } }
        let source = UpdateSource(feed: { counter.feeds += 1; if counter.offline { throw UpdateProblem.network }; return manifest(latest, package) },
                                  package: { _, path, _ in counter.packages += 1; if counter.offline { throw URLError(.timedOut) }; FileManager.default.createFile(atPath: path, contents: package) })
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

    // 等待与重试
    let retries = Counter(), (model, _) = make("retries", retries)
    use(model)
    model.start(settling: .seconds(3600))
    func at(_ minutes: Double) async { clock = origin.addingTimeInterval(minutes * 60); await model.tick() }
    await at(1)
    let early = retries.feeds
    around.paused = 1
    await at(2)
    check(early == 0 && retries.feeds == 1 && model.available?.version == "1.1.1" && model.installsItself && retries.packages == 0, "启动两分钟后检查；有已暂停的进程时等候")
    around = .init(occupied: true); await at(3)
    around = .init(working: true); await at(4)
    check(retries.packages == 0 && retries.feeds == 1, "开着窗口或正在备份时等候，其间不重复检查")
    around = .init(); await at(5)
    check(retries.packages == 1 && model.record.failure?.count == 1 && model.record.failure?.reason == .contents && model.problem == .contents && model.phase == .idle && notices.isEmpty, "条件满足后安装；失败时记下原因")
    await at(6); await at(60)
    let soon = retries.packages
    await at(66); await at(600)
    check([soon, retries.packages] == [1, 2], "失败后隔一小时再试，再失败则隔更久")
    let (restarted, _) = make("retries", retries)
    use(restarted); restarted.resume()
    check(restarted.record == model.record && restarted.problem == .contents, "失败的次数与原因在重新启动后仍在")
    notices = []
    await at(66 + 12 * 60); await at(66 + 13 * 60); await at(66 + 200 * 60)
    check(retries.packages == 3 && model.givesUp && !model.installsItself && notices == [.available("1.1.1", manual: true)], "三次失败后不再自动安装，改为提醒一次 \(notices)")
    check(version(app) == "1.1.0" && Files.names(in: folder + "/scratch").isEmpty && !Files.names(in: folder).contains { $0.hasPrefix(".") }, "失败后原有应用不变，不留下临时文件")

    // 断网
    let lost = Counter(), (offline, _) = make("offline", lost)
    use(offline); offline.start(settling: .seconds(3600)); lost.offline = true
    func later(_ minutes: Double) async { clock = origin.addingTimeInterval(minutes * 60); await offline.tick() }
    await later(2); await later(3)
    check(lost.feeds == 1 && offline.problem == nil && offline.record.checked == nil, "定时检查失败时不作声")
    await offline.check()
    check(offline.problem == .network, "手动检查失败时说明原因")
    lost.offline = false; around.occupied = true; await later(40)
    lost.offline = true; around.occupied = false; await later(41); await later(42)
    let first = lost.packages
    await later(72)
    check([first, lost.packages] == [1, 2] && offline.record.failure == nil, "下载中断的稍后再试，不计入失败次数")
    lost.offline = false; around.occupied = true; await later(42 + 6 * 60)
    check(lost.feeds == 4, "此后每六小时检查一次 \(lost.feeds)")

    // 仅提醒、不检查、不能安装
    let reminded = Counter(), (reminder, _) = make("notify", reminded, .notify)
    use(reminder); reminder.start(settling: .seconds(3600)); clock += 120
    hears = false; await reminder.tick(); let silent = notices
    hears = true; await reminder.tick(); await reminder.tick()
    check(silent.isEmpty && notices == [.available("1.1.1", manual: false)] && reminded.packages == 0 && reminder.notes == ["修正若干问题"], "仅提醒时每个版本提醒一次；免打扰时段过后补发")
    let idle = Counter(), (off, _) = make("off", idle, .off)
    use(off); off.start(settling: .seconds(3600)); clock += 86400; await off.tick()
    let unasked = idle.feeds
    await off.check()
    check(unasked == 0 && idle.feeds == 1 && off.available != nil, "关闭后不自动检查，仍可手动检查")
    let own = Counter(), (built, _) = make("built", own, built: true)
    use(built); built.start(settling: .seconds(3600)); clock += 120; await built.tick(); await built.update()
    check(built.obstacle == .built && own.packages == 0 && notices == [.available("1.1.1", manual: true)], "自行构建的应用只提醒，并给出下载页")
    let same = Counter(), (current, _) = make("same", same, latest: "1.1.0")
    use(current); await current.check()
    check(current.available == nil && current.record.checked == origin && current.notes == ["修正若干问题"], "已是最新版本时，仍可看到这一版的更新内容")

    // 手动更新
    let manual = Counter(), (asked, _) = make("manual", manual)
    use(asked); await asked.check()
    around = .init(occupied: true, paused: 2); await asked.update()
    let confirming = asked.confirming
    around.working = true; await asked.update(resuming: true)
    check(confirming && manual.packages == 0 && asked.problem == .busy && asked.record.failure == nil, "手动更新：有已暂停的进程时先确认，正在备份时不进行")

    // 记录中无法识别的项
    write(folder + "/odd.json", "{\"pending\":{\"from\":\"1.1.0\",\"to\":\"1.1.1\",\"folder\":\"/没有\"},\"failure\":{\"version\":\"1.1.1\",\"count\":1,\"last\":0,\"reason\":\"以后才有的\"},\"notes\":7}")
    let (odd, _) = make("odd", Counter())
    use(odd); odd.resume()
    check(odd.record.pending == nil && odd.record.failure?.reason == .launch, "记录中有无法识别的项时，其余的仍然处理")
}

/// 从检查到换入、重新启动与确认，以及新版本不能启动时换回。
@MainActor private func testReplacement() async {
    /// 依次为：换入后的版本、运行的记录、存下的记录、残留的文件夹
    func update(_ name: String, mode: String, silent: Int = 1200, asked: Bool = false) async -> (version: String?, log: [String], record: UpdateModel.Record?, left: [String]) {
        let folder = "\(base)/\(name)", app = folder + "/Sessions Helper.app", package = "\(folder)-new/Sessions Helper.app"
        makeApp(app, "1.1.0", mode: "good")
        makeApp(package, "1.1.1", mode: mode)
        try! fm.createDirectory(atPath: folder + "/scratch", withIntermediateDirectories: true)
        let archive = pack(package, "\(folder)-new.zip"), release = try! UpdateFeed.read(manifest("1.1.1", archive), key: key)
        FakeServer.answers = [UpdateFeed.address.absoluteString: .init(body: manifest("1.1.1", archive)), release.url.absoluteString: .init(body: archive, pieces: 30)]
        let old = Process()
        old.executableURL = URL(fileURLWithPath: "/bin/sleep"); old.arguments = ["60"]
        try! old.run()
        defer { if old.isRunning { old.terminate() } }
        var installer = UpdateInstaller(app: app, scratch: folder + "/scratch")
        // 直接运行可执行文件，不经系统登记
        installer.opener = ["/bin/sh", "-c", "\"$0/Contents/MacOS/SessionHelper\" >/dev/null 2>&1 &"]
        (installer.process, installer.patience) = (old.processIdentifier, (absent: 4, silent: silent))
        let model = UpdateModel(settings: SettingsStore(defaults: nil), current: "1.1.0", installer: installer, source: FakeServer.source, key: key, path: folder + "/update.json")
        var quits = 0, paused = 1
        model.surroundings = { .init(occupied: asked, paused: paused) }
        model.quit = { quits += 1; old.terminate() }
        await model.check()
        if asked { await model.update(resuming: true) } else {
            await model.tick()
            check(quits == 0 && model.installsItself && version(app) == "1.1.0", "有已暂停的进程时不安装")
            paused = 0
            await model.tick()
        }
        check(quits == 1 && version(app) == "1.1.1" && model.record.pending?.to == "1.1.1" && model.phase == .installing, "下载、核对并换入后退出（\(name)）")
        func lines() -> [String] { (try? String(contentsOfFile: folder + "/log", encoding: .utf8))?.split(separator: "\n").map(String.init) ?? [] }
        func left() -> [String] { Files.names(in: folder).filter { $0.hasPrefix(".") } + Files.names(in: folder + "/scratch") }
        for _ in 0..<150 where lines().count < 2 || !left().filter({ $0.hasPrefix(".") }).isEmpty { try? await Task.sleep(for: .milliseconds(200)) }
        // 等假应用写完记录后退出
        try? await Task.sleep(for: .seconds(2))
        return (version(app), lines(), fm.contents(atPath: folder + "/update.json").flatMap { try? JSONDecoder().decode(UpdateModel.Record.self, from: $0) }, left())
    }
    let good = await update("good", mode: "good")
    check(good.version == "1.1.1" && good.log == ["启动 1.1.1", "通知 updated(\"1.1.1\")"] && good.record?.pending == nil && good.record?.updated == nil && good.record?.notes["1.1.1"]?["en"] == ["Fixes"] && good.left.filter { $0.hasPrefix(".") }.isEmpty, "新版本启动后确认并通知，原来的版本随即删除 \(good)")
    let broken = await update("broken", mode: "broken", asked: true)
    check(broken.version == "1.1.0" && broken.log == ["启动 1.1.1", "启动 1.1.0"] && broken.record?.failure.map { [$0.version, String($0.count), $0.reason.rawValue] } == ["1.1.1", "1", "launch"] && broken.record?.pending == nil && broken.record?.updated == nil && broken.left.isEmpty, "新版本启动后随即退出时，换回并打开原来的版本 \(broken)")
    let silent = await update("silent", mode: "silent", silent: 6)
    check(silent.version == "1.1.0" && silent.log == ["启动 1.1.1", "启动 1.1.0"] && silent.record?.failure?.reason == .launch && !Processes.any(under: base), "新版本一直没有动静时结束它并换回 \(silent)")
}

private extension Processes {
    /// 是否仍有从该文件夹运行的进程
    static func any(under folder: String) -> Bool {
        let process = Process(), out = Pipe()
        process.executableURL = URL(fileURLWithPath: "/bin/ps"); process.arguments = ["-axww", "-o", "comm="]; process.standardOutput = out
        try! process.run()
        let text = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        return text.contains(folder + "/")
    }
}
