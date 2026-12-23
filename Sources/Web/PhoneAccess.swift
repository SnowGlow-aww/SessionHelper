import CryptoKit
import Foundation
import OSLog
import SystemConfiguration

/// 手机访问：在局域网内以 HTTPS 提供页面，用通行密钥登录；另把 Mac 上的通知转发给手机。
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
        /// 接收通知的订阅。通行密钥可能同步到数台设备，因此可有多个
        var push: [WebPush.Subscription]?
        var receives: Bool { push?.isEmpty == false }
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
        /// 向推送服务表明身份的私钥，首次需要时生成
        var vapid: Data?

        init() {}
        /// 逐项读取：某一项缺少或无法识别时，其余的仍然保留
        init(from decoder: Decoder) throws {
            let box = try decoder.container(keyedBy: CodingKeys.self)
            user = (try? box.decode(Data.self, forKey: .user)) ?? user
            devices = (try? box.decode([Device].self, forKey: .devices)) ?? []
            logins = (try? box.decode([Login].self, forKey: .logins)) ?? []
            certificates = (try? box.decode([String: LocalCertificate].self, forKey: .certificates)) ?? [:]
            vapid = try? box.decode(Data.self, forKey: .vapid)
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
    private var identity: WebPush.Identity?
    /// 正在发送的通知中，每部手机每一类最近的一条
    private var latest: [String: UUID] = [:]
    /// 添加成功后调用
    var onAdded: ((Device) -> Void)?
    /// 用户是否已离开 Mac、向推送服务发送、重试前的等待，测试时替换
    var isAway: () -> Bool = { Presence.isAway }
    var transport = WebPush.transport
    var pause: (Double) async -> Void = { try? await Task.sleep(for: .seconds($0)) }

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

    /// 手机页面与应答中对本机的称呼。英文连同冠词，可直接填入句中
    nonisolated static var device: String { L("Mac", "设备") }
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
        let style = files["/app.css"], theme = data.theme(), choice = settings.value.appearance.language
        // 名称即证书在手机的信任设置中显示的，早先签发的与现在不同
        func page(_ file: String, _ language: Language) -> WebResponse? {
            files[file].map { var page = $0; page.body = Data(String(decoding: page.body, as: UTF8.self).replacingOccurrences(of: "@name@", with: certificate.name)
                .replacingOccurrences(of: "@device@", with: Language.$override.withValue(language) { Self.device }).utf8); return page }
        }
        let pages = [Language.chinese: page("/certificate.html", .chinese), .english: page("/certificate.en.html", .english)]
        offering = .starting
        do {
            let helper = try WebServer(port: UInt16(clamping: port + 1), identity: nil, loopback: loopback) { request in
                guard request.method != "POST" else { return .problem(405, "") }
                switch request.path {
                case "/": return (pages[Self.language(request, choice)] ?? nil) ?? .problem(404, "")
                case "/app.css": return style ?? .problem(404, "")
                case "/theme.css": return theme
                case "/certificate.cer": return .init(type: "application/x-x509-ca-cert", headers: ["Content-Disposition": "attachment; filename=\"Sessions Helper.cer\"", "Cache-Control": "no-store"], body: certificate.root)
                default: return .problem(404, "")
                }
            }
            self.helper = helper
            helper.start { [weak self] problem in
                Task { @MainActor in
                    guard let self, self.helper === helper else { return }
                    if let problem { self.stopOffering(); self.offering = .failed(L("端口 \(self.port + 1)：\(problem)")) } else { self.offering = .running }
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
        unsubscribe { _ in true }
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

    private static let log = Logger(subsystem: "com.amia.sessionhelper", category: "phone")

    /// 设置中指定了语言的，手机与 Mac 相同；跟随系统时，以手机浏览器的语言为准。
    nonisolated private static func language(_ request: WebRequest, _ choice: Language.Choice) -> Language {
        let wanted = (request.headers["accept-language"] ?? "").split(separator: ",").map { $0.prefix { $0 != ";" }.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty && $0 != "*" }
        return choice.resolve(wanted.isEmpty ? Locale.preferredLanguages : wanted)
    }

    func answer(_ request: WebRequest) async -> WebResponse {
        let began = ContinuousClock.now
        let response = await Language.$override.withValue(Self.language(request, settings.value.appearance.language)) { await handle(request) }
        // 调试级别，平时不写入磁盘；路径中没有机密
        Self.log.debug("\(request.method, privacy: .public) \(request.path, privacy: .public) \(response.status) \(response.body.count) \((ContinuousClock.now - began) / .milliseconds(1), format: .fixed(precision: 1)) ms \((request.headers["user-agent"] ?? "").suffix(60), privacy: .public)")
        return response
    }

    private func handle(_ request: WebRequest) async -> WebResponse {
        // 只接受以本机名称发来的请求，防止其他网站把自己的域名指向本机
        guard request.headers["host"]?.lowercased() == authority else { return .problem(403, L("请使用 \(address) 访问")) }
        if request.path.hasPrefix("/api/") {
            if request.method == "POST" {
                guard request.headers["origin"] == address, request.headers["content-type"]?.hasPrefix("application/json") == true else { return .problem(403, L("请求来源无效")) }
            }
            return await api(request)
        }
        guard request.method != "POST" else { return .problem(405, "") }
        if request.path == "/theme.css" { return data.theme() }
        // 可能是用户自选的图片
        if request.path.hasPrefix("/icons/") { return signedIn(request) == nil ? .problem(401, L("请先登录")) : data.icon(String(request.path.dropFirst(7))) }
        if request.path == "/certificate.html" || request.path == "/certificate.en.html" { return .problem(404, "") }
        if request.path == "/", var page = files["/index.html"] {
            // 写明所载入的页面与主题的版本，供其日后比较
            // 图标直接写在页面中：iOS 添加到主屏幕时另由一个下载器取图标，它找不到 .local 的地址，取不到即为空白
            let icon = files["/apple-touch-icon.png"].map { "data:image/png;base64," + $0.body.base64EncodedString() } ?? ""
            page.body = Data(String(decoding: page.body, as: UTF8.self).replacingOccurrences(of: "@icon@", with: icon).replacingOccurrences(of: "@page@", with: mark).replacingOccurrences(of: "@theme@", with: data.themeMark)
                .replacingOccurrences(of: "lang=\"zh-Hans\"", with: "lang=\"\(Language.current.rawValue)\"").utf8)
            return page
        }
        // 页面自身文字的译文，与对本机的称呼；原文即为中文，不需要译文
        if request.path == "/strings.js" {
            let name = String(decoding: (try? JSONEncoder().encode(Self.device)) ?? Data("\"\"".utf8), as: UTF8.self)
            let table = Language.current == .english ? files["/en.json"].map { String(decoding: $0.body, as: UTF8.self) } : nil
            return .init(type: "text/javascript", headers: ["Cache-Control": "no-cache"], body: Data("window.DEVICE = \(name);\nwindow.STRINGS = \(table ?? "{}");\n".utf8))
        }
        if request.path == "/en.json" { return .problem(404, "") }
        return files[request.path] ?? .problem(404, L("没有此页面"))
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
            if let digest = digest(request), record.logins.contains(where: { $0.digest == digest }) { record.logins.removeAll { $0.digest == digest }; unsubscribe { $0.login == digest }; save() }
            return cookie("", days: 0, .json(["ok": true]))
        default: break
        }
        guard let device = signedIn(request) else { return .problem(401, L("请先登录")) }
        switch (request.method, request.path) {
        case ("GET", "/api/sessions"): return marked(.json(data.sessions()))
        case ("GET", "/api/performance"): return marked(.json(data.performance()))
        case ("GET", "/api/usage"):
            guard let range = PhoneData.range(request.query) else { return .problem(400, L("时间范围无效")) }
            return marked(.json(await data.usage(range: range, metric: request.query["metric"] ?? "")))
        case ("GET", "/api/settings"): return marked(.json(data.form.json()))
        case ("POST", "/api/settings"):
            guard let path = body["path"] as? String, let value = body["value"] else { return .problem(400, PhoneForm.Problem.value.localizedDescription) }
            do { try Language.asApplication { try data.form.change(path, to: value) } } catch { return .problem(error as? PhoneForm.Problem == .locked ? 403 : 400, error.localizedDescription) }
            return marked(.json(data.form.json()))
        case ("GET", "/api/push"): return .json(["key": signer().publicKey, "on": subscription(device, request) != nil, "mode": settings.value.phone.notify.rawValue])
        case ("POST", "/api/push"): return subscribe(body, device, request)
        case ("POST", "/api/push/off"):
            if let own = subscription(device, request) { unsubscribe { $0 == own }; save() }
            return .json(["ok": true])
        case ("POST", "/api/push/test"): return await test(device, request)
        default: return .problem(404, L("没有此接口"))
        }
    }

    /// 页面的版本；语言改变后，手机同样须重新载入
    private var mark: String { version + "-" + Language.current.rawValue }

    private func marked(_ response: WebResponse) -> WebResponse {
        var response = response
        // 时间另放在此处，使内容未变时正文完全相同，手机不必重画。页面与主题改变后，手机据此重新载入
        response.headers["X-Now"] = String(format: "%.3f", Date().timeIntervalSince1970)
        response.headers["X-Page"] = mark
        response.headers["X-Theme"] = data.themeMark
        return response
    }

    /// 登录与登记的请求，每个地址每分钟至多二十次。
    private func limited(_ request: WebRequest, _ work: () -> WebResponse) -> WebResponse {
        let now = Date()
        attempts = attempts.compactMapValues { times in let recent = times.filter { now.timeIntervalSince($0) < 60 }; return recent.isEmpty ? nil : recent }
        guard attempts[request.peer, default: []].count < 20 else { return .problem(429, L("尝试过于频繁，请一分钟后再试")) }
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
        guard accepts(body) else { return .problem(403, L("二维码已失效，请在 \(Self.device) 上重新添加")) }
        return .json([
            "challenge": challenge(.register).base64URL,
            "rp": ["id": host, "name": "Sessions Helper"],
            "user": ["id": record.user.base64URL, "name": "Sessions Helper", "displayName": (SCDynamicStoreCopyComputerName(nil, nil) as String?) ?? host],
            "pubKeyCredParams": [["type": "public-key", "alg": -7]],
            "authenticatorSelection": ["residentKey": "required", "requireResidentKey": true, "userVerification": "required"],
            "excludeCredentials": record.devices.filter { $0.host == host }.map { ["type": "public-key", "id": $0.credential.id.base64URL] },
            "attestation": "none", "timeout": 120_000,
        ])
    }

    private func finishPairing(_ body: [String: Any], _ request: WebRequest) -> WebResponse {
        guard accepts(body) else { return .problem(403, L("二维码已失效，请在 \(Self.device) 上重新添加")) }
        guard let clientData = data(body, "clientData"), let attestation = data(body, "attestation") else { return .problem(400, Passkeys.Problem.malformed.localizedDescription) }
        do {
            let credential = try Passkeys.register(clientData: clientData, attestation: attestation, challenge: take(clientData, .register), origin: address, host: host)
            guard !record.devices.contains(where: { $0.credential.id == credential.id }) else { return .problem(400, L("此通行密钥已登记")) }
            let device = Device(name: Language.asApplication { Self.name(request.headers["user-agent"] ?? "") }, host: host, credential: credential, added: Date(), lastUsed: Date())
            record.devices.append(device)
            justAdded = device
            endPairing()
            Language.asApplication { onAdded?(device) }
            return signIn(device, request)
        } catch { return .problem(400, error.localizedDescription) }
    }

    /// 由浏览器标识推断的初始名称，可在本机修改
    static func name(_ agent: String) -> String {
        for (mark, name) in [("iPhone", "iPhone"), ("iPad", "iPad"), ("Android", L("Android 手机")), ("Macintosh", "Mac"), ("Windows", L("Windows 电脑"))] where agent.contains(mark) { return name }
        return L("手机")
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
            guard let index = record.devices.firstIndex(where: { $0.credential.id == id && $0.host == host }) else { return .problem(401, L("此通行密钥未登记或已移除，请在 \(Self.device) 上重新添加")) }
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
        let login = Login(digest: Data(SHA256.hash(data: Data(token.utf8))), device: device.id, since: Date())
        record.logins.append(login)
        // 同一浏览器重新登录后，沿用其订阅
        if let old, let index = record.devices.firstIndex(where: { $0.id == device.id }) { record.devices[index].push = record.devices[index].push?.map { var item = $0; if item.login == old { item.login = login.digest }; return item } }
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

    // MARK: 通知

    private func signer() -> WebPush.Identity {
        if let identity { return identity }
        let stored = record.vapid.flatMap { try? P256.Signing.PrivateKey(rawRepresentation: $0) }, made = WebPush.Identity(stored ?? P256.Signing.PrivateKey())
        identity = made
        if stored == nil {
            record.vapid = made.key.rawRepresentation
            // 订阅与密钥绑定，原有的不再有效；手机下次打开页面时重新订阅
            unsubscribe { _ in true }
            save()
        }
        return made
    }

    /// 发出此请求的手机的订阅
    private func subscription(_ device: Device, _ request: WebRequest) -> WebPush.Subscription? { digest(request).flatMap { login in device.push?.first { $0.login == login } } }

    private func unsubscribe(_ matches: (WebPush.Subscription) -> Bool) {
        for index in record.devices.indices where record.devices[index].push?.contains(where: matches) == true { record.devices[index].push?.removeAll(where: matches) }
    }

    private func subscribe(_ body: [String: Any], _ device: Device, _ request: WebRequest) -> WebResponse {
        guard let endpoint = body["endpoint"] as? String, let key = data(body, "p256dh"), let auth = data(body, "auth"), let item = WebPush.Subscription(endpoint: endpoint, p256dh: key, auth: auth, login: digest(request)) else { return .problem(400, L("订阅无效，或不支持此浏览器的推送服务")) }
        // 重新添加过的手机，其订阅可能仍记在原先的名下
        unsubscribe { $0.endpoint == endpoint || $0.login == item.login }
        guard let index = record.devices.firstIndex(where: { $0.id == device.id }) else { return .problem(401, L("请先登录")) }
        record.devices[index].push = ((record.devices[index].push ?? []) + [item]).suffix(Self.loginsPerDevice)
        save()
        return .json(["ok": true])
    }

    private var subscribers: [WebPush.Subscription] { record.devices.filter { $0.host == host }.flatMap { $0.push ?? [] } }

    private var forwards: Bool { settings.value.phone.enabled && settings.value.phone.notify != .off }

    /// 此刻发出的通知是否会送往手机
    var reaches: Bool { forwards && !subscribers.isEmpty && (settings.value.phone.notify == .always || isAway()) }

    /// 把通知发给每部已订阅的手机。失败时不影响其他手机与 Mac 上的通知。
    func send(_ message: WebPush.Message) {
        guard reaches else { return }
        for phone in subscribers { Task { await deliver(message, to: phone) } }
    }

    private func test(_ device: Device, _ request: WebRequest) async -> WebResponse {
        guard let phone = subscription(device, request) else { return .problem(400, L("此手机尚未开启通知")) }
        let problem = await deliver(.init(title: L("测试通知"), body: L("此手机可以收到 Sessions Helper 的通知。"), tag: "test"), to: phone, attempts: 1)
        return problem.map { .problem(503, $0) } ?? .json(["ok": true])
    }

    /// 等待更久才可重试的，放弃
    private static let longestWait = 300.0

    /// 送达推送服务时返回 nil，否则为原因。推送服务繁忙或无法连接时再试；其间已移除手机、已关闭，或已有同类的新通知时，不再发送。
    @discardableResult
    private func deliver(_ message: WebPush.Message, to phone: WebPush.Subscription, attempts: Int = 3) async -> String? {
        var problem = "", identity = signer()
        let id = UUID(), kind = phone.endpoint + " " + message.tag
        latest[kind] = id
        defer { if latest[kind] == id { latest[kind] = nil } }
        do {
            let request = try WebPush.request(message, to: phone, address: address, identity: &identity)
            self.identity = identity
            for attempt in 1...attempts {
                var wait = attempt == 1 ? 2.0 : 10.0
                do {
                    let reply = try await transport(request)
                    switch reply.status {
                    case 200..<300: return nil
                    case 404, 410:
                        unsubscribe { $0.endpoint == phone.endpoint }
                        save()
                        return L("此手机的订阅已失效，请重新开启通知")
                    case 429, 500...: problem = WebPush.refusal(reply)
                    default: throw LocalCertificate.Failure(text: WebPush.refusal(reply))
                    }
                    if let given = reply.headers["retry-after"].flatMap({ WebPush.delay($0) }) { wait = max(wait, given) }
                } catch let error as URLError { problem = L("无法连接推送服务：\(Web.describe(error))") }
                guard attempt < attempts, wait <= Self.longestWait else { break }
                await pause(wait)
                guard forwards, latest[kind] == id, subscribers.contains(where: { $0.endpoint == phone.endpoint }) else { return problem }
            }
        } catch { problem = error.localizedDescription }
        Self.log.error("推送未送达：\(problem, privacy: .public)") // 不译
        return problem
    }

    // MARK: 页面文件

    /// 启动时一次读入；只提供清单中的文件，请求的路径从不用于访问磁盘。
    private static func load(_ folder: String) -> [String: WebResponse] {
        let policy = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; worker-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
        let types = ["index.html": "text/html", "certificate.html": "text/html", "certificate.en.html": "text/html", "app.css": "text/css", "app.js": "text/javascript", "push.js": "text/javascript", "sw.js": "text/javascript", "manifest.webmanifest": "application/manifest+json", "apple-touch-icon.png": "image/png", "icon-512.png": "image/png", "glass.js": "text/javascript", "glass.css": "text/css", "en.json": "application/json"]
        var files = Dictionary(uniqueKeysWithValues: types.compactMap { name, type in
            FileManager.default.contents(atPath: "\(folder)/\(name)").map { data in
                ("/" + name, WebResponse(type: type, headers: type == "image/png" ? ["Cache-Control": "max-age=86400"] : ["Cache-Control": "no-cache", "Content-Security-Policy": policy, "X-Frame-Options": "DENY"], body: data))
            }
        })
        // 系统与浏览器按惯例的名称索取图标，不一定依照页面所写
        for name in ["/apple-touch-icon-precomposed.png", "/apple-touch-icon-180x180.png", "/favicon.ico"] { files[name] = files["/apple-touch-icon.png"] }
        return files
    }

    /// 应用包内的页面文件夹
    static var pages: String { ProcessInfo.processInfo.environment["SESSIONHELPER_PHONE_PAGES"] ?? (Bundle.main.resourcePath ?? "") + "/phone" }
}
