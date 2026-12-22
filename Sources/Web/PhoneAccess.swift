import CryptoKit
import Foundation
import SystemConfiguration

/// 手机访问：在局域网内以 HTTPS 提供只读的页面，用通行密钥登录。
///
/// 添加手机须在本机上发起：页面凭一次性的口令登记通行密钥，口令十分钟内有效，用后即废。
/// 登录后的凭据只存摘要；移除手机时，其登录同时失效。所有记录存于数据文件夹的 phone.json，仅本用户可读，不随备份与设置导出。
@MainActor
final class PhoneAccess: ObservableObject {
    struct Device: Codable, Identifiable, Equatable {
        var id = UUID()
        var name: String
        /// 登记时本机的主机名；主机名改变后，原有的通行密钥无法使用
        var host: String
        var credential: Passkeys.Credential
        var added: Date
        var lastUsed: Date?
    }

    enum Status: Equatable { case off, starting, running, failed(String) }

    struct Pairing: Equatable {
        var token: String
        var expires: Date
    }

    private struct Login: Codable, Equatable {
        var digest: Data
        var device: UUID
        var since: Date
    }

    private struct Record: Codable {
        /// 通行密钥中的用户标识，随机生成
        var user = PKCS12.random(32)
        var devices: [Device] = []
        var logins: [Login] = []
        /// 按本机名称保存。名称临时改变又改回时沿用原来的，手机不必重新添加
        var certificates: [String: LocalCertificate] = [:]

        init() {}
        /// 逐项读取：某一项缺少或无法识别时，其余的仍然保留
        init(from decoder: Decoder) throws {
            let box = try decoder.container(keyedBy: CodingKeys.self)
            user = (try? box.decode(Data.self, forKey: .user)) ?? user
            devices = (try? box.decode([Device].self, forKey: .devices)) ?? []
            logins = (try? box.decode([Login].self, forKey: .logins)) ?? []
            certificates = (try? box.decode([String: LocalCertificate].self, forKey: .certificates)) ?? [:]
        }
    }

    @Published private(set) var status = Status.off
    @Published private(set) var devices: [Device] = []
    @Published private(set) var pairing: Pairing?
    /// 以不加密的网页提供证书下载的情况
    @Published private(set) var offering = Status.off
    /// 记录未能写入磁盘的原因；此时移除手机等更改在重新启动后会失效
    @Published private(set) var unsaved: String?
    /// 原有的记录已损坏，须重新添加手机
    private(set) var damaged = false
    /// 最近一次添加成功的手机，用于在本机确认
    @Published private(set) var justAdded: Device?

    private let settings: SettingsStore
    private let path: String?
    private let loopback: Bool
    private let files: [String: WebResponse]
    /// 页面文件的摘要
    private let version: String
    private let data: PhoneData
    private var record: Record { didSet { if devices != record.devices { devices = record.devices } } }
    private var server: WebServer?
    private var helper: WebServer?
    private var active: AppSettings.Phone?
    /// 签发随机数所用的密钥，只在内存中；已用过的随机数记到其过期为止
    private let secret = SymmetricKey(size: .bits256)
    private var consumed: [Data: Date] = [:]
    private var leaf: LocalCertificate.Leaf?
    private var attempts: [String: [Date]] = [:]
    private var checked = Date.distantPast
    private var unattended = false
    /// 添加成功后调用
    var onAdded: ((Device) -> Void)?

    /// path 为 nil 时不读写磁盘，loopback 为只在本机内监听，均供测试使用
    init(settings: SettingsStore, data: PhoneData, path: String?, pages: String, loopback: Bool = false) {
        self.loopback = loopback
        self.settings = settings
        self.data = data
        self.path = path
        files = Self.load(pages)
        version = Data(SHA256.hash(data: files.sorted { $0.key < $1.key }.reduce(Data()) { $0 + $1.value.body }).prefix(6)).base64URL
        let stored = path.flatMap { FileManager.default.contents(atPath: $0) }, found = stored.flatMap { try? JSONDecoder().decode(Record.self, from: $0) }
        record = found ?? Record()
        devices = record.devices
        // 文件存在而无法读取：留下原件再重新开始，不直接覆盖
        if found == nil, let path, FileManager.default.fileExists(atPath: path) {
            _ = Darwin.rename(path, path + ".damaged")
            damaged = true
        }
    }

    // MARK: 地址

