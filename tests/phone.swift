import CryptoKit
import Foundation
@testable import SessionHelper

/// 本机回环上的测试端口，随进程不同，几处同时测试时不会冲突
let testPort = 20000 + Int(getpid()) % 9000 * 3

/// 软件模拟的认证器：按 WebAuthn 的格式给出登记与登录的数据，可逐项造假。
struct Authenticator {
    let key = P256.Signing.PrivateKey()
    let id = PKCS12.random(20)
    var counter: UInt32 = 0

    static func client(_ type: String, _ challenge: String, _ origin: String, cross: Bool = false) -> Data {
        try! JSONSerialization.data(withJSONObject: ["type": type, "challenge": challenge, "origin": origin, "crossOrigin": cross])
    }
    func data(host: String, flags: UInt8, attested: Bool, algorithm: UInt8 = 0x26) -> Data {
        var out = Data(SHA256.hash(data: Data(host.utf8)))
        out.append(flags | (attested ? 0x40 : 0))
        out += withUnsafeBytes(of: counter.bigEndian) { Data($0) }
        guard attested else { return out }
        let point = key.publicKey.rawRepresentation
        out += Data(count: 16)
        out += [0, UInt8(id.count)]
        out += id
        // {1: 2, 3: -7, -1: 1, -2: x, -3: y}
        out += Data([0xa5, 0x01, 0x02, 0x03, algorithm, 0x20, 0x01, 0x21, 0x58, 0x20])
        out += point.prefix(32)
        out += Data([0x22, 0x58, 0x20])
        out += point.suffix(32)
        return out
    }
    static func attestation(_ data: Data) -> Data {
        // {"fmt": "none", "attStmt": {}, "authData": …}
        var out = Data([0xa3, 0x63])
        for piece in [Data("fmt".utf8), Data([0x64]), Data("none".utf8), Data([0x67]), Data("attStmt".utf8), Data([0xa0, 0x68]), Data("authData".utf8), Data([0x58, UInt8(data.count)]), data] { out += piece }
        return out
    }
    func sign(_ data: Data, _ client: Data) -> Data { try! key.signature(for: data + Data(SHA256.hash(data: client))).derRepresentation }
}

/// 依次发出各段，读到对方断开或不再有数据为止
private func talk(_ parts: [String], pause: UInt32 = 0, wait: Int = 1, close early: Bool = false) -> String {
    let handle = socket(AF_INET, SOCK_STREAM, 0)
    defer { close(handle) }
    var address = sockaddr_in(), limit = timeval(tv_sec: wait, tv_usec: 0), on: Int32 = 1
    address.sin_family = sa_family_t(AF_INET); address.sin_port = in_port_t(testPort + 1).bigEndian; address.sin_addr.s_addr = inet_addr("127.0.0.1")
    setsockopt(handle, SOL_SOCKET, SO_RCVTIMEO, &limit, socklen_t(MemoryLayout<timeval>.size)); setsockopt(handle, SOL_SOCKET, SO_NOSIGPIPE, &on, 4)
    _ = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(handle, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) } }
    for part in parts { _ = part.withCString { Darwin.send(handle, $0, strlen($0), 0) }; if pause > 0 { usleep(pause) } }
    if early { return "" }
    var out = Data(), chunk = [UInt8](repeating: 0, count: 65536)
    while case let count = recv(handle, &chunk, chunk.count, 0), count > 0 { out.append(contentsOf: chunk[..<count]) }
    return String(data: out, encoding: .utf8) ?? ""
}