    /// 本机在局域网中的名称，例如 my-mac.local
    nonisolated static var host: String { ((SCDynamicStoreCopyLocalHostName(nil) as String?) ?? "localhost").lowercased() + ".local" }
    /// 正在使用的名称
    private(set) var host = PhoneAccess.host
    private var port: Int { active?.port ?? settings.value.phone.port }
    private var authority: String { port == 443 ? host : "\(host):\(port)" }
    var address: String { "https://\(authority)" }
    var pairingAddress: String? { pairing.map { "\(address)/#\($0.token)" } }
    /// 证书下载页的端口：紧接在正式端口之后
    var certificateAddress: String { "http://\(host):\(port + 1)" }
    var certificate: LocalCertificate? { record.certificates[host] }

    // MARK: 开关

    /// 按设置启动、停止，或以新的端口、名称、证书重新启动。
    func apply() {
        let wanted = settings.value.phone
        if wanted.enabled, active?.port == wanted.port, status == .running || status == .starting, host == Self.host, let leaf, leaf == certificate?.leaf() { active = wanted; return }
        stop()
        guard wanted.enabled else { return }
        status = .starting
        active = wanted
        host = Self.host
        do {
            if certificate?.leaf() == nil {
                record.certificates[host] = try LocalCertificate(host: host)
                save()
            }
            leaf = certificate?.leaf()
            let server = try WebServer(port: UInt16(wanted.port), identity: certificate!.identity(), loopback: loopback) { [weak self] in await self?.answer($0) ?? .problem(404, "") }
            self.server = server
            server.start { [weak self] problem in
                Task { @MainActor in
                    guard let self, self.server === server else { return }
                    self.status = problem.map { .failed($0) } ?? .running
                }
            }
        } catch { status = .failed(error.localizedDescription) }
    }

    /// 定期核对：本机名称可能因重名等原因由系统更改，证书须适时换用下一张，未能写入的记录再试一次。
    func check() {
        guard active != nil, Date().timeIntervalSince(checked) > 60 else { return }
        checked = Date()
        if unsaved != nil { save() }
        if unattended, let pairing, pairing.expires < Date() { endPairing() }
        apply()
    }

    private func stop() {
        endPairing()
        server?.stop()
        server = nil
        active = nil
        status = .off
    }

    // MARK: 添加手机

    /// 打开“添加手机”时调用，不沿用上一次的结果。
    func prepareToAdd() {
        endPairing()
        justAdded = nil
    }

    func beginPairing(minutes: Int = 10) {
        justAdded = nil
        unattended = false
        pairing = Pairing(token: PKCS12.random(24).base64URL, expires: Date().addingTimeInterval(Double(minutes) * 60))
    }

    /// 由命令行发起：没有窗口可关，到期后自行结束。
    func beginUnattended(minutes: Int) {
        prepareToAdd()
        beginPairing(minutes: minutes)
        unattended = true
        offerCertificate()
    }

    func endPairing() {
        pairing = nil
        stopOffering()
    }

    /// 以不加密的网页提供根证书，只在添加手机期间开放。证书本身是公开的，但途中可能被调包，因此须核对指纹。
    func offerCertificate() {
        guard offering != .running, offering != .starting, let certificate else { return }
        let page = files["/certificate.html"], style = files["/app.css"], theme = data.theme()
        offering = .starting
        do {
            let helper = try WebServer(port: UInt16(clamping: port + 1), identity: nil, loopback: loopback) { request in
                guard request.method != "POST" else { return .problem(405, "") }
                switch request.path {
                case "/": return page ?? .problem(404, "")
                case "/app.css": return style ?? .problem(404, "")
                case "/theme.css": return theme
                case "/SessionHelper.cer": return .init(type: "application/x-x509-ca-cert", headers: ["Content-Disposition": "attachment; filename=\"SessionHelper.cer\"", "Cache-Control": "no-store"], body: certificate.root)
                default: return .problem(404, "")
                }
            }
            self.helper = helper
            helper.start { [weak self] problem in
                Task { @MainActor in
                    guard let self, self.helper === helper else { return }
                    if let problem { self.stopOffering(); self.offering = .failed("端口 \(self.port + 1)：\(problem)") } else { self.offering = .running }
                }
            }
        } catch { offering = .failed(error.localizedDescription) }
    }

    func stopOffering() {
        helper?.stop()
        helper = nil
        offering = .off
    }

    func rename(_ device: Device, to name: String) {
        guard let index = record.devices.firstIndex(where: { $0.id == device.id }), !name.isEmpty else { return }
        record.devices[index].name = String(name.prefix(60))
        save()
    }

    func remove(_ device: Device) {
        record.devices.removeAll { $0.id == device.id }
        record.logins.removeAll { $0.device == device.id }
        if justAdded?.id == device.id { justAdded = nil }
        save()
    }

    func signOutAll() {
        record.logins = []
        save()
    }

    private func save() {
        guard let path, let data = try? JSONEncoder().encode(record) else { return }
        try? FileManager.default.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        let partial = path + ".partial"
        try? FileManager.default.removeItem(atPath: partial)
        // 其中有证书的私钥，自始只允许本用户读取
        let written = FileManager.default.createFile(atPath: partial, contents: data, attributes: [.posixPermissions: 0o600])
        let reason = written && Darwin.rename(partial, path) == 0 ? nil : String(cString: strerror(errno))
        if reason != nil { try? FileManager.default.removeItem(atPath: partial) }
        if unsaved != reason { unsaved = reason }
    }

    // MARK: 应答

    private static let session = "__Host-session"

    func answer(_ request: WebRequest) async -> WebResponse {
        // 只接受以本机名称发来的请求，防止其他网站把自己的域名指向本机
        guard request.headers["host"]?.lowercased() == authority else { return .problem(403, "请使用 \(address) 访问") }
        if request.path.hasPrefix("/api/") {
            if request.method == "POST" {
                guard request.headers["origin"] == address, request.headers["content-type"]?.hasPrefix("application/json") == true else { return .problem(403, "请求来源无效") }
            }
            return await api(request)
        }
        guard request.method != "POST" else { return .problem(405, "") }
        if request.path == "/theme.css" { return data.theme() }
        if request.path.hasPrefix("/icons/") { return data.icon(String(request.path.dropFirst(7))) }
        if request.path == "/certificate.html" { return .problem(404, "") }
        if request.path == "/", var page = files["/index.html"] {
            // 写明所载入的页面与主题的版本，供其日后比较
            page.body = Data(String(decoding: page.body, as: UTF8.self).replacingOccurrences(of: "@page@", with: version).replacingOccurrences(of: "@theme@", with: data.themeMark).utf8)
            return page
        }
        return files[request.path] ?? .problem(404, "没有此页面")
    }

    private func api(_ request: WebRequest) async -> WebResponse {
        let body = (try? JSONSerialization.jsonObject(with: request.body)) as? [String: Any] ?? [:]
        switch (request.method, request.path) {
        case ("GET", "/api/me"):
            return marked(.json(["signedIn": signedIn(request) != nil, "hasDevices": record.devices.contains { $0.host == host }]))
        case ("POST", "/api/pair/start"): return limited(request) { startPairing(body) }
        case ("POST", "/api/pair/finish"): return limited(request) { finishPairing(body, request) }
        case ("POST", "/api/login/start"): return limited(request) { startLogin() }
        case ("POST", "/api/login/finish"): return limited(request) { finishLogin(body, request) }
        case ("POST", "/api/logout"):
            if let digest = digest(request), record.logins.contains(where: { $0.digest == digest }) { record.logins.removeAll { $0.digest == digest }; save() }
            return cookie("", days: 0, .json(["ok": true]))
        default: break
        }
        guard signedIn(request) != nil else { return .problem(401, "请先登录") }
        switch (request.method, request.path) {
        case ("GET", "/api/sessions"): return marked(.json(data.sessions()))
        case ("GET", "/api/performance"): return marked(.json(data.performance()))
        case ("GET", "/api/usage"): return marked(.json(await data.usage(range: request.query["range"] ?? "", metric: request.query["metric"] ?? "")))
        default: return .problem(404, "没有此接口")
        }
    }

    private func marked(_ response: WebResponse) -> WebResponse {
        var response = response
        // 时间另放在此处，使内容未变时正文完全相同，手机不必重画。页面与主题改变后，手机据此重新载入
        response.headers["X-Now"] = String(format: "%.3f", Date().timeIntervalSince1970)
        response.headers["X-Page"] = version
        response.headers["X-Theme"] = data.themeMark
        return response
    }