@MainActor
func phoneTests() async {
    let host = "test-mac.local", origin = "https://test-mac.local:8443"

    // 证书：以系统自己的规则核对
    let certificate = try! LocalCertificate(host: host), root = SecCertificateCreateWithData(nil, certificate.root as CFData)!, leaves = certificate.leaves.map { SecCertificateCreateWithData(nil, $0.data as CFData)! }
    func trusted(_ name: String, at date: Date = Date()) -> Bool {
        var trust: SecTrust?
        let leaf = leaves[certificate.leaf(at: date).flatMap { certificate.leaves.firstIndex(of: $0) } ?? leaves.count - 1]
        SecTrustCreateWithCertificates([leaf] as CFArray, SecPolicyCreateSSL(true, name as CFString), &trust)
        SecTrustSetAnchorCertificates(trust!, [root] as CFArray)
        SecTrustSetVerifyDate(trust!, date as CFDate)
        return SecTrustEvaluateWithError(trust!, nil)
    }
    let years = stride(from: 0.0, to: 3800, by: 95).map { Date().addingTimeInterval($0 * 86400) }
    check(trusted(host) && !trusted("example.com") && years.allSatisfy { trusted(host, at: $0) } && certificate.leaf(at: Date().addingTimeInterval(3900 * 86400)) == nil, "证书仅对本机的名称有效；各张前后衔接，十年内不需重新信任")
    check((try? certificate.identity()) != nil && (try? certificate.identity(at: Date().addingTimeInterval(2000 * 86400))) != nil && certificate.leaves.allSatisfy { $0.ends.timeIntervalSince($0.starts) <= 825 * 86400 }, "证书可供系统的 TLS 使用，每张的有效期不超过 825 天")
    check(try! LocalCertificate(host: host).root != certificate.root, "每次生成的根证书各不相同")
    check(DER.integer(0) == Data([2, 1, 0]) && DER.integer(200) == Data([2, 2, 0, 200]) && DER.integer(Data([0, 0, 0x7f])) == Data([2, 1, 0x7f]) && DER.node(4, Data(count: 300)).prefix(4) == Data([4, 0x82, 1, 44])
        && DER.oid("1.2.840.113549") == Data([6, 6, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d]), "DER 的整数、长度与对象标识")

    // CBOR
    func cbor(_ bytes: [UInt8]) -> CBOR.Value? { var reader = CBOR(Data(bytes)); return try? reader.read() }
    check(cbor([0x18, 0x64]) == .integer(100) && cbor([0x39, 0x01, 0x00]) == .integer(-257) && cbor([0x82, 0x01, 0x41, 0xff]) == .array([.integer(1), .bytes(Data([0xff]))]) && cbor([0xa1, 0x61, 0x61, 0xf5]) == .map([.text("a"): .simple(21)]), "CBOR 的读取")
    check([[], [0x18], [0x5b, 255, 255, 255, 255, 255, 255, 255, 255], [0x9a, 0xff, 0xff, 0xff, 0xff], [0xa2, 1, 1, 1, 1], [0x5f, 0x41, 0], [UInt8](repeating: 0x81, count: 40) + [0], [0x62, 0xff, 0xfe], [0xc0, 0]].allSatisfy { cbor($0) == nil },
          "CBOR 残缺、过长、键重复或嵌套过深时一律拒绝")

    // 通行密钥
    var device = Authenticator()
    let challenge = PKCS12.random(32)
    func register(_ type: String = "webauthn.create", _ given: Data? = nil, _ from: String? = nil, _ to: String? = nil, flags: UInt8 = 0x05, algorithm: UInt8 = 0x26, cross: Bool = false) -> Result<Passkeys.Credential, Error> {
        Result { try Passkeys.register(clientData: Authenticator.client(type, (given ?? challenge).base64URL, from ?? origin, cross: cross), attestation: Authenticator.attestation(device.data(host: to ?? host, flags: flags, attested: true, algorithm: algorithm)), challenge: challenge, origin: origin, host: host) }
    }
    func problem<T>(_ result: Result<T, Error>) -> Passkeys.Problem? { if case .failure(let error) = result { return error as? Passkeys.Problem }; return nil }
    let made = try? register().get()
    check(made?.id == device.id && made?.key == device.key.publicKey.rawRepresentation && made?.synced == false, "登记时取得标识与公钥")
    check(problem(register("webauthn.get")) == .malformed && problem(register("webauthn.create", PKCS12.random(32))) == .challenge && problem(register("webauthn.create", nil, "https://evil.example")) == .origin
        && problem(register(cross: true)) == .origin && problem(register("webauthn.create", nil, nil, "other.local")) == .relyingParty && problem(register(flags: 0x01)) == .notVerified && problem(register(flags: 0x04)) == .notVerified && problem(register(algorithm: 0x27)) == .unsupportedKey, "登记的类型、随机数、来源、主机名、身份验证或密钥类型不符时拒绝")
    func login(_ credential: Passkeys.Credential, _ given: Data? = nil, _ from: String? = nil, _ to: String? = nil, flags: UInt8 = 0x05, tamper: Bool = false, signer: Authenticator? = nil) -> Result<UInt32, Error> {
        let client = Authenticator.client("webauthn.get", (given ?? challenge).base64URL, from ?? origin), data = device.data(host: to ?? host, flags: flags, attested: false)
        var signature = (signer ?? device).sign(data, client)
        if tamper { signature[signature.count - 1] ^= 1 }
        return Result { try Passkeys.verify(credential, clientData: client, authenticatorData: data, signature: signature, challenge: challenge, origin: origin, host: host) }
    }
    var credential = made!
    check((try? login(credential).get()) == 0, "以通行密钥登录")
    check(problem(login(credential, PKCS12.random(32))) == .challenge && problem(login(credential, nil, "https://test-mac.local")) == .origin && problem(login(credential, nil, nil, "x.local")) == .relyingParty && problem(login(credential, flags: 0x01)) == .notVerified
        && problem(login(credential, tamper: true)) == .signature && problem(login(credential, signer: Authenticator())) == .signature, "登录的随机数、来源、主机名、身份验证或签名不符时拒绝")
    credential.counter = 5
    device.counter = 5; let same = problem(login(credential)); device.counter = 6; let next = try? login(credential).get(); device.counter = 0; let zero = problem(login(credential))
    check(same == .counter && next == 6 && zero == .counter, "计数没有增加时视为密钥已被复制")

    // 完整流程：直接交付请求，不经网络
    let folder = NSTemporaryDirectory() + "phone-\(UUID().uuidString)", path = folder + "/phone.json"
    defer { try? FileManager.default.removeItem(atPath: folder) }
    let settings = SettingsStore(defaults: nil), store = UsageStore(client: UsageClient(backend: DemoBackend())), monitor = DemoPerformance.model(settings), data = PhoneData(settings: settings, store: store, monitor: monitor)
    data.receive(DemoSessions.snapshot())
    settings.value.phone.enabled = true
    settings.value.phone.port = testPort
    func access() async -> PhoneAccess {
        let access = PhoneAccess(settings: settings, data: data, path: path, pages: (#filePath as NSString).deletingLastPathComponent + "/../phone", loopback: true)
        access.apply()
        for _ in 0..<60 where access.status != .running { try? await Task.sleep(for: .milliseconds(50)) }
        return access
    }
    let phone = await access()
    check(phone.status == .running, "开启后开始监听")
    let authority = String(phone.address.dropFirst(8))
    var peer = "192.168.1.2"
    func send(_ method: String, _ path: String, _ body: [String: Any]? = nil, cookie: String? = nil, headers: [String: String] = [:]) async -> (status: Int, body: [String: Any], cookie: String?) {
        let parts = URLComponents(string: "http://x" + path)!
        var all = ["host": authority, "origin": phone.address, "content-type": "application/json", "user-agent": "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0)"]
        if let cookie { all["cookie"] = "__Host-session=\(cookie)" }
        all.merge(headers) { $1 }
        let response = await phone.answer(WebRequest(method: method, path: parts.path, query: Dictionary(uniqueKeysWithValues: (parts.queryItems ?? []).map { ($0.name, $0.value ?? "") }), headers: all, body: body.map { try! JSONSerialization.data(withJSONObject: $0) } ?? Data(), peer: peer))
        let given = response.headers["Set-Cookie"].flatMap { $0.split(separator: ";").first }.map { String($0.dropFirst("__Host-session=".count)) }
        return (response.status, (try? JSONSerialization.jsonObject(with: response.body)) as? [String: Any] ?? [:], given)
    }
    let closed = await [send("GET", "/api/sessions"), send("GET", "/api/performance"), send("GET", "/api/usage?range=week"), send("GET", "/api/sessions", cookie: "abc")].map(\.status)
    let wrongHost = await send("GET", "/", headers: ["host": "evil.example"]).status, wrongOrigin = await send("POST", "/api/login/start", [:], headers: ["origin": "https://evil.example"]).status, form = await send("POST", "/api/login/start", [:], headers: ["content-type": "text/plain"]).status
    check(closed == [401, 401, 401, 401] && wrongHost == 403 && wrongOrigin == 403 && form == 403, "未登录时不提供任何数据；主机名、来源或内容类型不符时拒绝")
    let hidden = await [send("GET", "/../../etc/passwd"), send("GET", "/phone.json"), send("GET", "/certificate.html"), send("GET", "/icons/../app.js"), send("GET", "/api/nothing")].map(\.status)
    check(hidden == [404, 404, 404, 401, 401], "只提供清单中的文件")

    // 页面中对本机的称呼由此给出，页面自身不写明是什么电脑
    func strings(_ language: String) async -> String { String(decoding: await phone.answer(WebRequest(method: "GET", path: "/strings.js", query: [:], headers: ["host": authority, "accept-language": language], body: Data(), peer: peer)).body, as: UTF8.self) }
    let pages = (#filePath as NSString).deletingLastPathComponent + "/../phone", chinese = await strings("zh-CN"), english = await strings("en-US")
    let named = ["certificate.html", "certificate.en.html", "app.js", "push.js", "en.json"].filter { name in
        let text = (try? String(contentsOfFile: "\(pages)/\(name)", encoding: .utf8)) ?? ""
        return !text.contains(name.hasPrefix("certificate") ? "@device@" : "{device}") || text.split(separator: "\n").contains { !$0.contains("//") && $0.contains("Mac ") }
    }
    check(chinese.hasPrefix("window.DEVICE = \"Mac\";\nwindow.STRINGS = {};") && english.hasPrefix("window.DEVICE = \"the Mac\";\nwindow.STRINGS = {") && named.isEmpty, "手机页面对本机的称呼由接口给出 \(named)")

    let early = await send("POST", "/api/pair/start", ["token": "abc"]).status
    phone.beginPairing()
    // 手机浏览器为英文时，应答用英文；由此在 Mac 上引起的改动与通知仍用 Mac 的语言
    let foreign = ["accept-language": "en-US,en;q=0.9"]
    var spoken: [Language] = []
    phone.onAdded = { _ in spoken.append(.current) }
    let token = phone.pairing!.token, mobile = Authenticator(), hostName = phone.host
    func finish(_ token: String, _ key: Authenticator) async -> (status: Int, body: [String: Any], cookie: String?) {
        let options = await send("POST", "/api/pair/start", ["token": token])
        guard let challenge = options.body["challenge"] as? String else { return options }
        let client = Authenticator.client("webauthn.create", challenge, phone.address), data = key.data(host: hostName, flags: 0x05, attested: true)
        return await send("POST", "/api/pair/finish", ["token": token, "clientData": client.base64URL, "attestation": Authenticator.attestation(data).base64URL], headers: foreign.merging(["user-agent": "Mozilla/5.0 (Linux; Android 17)"]) { $1 })
    }
    let wrong = await finish("不对", mobile).status, added = await finish(token, mobile), again = await finish(token, Authenticator()).status
    check(early == 403 && wrong == 403 && added.status == 200 && again == 403 && phone.devices.map(\.name) == ["Android 手机"] && phone.pairing == nil && phone.justAdded?.name == "Android 手机", "口令只能使用一次，登记后即登录")
    let sessions = await send("GET", "/api/sessions", cookie: added.cookie), usage = await send("GET", "/api/usage?range=week&metric=cost", cookie: added.cookie), load = await send("GET", "/api/performance", cookie: added.cookie)
    check(sessions.body["agents"] as? Int == 8 && (sessions.body["sessions"] as? [Any])?.count == 5 && (usage.body["bars"] as? [Any])?.count == 7 && (usage.body["models"] as? [Any])?.count == 5 && (load.body["rows"] as? [Any])?.count == 4, "登录后可查看会话、用量与性能")

    let changes = settings.$value.dropFirst().sink { _ in spoken.append(.current) }
    let translated = await send("GET", "/api/settings", cookie: added.cookie, headers: foreign), changed = await send("POST", "/api/settings", ["path": "alerts.waitingDelay", "value": 9], cookie: added.cookie, headers: foreign)
    changes.cancel()
    check((translated.body["sections"] as? [[String: Any]])?.first?["title"] as? String == "Appearance" && changed.status == 200 && settings.value.alerts.waitingDelay == 9 && spoken == [.chinese, .chinese], "手机用英文时，Mac 上的通知与后台任务不随之改变 \(spoken)")
    settings.value.appearance.icons["claude"] = ToolIcons.builtIn
    let bare = await send("GET", "/icons/claude").status, dressed = await send("GET", "/icons/claude", cookie: added.cookie).status
    check(bare == 401 && dressed == 200, "登录后才提供图标，其中可能有自选的图片")

    func enter(_ key: Authenticator, reuse: String? = nil) async -> (status: Int, cookie: String?, challenge: String) {
        var challenge = reuse
        if challenge == nil { challenge = await send("POST", "/api/login/start", [:]).body["challenge"] as? String }
        let client = Authenticator.client("webauthn.get", challenge ?? "", phone.address), data = key.data(host: hostName, flags: 0x05, attested: false)
        let result = await send("POST", "/api/login/finish", ["id": key.id.base64URL, "clientData": client.base64URL, "authenticatorData": data.base64URL, "signature": key.sign(data, client).base64URL])
        return (result.status, result.cookie, challenge ?? "")
    }
    let entered = await enter(mobile), replayed = await enter(mobile, reuse: entered.challenge), stranger = await enter(Authenticator())
    check(entered.status == 200 && entered.cookie != added.cookie && replayed.status == 401 && stranger.status == 401, "同一次登录请求不能重放，未登记的通行密钥不能登录")
    let text = String(data: FileManager.default.contents(atPath: path)!, encoding: .utf8)!, mode = (try? FileManager.default.attributesOfItem(atPath: path)[.posixPermissions]) as? Int
    check(!text.contains(entered.cookie!) && mode == 0o600, "登录凭据只存摘要，记录文件仅本人可读")

    let stamp = { (try? FileManager.default.attributesOfItem(atPath: path)[.modificationDate]) as? Date }, before = stamp()
    try? await Task.sleep(for: .milliseconds(20))
    for _ in 0..<3 { _ = await send("POST", "/api/logout", [:], cookie: "编造") }
    check(stamp() == before, "未登录者请求退出时不写磁盘")
    _ = await send("POST", "/api/logout", [:], cookie: added.cookie)
    let left = await send("GET", "/api/sessions", cookie: added.cookie).status, other = await send("GET", "/api/sessions", cookie: entered.cookie).status
    check(left == 401 && other == 200, "退出只影响当前的登录")
    peer = "192.168.1.9"
    var codes: [Int] = []
    for _ in 0..<22 { codes.append(await send("POST", "/api/login/start", [:]).status) }
    peer = "192.168.1.2"
    let unaffected = await send("POST", "/api/login/start", [:]).status
    check(codes.prefix(20).allSatisfy { $0 == 200 } && codes.suffix(2).allSatisfy { $0 == 429 } && unaffected == 200, "同一地址尝试过于频繁时限制，不影响其他手机")
    // 他人大量索取随机数，不影响正在登录的手机
    let mine = await send("POST", "/api/login/start", [:]).body["challenge"] as? String
    for address in 20..<30 { peer = "192.168.1.\(address)"; for _ in 0..<15 { _ = await send("POST", "/api/login/start", [:]) } }
    peer = "192.168.1.3"
    let steady = await enter(mobile, reuse: mine).status
    let forged = await enter(mobile, reuse: PKCS12.random(57).base64URL).status
    check(steady == 200 && forged == 401, "他人大量请求登录，不影响正在登录的手机；自造的随机数无效")
    phone.beginPairing()
    peer = "192.168.1.10"
    for _ in 0..<5 { _ = await send("POST", "/api/pair/start", ["token": "猜测"]) }
    check(phone.pairing != nil, "他人输错口令，不影响正在进行的添加")

    // 经网络访问一次，核对加密与持续连接
    final class Pin: NSObject, URLSessionDelegate {
        let root: SecCertificate, name: String
        init(_ root: SecCertificate, _ name: String) { (self.root, self.name) = (root, name) }
        func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
            guard let trust = challenge.protectionSpace.serverTrust else { return (.cancelAuthenticationChallenge, nil) }
            SecTrustSetPolicies(trust, SecPolicyCreateSSL(true, name as CFString))
            SecTrustSetAnchorCertificates(trust, [root] as CFArray)
            return SecTrustEvaluateWithError(trust, nil) ? (.useCredential, URLCredential(trust: trust)) : (.cancelAuthenticationChallenge, nil)
        }
    }
    let network = URLSession(configuration: .ephemeral, delegate: Pin(SecCertificateCreateWithData(nil, phone.certificate!.root as CFData)!, hostName), delegateQueue: nil)
    func fetch(_ path: String, _ host: String? = nil) async -> (Int, Data, [AnyHashable: Any])? {
        var request = URLRequest(url: URL(string: "https://127.0.0.1:\(testPort)\(path)")!, timeoutInterval: 5)
        request.setValue(host ?? authority, forHTTPHeaderField: "Host")
        guard let (data, response) = try? await network.data(for: request), let http = response as? HTTPURLResponse else { return nil }
        return (http.statusCode, data, http.allHeaderFields)
    }
    let index = await fetch("/"), script = await fetch("/app.js"), theme = await fetch("/theme.css"), refused = await fetch("/api/sessions")
    check(index?.0 == 200 && (index?.2["Content-Security-Policy"] as? String)?.contains("default-src 'none'") == true && script?.0 == 200 && String(data: theme?.1 ?? Data(), encoding: .utf8)?.contains("--accent:#") == true && refused?.0 == 401, "以 HTTPS 提供页面，证书通过核对")
    let picture = await fetch("/apple-touch-icon.png")?.1 ?? Data(), html = String(data: index?.1 ?? Data(), encoding: .utf8) ?? ""
    check(picture.starts(with: [0x89, 0x50, 0x4E, 0x47]) && html.contains("<link rel=\"apple-touch-icon\" sizes=\"180x180\" href=\"data:image/png;base64,\(picture.base64EncodedString())\">") && !html.contains("@icon@"), "主屏幕图标写在页面中，不必另行下载")
    check(WebServer.isLocal("192.168.3.4") && WebServer.isLocal("10.0.0.1") && WebServer.isLocal("172.31.0.1") && !WebServer.isLocal("172.32.0.1") && !WebServer.isLocal("8.8.8.8") && !WebServer.isLocal("100.64.0.1") && !WebServer.isLocal("1.2.3"), "只接受局域网的地址")

    // 不守规矩的连接
    let raw = try! WebServer(port: UInt16(testPort + 1), identity: nil, loopback: true) { request in
        if request.path == "/slow" { try? await Task.sleep(for: .seconds(3)) }
        return .init(type: "text/plain", body: Data("\(request.method) \(request.path) \(request.body.count)|".utf8))
    }
    raw.start { _ in }
    try? await Task.sleep(for: .milliseconds(200))
    let get = "GET /a HTTP/1.1\r\nHost: x\r\n\r\n", answers = await Task.detached { () -> [String] in
        [talk([get + "POST /b HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabc" + "HEAD /c HTTP/1.1\r\nConnection: close\r\n\r\n"]), talk(get.map(String.init) + ["GET /z HTTP/1.1\r\nConnection: close\r\n\r\n"], pause: 500),
         talk(["GET /a HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n"]), talk(["POST /a HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"]), talk(["POST /a HTTP/1.1\r\nContent-Length: +5\r\n\r\n"]), talk(["POST /a HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n"]),
         talk([String(repeating: "x", count: 20000)]), talk(["GET / HTTP/1.1\r\n" + String(repeating: "a: b\r\n", count: 200) + "\r\n"]), talk(["GET http://evil/ HTTP/1.1\r\n\r\n"])]
    }.value
    check(answers[0].contains("GET /a 0|") && answers[0].contains("POST /b 3|") && !answers[0].contains("HEAD /c") && answers[0].components(separatedBy: "200 OK").count == 4 && answers[1].contains("GET /a 0|") && answers[1].contains("GET /z 0|"), "接连发来与逐字节发来的请求都能处理")
    check(answers[2].contains("400") && answers[3].contains("411") && answers[4].contains("400") && answers[5].contains("413") && answers[6].contains("431") && answers[7].contains("400") && answers[8].contains("400"), "含义不明或过大的请求一律拒绝")
    let abandoned = await Task.detached { () -> String in
        for _ in 0..<24 { _ = talk(["GET /slow HTTP/1.1\r\n\r\n"], pause: 5000, close: true) }
        usleep(200_000)
        return talk([get])
    }.value
    check(abandoned.contains("GET /a 0|"), "对方已断开的请求不再占用连接")
    try? await Task.sleep(for: .seconds(3))
    let crowded = await Task.detached { () -> [String] in
        // 占满同一地址的连接而不发送任何内容，之后的仍应得到答复；浏览器取主屏幕图标时会另开一组连接
        var address = sockaddr_in(); address.sin_family = sa_family_t(AF_INET); address.sin_port = in_port_t(testPort + 1).bigEndian; address.sin_addr.s_addr = inet_addr("127.0.0.1")
        let idle = (0..<24).map { _ -> Int32 in
            let handle = socket(AF_INET, SOCK_STREAM, 0)
            _ = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(handle, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) } }
            return handle
        }
        defer { idle.forEach { close($0) } }
        usleep(200_000)
        return (0..<4).map { _ in talk([get]) }
    }.value
    check(crowded.allSatisfy { $0.contains("GET /a 0|") }, "同一地址的连接已满时，新的连接仍得到答复")
    try? await Task.sleep(for: .seconds(4))
    let flood = await Task.detached { talk([String(repeating: get, count: 400)], wait: 1) }.value
    check(flood.components(separatedBy: "200 OK").count > 100 && flood.contains("429") && flood.components(separatedBy: "200 OK").count < 260, "同一地址的请求过于频繁时限制")
    try? await Task.sleep(for: .seconds(4))
    let latin = await Task.detached { () -> String in
        let handle = socket(AF_INET, SOCK_STREAM, 0); defer { close(handle) }
        var address = sockaddr_in(), limit = timeval(tv_sec: 1, tv_usec: 0)
        address.sin_family = sa_family_t(AF_INET); address.sin_port = in_port_t(testPort + 1).bigEndian; address.sin_addr.s_addr = inet_addr("127.0.0.1")
        setsockopt(handle, SOL_SOCKET, SO_RCVTIMEO, &limit, socklen_t(MemoryLayout<timeval>.size))
        _ = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(handle, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) } }
        let bytes = Array("GET /a HTTP/1.1\r\nX: ".utf8) + [0xE9] + Array("\r\n\r\n".utf8)
        _ = bytes.withUnsafeBytes { Darwin.send(handle, $0.baseAddress!, bytes.count, 0) }
        var chunk = [UInt8](repeating: 0, count: 4096)
        let count = recv(handle, &chunk, chunk.count, 0)
        return count > 0 ? String(decoding: chunk[..<count], as: UTF8.self) : ""
    }.value
    check(latin.contains("400"), "请求头不是有效的文字时立即答复")
    try? await Task.sleep(for: .seconds(1))
    let used = clock()
    _ = await Task.detached { talk(["POST /a HTTP/1.1\r\n" + (0..<70).map { "h\($0): \(String(repeating: "v", count: 180))\r\n" }.joined() + "Content-Length: 60000\r\n\r\n"] + [String](repeating: "a", count: 3000), pause: 200) }.value
    check(Double(clock() - used) / Double(CLOCKS_PER_SEC) < 1, "逐字节发送正文时不反复解析请求头")
    raw.stop()

    // 重新启动后仍保持登录；移除手机后立即失效
    settings.value.phone.enabled = false
    phone.apply()
    check(phone.status == .off, "关闭后停止监听")
    settings.value.phone.enabled = true
    let restarted = await access()
    func ask() async -> Int { await restarted.answer(WebRequest(method: "GET", path: "/api/sessions", query: [:], headers: ["host": authority, "cookie": "__Host-session=\(entered.cookie!)"], body: Data(), peer: peer)).status }
    let kept = await ask()
    restarted.remove(restarted.devices[0])
    let removed = await ask()
    check(restarted.status == .running && restarted.certificate == phone.certificate && kept == 200 && removed == 401, "重新启动后仍保持登录，移除手机后立即失效")
    // 缩短有效期后，早先的登录提前失效；端口被占用时能说明，空出后可重试
    restarted.beginPairing()
    let holder = try! WebServer(port: UInt16(testPort + 1), identity: nil, loopback: true) { _ in .init() }
    holder.start { _ in }
    try? await Task.sleep(for: .milliseconds(200))
    restarted.offerCertificate()
    for _ in 0..<40 where restarted.offering == .starting { try? await Task.sleep(for: .milliseconds(50)) }
    var refusal = false
    if case .failed(let reason) = restarted.offering { refusal = reason.contains("\(testPort + 1)") }
    holder.stop()
    try? await Task.sleep(for: .milliseconds(300))
    restarted.offerCertificate()
    for _ in 0..<40 where restarted.offering != .running { try? await Task.sleep(for: .milliseconds(50)) }
    check(refusal && restarted.offering == .running, "证书下载的端口被占用时说明原因，空出后可重试")
    settings.value.phone.enabled = false
    restarted.apply()
    let wide = AppSettings.merge(Data("{\"phone\":{\"port\":65535,\"loginDays\":0}}".utf8))
    check(wide?.phone.port == 65534 && wide?.phone.loginDays == 1, "导入的端口与有效期限制在可用的范围内")

    // 记录损坏或缺少某项时，不直接覆盖
    var stored = try! JSONSerialization.jsonObject(with: FileManager.default.contents(atPath: path)!) as! [String: Any]
    let whole = stored
    stored["user"] = nil; stored["later"] = 1
    func reopen(_ content: Data) -> PhoneAccess {
        try! content.write(to: URL(fileURLWithPath: path))
        return PhoneAccess(settings: SettingsStore(defaults: nil), data: data, path: path, pages: "", loopback: true)
    }
    let partial = reopen(try! JSONSerialization.data(withJSONObject: stored)), text2 = try! JSONSerialization.data(withJSONObject: whole), broken = reopen(text2.dropLast(5))
    check(partial.certificate == phone.certificate && !partial.damaged && broken.damaged && broken.devices.isEmpty && FileManager.default.contents(atPath: path + ".damaged") == text2.dropLast(5), "记录缺少某项时保留其余的；损坏时留下原件")

    // 主题的颜色由用户填写，不得借此写入其他样式
    settings.value.appearance.themes = [Theme(id: "x", name: "x", light: Theme.builtIn[0].light, dark: Theme.builtIn[0].dark)]
    settings.value.appearance.themes[0].light.ground = "red;}body{display:none"
    settings.value.appearance.theme = "x"
    check(!String(data: data.theme().body, encoding: .utf8)!.contains("display"), "主题中无效的颜色不会写入网页样式")
}