    /// 登录与登记的请求，每个地址每分钟至多二十次。
    private func limited(_ request: WebRequest, _ work: () -> WebResponse) -> WebResponse {
        let now = Date()
        attempts = attempts.compactMapValues { times in let recent = times.filter { now.timeIntervalSince($0) < 60 }; return recent.isEmpty ? nil : recent }
        guard attempts[request.peer, default: []].count < 20 else { return .problem(429, "尝试过于频繁，请一分钟后再试") }
        attempts[request.peer, default: []].append(now)
        return work()
    }

    private enum Purpose: UInt8 { case register = 1, login = 2 }

    /// 随机数自带用途、期限与签名，签发时不留记录，因此他人大量索取也不会挤掉正在使用的。
    private func challenge(_ purpose: Purpose) -> Data {
        let expires = UInt64(Date().timeIntervalSince1970) + 180
        let body = PKCS12.random(16) + Data([purpose.rawValue]) + withUnsafeBytes(of: expires.bigEndian) { Data($0) }
        return body + Data(HMAC<SHA256>.authenticationCode(for: body, using: secret))
    }

    /// 取出请求中所用的随机数；每个只能用一次。
    private func take(_ clientData: Data, _ purpose: Purpose) throws -> Data {
        guard let object = try? JSONSerialization.jsonObject(with: clientData) as? [String: Any], let value = (object["challenge"] as? String).flatMap(Data.init(base64URL:)), value.count == 57 else { throw Passkeys.Problem.challenge }
        let body = value.prefix(25), now = Date()
        guard HMAC<SHA256>.isValidAuthenticationCode(value.suffix(32), authenticating: body, using: secret), body[body.startIndex + 16] == purpose.rawValue else { throw Passkeys.Problem.challenge }
        let expires = Date(timeIntervalSince1970: Double(body.suffix(8).reduce(UInt64(0)) { $0 << 8 | UInt64($1) }))
        consumed = consumed.filter { $0.value > now }
        guard expires > now, consumed[value] == nil else { throw Passkeys.Problem.challenge }
        consumed[value] = expires
        return value
    }

    // MARK: 登记

    private func accepts(_ body: [String: Any]) -> Bool {
        guard let current = pairing, current.expires > Date(), let token = body["token"] as? String else { return false }
        // 口令有 192 位，无从猜测；不因输错而作废，以免局域网中的他人借此打断添加
        let a = Array(SHA256.hash(data: Data(token.utf8))), b = Array(SHA256.hash(data: Data(current.token.utf8)))
        return zip(a, b).reduce(0) { $0 | ($1.0 ^ $1.1) } == 0
    }

    private func startPairing(_ body: [String: Any]) -> WebResponse {
        guard accepts(body) else { return .problem(403, "二维码已失效，请在 Mac 上重新添加") }
        return .json([
            "challenge": challenge(.register).base64URL,
            "rp": ["id": host, "name": "SessionHelper"],
            "user": ["id": record.user.base64URL, "name": "SessionHelper", "displayName": (SCDynamicStoreCopyComputerName(nil, nil) as String?) ?? host],
            "pubKeyCredParams": [["type": "public-key", "alg": -7]],
            "authenticatorSelection": ["residentKey": "required", "requireResidentKey": true, "userVerification": "required"],
            "excludeCredentials": record.devices.filter { $0.host == host }.map { ["type": "public-key", "id": $0.credential.id.base64URL] },
            "attestation": "none", "timeout": 120_000,
        ])
    }

    private func finishPairing(_ body: [String: Any], _ request: WebRequest) -> WebResponse {
        guard accepts(body) else { return .problem(403, "二维码已失效，请在 Mac 上重新添加") }
        guard let clientData = data(body, "clientData"), let attestation = data(body, "attestation") else { return .problem(400, Passkeys.Problem.malformed.localizedDescription) }
        do {
            let credential = try Passkeys.register(clientData: clientData, attestation: attestation, challenge: take(clientData, .register), origin: address, host: host)
            guard !record.devices.contains(where: { $0.credential.id == credential.id }) else { return .problem(400, "此通行密钥已登记") }
            let device = Device(name: Self.name(request.headers["user-agent"] ?? ""), host: host, credential: credential, added: Date(), lastUsed: Date())
            record.devices.append(device)
            justAdded = device
            endPairing()
            onAdded?(device)
            return signIn(device, request)
        } catch { return .problem(400, error.localizedDescription) }
    }

    /// 由浏览器标识推断的初始名称，可在本机修改
    static func name(_ agent: String) -> String {
        for (mark, name) in [("iPhone", "iPhone"), ("iPad", "iPad"), ("Android", "Android 手机"), ("Macintosh", "Mac"), ("Windows", "Windows 电脑")] where agent.contains(mark) { return name }
        return "手机"
    }

    // MARK: 登录

    private func startLogin() -> WebResponse {
        .json(["challenge": challenge(.login).base64URL, "rpId": host, "userVerification": "required", "timeout": 120_000])
    }

    private func finishLogin(_ body: [String: Any], _ request: WebRequest) -> WebResponse {
        guard let id = data(body, "id"), let clientData = data(body, "clientData"), let authenticator = data(body, "authenticatorData"), let signature = data(body, "signature") else {
            return .problem(400, Passkeys.Problem.malformed.localizedDescription)
        }
        do {
            let challenge = try take(clientData, .login)
            guard let index = record.devices.firstIndex(where: { $0.credential.id == id && $0.host == host }) else { return .problem(401, "此通行密钥未登记或已移除，请在 Mac 上重新添加") }
            record.devices[index].credential.counter = try Passkeys.verify(record.devices[index].credential, clientData: clientData, authenticatorData: authenticator, signature: signature,
                                                                           challenge: challenge, origin: address, host: host)
            record.devices[index].lastUsed = Date()
            return signIn(record.devices[index], request)
        } catch { return .problem(401, error.localizedDescription) }
    }

    private static let loginsPerDevice = 5
    /// 有效期以当前的设置为准：缩短后，早先的登录随之提前失效
    private func isValid(_ login: Login) -> Bool { login.since.addingTimeInterval(Double(settings.value.phone.loginDays) * 86400) > Date() }

    private func signIn(_ device: Device, _ request: WebRequest) -> WebResponse {
        let token = PKCS12.random(32).base64URL, old = digest(request)
        // 去掉过期的、由此次取代的，以及同一手机较早的
        record.logins.removeAll { !isValid($0) || $0.digest == old }
        for extra in record.logins.filter({ $0.device == device.id }).sorted(by: { $0.since > $1.since }).dropFirst(Self.loginsPerDevice - 1) { record.logins.removeAll { $0 == extra } }
        record.logins.append(Login(digest: Data(SHA256.hash(data: Data(token.utf8))), device: device.id, since: Date()))
        save()
        // 有效与否由本机判断；浏览器一律保存到其允许的上限，以便延长有效期后仍然可用
        return cookie(token, days: 400, .json(["ok": true]))
    }

    private func cookie(_ value: String, days: Int, _ response: WebResponse) -> WebResponse {
        var response = response
        response.headers["Set-Cookie"] = "\(Self.session)=\(value); Path=/; Max-Age=\(days * 86400); Secure; HttpOnly; SameSite=Strict"
        return response
    }

    private func digest(_ request: WebRequest) -> Data? { request.cookies[Self.session].map { Data(SHA256.hash(data: Data($0.utf8))) } }

    private func signedIn(_ request: WebRequest) -> Device? {
        guard let digest = digest(request), let login = record.logins.first(where: { $0.digest == digest }), isValid(login) else { return nil }
        return record.devices.first { $0.id == login.device && $0.host == host }
    }

    private func data(_ body: [String: Any], _ key: String) -> Data? { (body[key] as? String).flatMap(Data.init(base64URL:)) }

    // MARK: 页面文件

    /// 启动时一次读入；只提供清单中的文件，请求的路径从不用于访问磁盘。
    private static func load(_ folder: String) -> [String: WebResponse] {
        let policy = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
        let types = ["index.html": "text/html", "certificate.html": "text/html", "app.css": "text/css", "app.js": "text/javascript", "manifest.webmanifest": "application/manifest+json", "icon-180.png": "image/png", "icon-512.png": "image/png"]
        return Dictionary(uniqueKeysWithValues: types.compactMap { name, type in
            FileManager.default.contents(atPath: "\(folder)/\(name)").map { data in
                ("/" + name, WebResponse(type: type, headers: ["Cache-Control": "no-cache", "Content-Security-Policy": policy, "X-Frame-Options": "DENY"], body: data))
            }
        })
    }

    /// 应用包内的页面文件夹
    static var pages: String { ProcessInfo.processInfo.environment["SESSIONHELPER_PHONE_PAGES"] ?? (Bundle.main.resourcePath ?? "") + "/phone" }
}
