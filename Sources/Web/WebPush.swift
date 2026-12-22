import CoreGraphics
import CryptoKit
import Foundation
import IOKit

/// 网页推送：把通知加密后交给手机浏览器所属的推送服务（Apple、Google 等）转送，手机不在同一局域网也能收到。
/// 内容按 RFC 8291 加密，只有该手机的浏览器能够解开；本机的身份按 RFC 8292（VAPID）以签名表明。
enum WebPush {
    /// 一条通知，内容与 Mac 上的一致
    struct Message: Equatable {
        var title: String
        var subtitle = ""
        var body: String
        /// 相同的取代先前的
        var tag: String
        /// 点按后打开的会话
        var session: String?
        /// 以上文字所用的语言
        var language = Language.current
    }

    /// 浏览器给出的订阅。来自网络，建立时逐项核对。
    struct Subscription: Codable, Equatable {
        var endpoint: String
        /// 手机的公钥：未压缩的 P-256 坐标，65 字节
        var p256dh: Data
        var auth: Data
        /// 订阅时所用登录凭据的摘要。通行密钥可能同步到数台设备，以此区分
        var login: Data?

        init?(endpoint: String, p256dh: Data, auth: Data, login: Data? = nil) {
            guard WebPush.url(endpoint) != nil, p256dh.count == 65, (try? P256.KeyAgreement.PublicKey(x963Representation: p256dh)) != nil, auth.count == 16 else { return nil }
            (self.endpoint, self.p256dh, self.auth, self.login) = (endpoint, p256dh, auth, login)
        }
    }

    // MARK: 推送服务

    private static let hosts: Set = ["web.push.apple.com", "fcm.googleapis.com", "updates.push.services.mozilla.com"]
    private static let suffixes = [".push.apple.com", ".notify.windows.com"]

    /// 只向已知的推送服务发送，以免登录者借本机访问任意网址。
    static func url(_ endpoint: String) -> URL? {
        guard endpoint.utf8.count <= 2048, let parts = URLComponents(string: endpoint), parts.scheme?.lowercased() == "https", parts.user == nil, parts.password == nil, parts.fragment == nil, parts.port == nil || parts.port == 443,
              let host = parts.host?.lowercased(), host.utf8.allSatisfy({ (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 46 }),
              hosts.contains(host) || suffixes.contains(where: host.hasSuffix), let url = parts.url, url.host?.lowercased() == host else { return nil }
        return url
    }

    // MARK: 内容

    /// 加密后的上限为 4096 字节，其中 86 字节为开头，另有 1 字节分隔与 16 字节校验
    static let maximumBody = 4096
    static let maximumPayload = maximumBody - 86 - 17

    /// 采用声明式网页推送的格式：Safari 不经 service worker 直接显示，其他浏览器由 sw.js 显示。
    /// 其中 title 不可为空，navigate 须为完整的网址，点按后打开；不写 mutable，即不交由 service worker 改写。
    static func payload(_ message: Message, address: String) -> Data {
        let session = message.session.flatMap { $0.utf8.count <= 200 ? $0.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(.init(charactersIn: "-._~"))) : nil }
        // 换行、引号等写入 JSON 后变长，因此先按原文截短，再按实际长度核对
        var body = cut(message.subtitle.isEmpty ? message.body : message.subtitle + "\n" + message.body, maximumPayload)
        while true {
            let object: [String: Any] = ["web_push": 8030, "notification": [
                "title": message.title.isEmpty ? "Sessions Helper" : cut(message.title, 240), "body": body, "navigate": address + "/" + (session.map { "?open=" + $0 } ?? ""),
                "tag": cut(message.tag, 240), "renotify": true, "lang": message.language.rawValue,
            ] as [String: Any]]
            let data = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes])) ?? Data()
            if data.count <= maximumPayload || body.isEmpty { return data }
            body = cut(body, body.utf8.count - (data.count - maximumPayload))
        }
    }

    /// 截短到至多 limit 字节，不截断字符
    private static func cut(_ text: String, _ limit: Int) -> String {
        guard text.utf8.count > limit else { return text }
        guard limit > 3 else { return "" }
        var end = text.utf8.index(text.startIndex, offsetBy: limit - 3)
        while end > text.startIndex, end.samePosition(in: text) == nil { end = text.utf8.index(before: end) }
        return text[..<end] + "…"
    }

    // MARK: 加密

    /// RFC 8291：以一次性的密钥与手机的公钥得出共享秘密，按 aes128gcm（RFC 8188）写成单独一条记录。临时密钥与盐仅在测试时指定。
    static func encrypt(_ plain: Data, for phone: Subscription, ephemeral: P256.KeyAgreement.PrivateKey = .init(), salt: Data = PKCS12.random(16)) throws -> Data {
        let key = try P256.KeyAgreement.PublicKey(x963Representation: phone.p256dh), own = ephemeral.publicKey.x963Representation
        let input = try ephemeral.sharedSecretFromKeyAgreement(with: key).hkdfDerivedSymmetricKey(using: SHA256.self, salt: phone.auth, sharedInfo: Data("WebPush: info\0".utf8) + phone.p256dh + own, outputByteCount: 32)
        func derive(_ info: String, _ count: Int) -> SymmetricKey { HKDF<SHA256>.deriveKey(inputKeyMaterial: input, salt: salt, info: Data("Content-Encoding: \(info)\0".utf8), outputByteCount: count) }
        let nonce = try AES.GCM.Nonce(data: derive("nonce", 12).withUnsafeBytes { Data($0) })
        // 0x02 标明这是最后一条记录
        let sealed = try AES.GCM.seal(plain + Data([2]), using: derive("aes128gcm", 16), nonce: nonce)
        return salt + withUnsafeBytes(of: UInt32(maximumBody).bigEndian) { Data($0) } + Data([UInt8(own.count)]) + own + sealed.ciphertext + sealed.tag
    }

    // MARK: 身份

    /// 本机的签名密钥，与据此签发的令牌。令牌在有效期内复用：推送服务不允许频繁更换。
    struct Identity {
        let key: P256.Signing.PrivateKey
        private var tokens: [String: (text: String, expires: Date)] = [:]
        /// 项目的公开地址，供推送服务在出现问题时联系
        private static let contact = "https://github.com/SnowGlow-aww/SessionHelper"

        init(_ key: P256.Signing.PrivateKey) { self.key = key }
        var publicKey: String { key.publicKey.x963Representation.base64URL }

        mutating func authorization(for url: URL, now: Date = Date()) throws -> String {
            let origin = "https://" + (url.host ?? "").lowercased()
            // 余下不足一小时即换新的，为重试留出时间。余下过多则是时钟曾经偏快，推送服务不接受期限超过一天的
            if let token = tokens[origin], (3600...13 * 3600).contains(token.expires.timeIntervalSince(now)) { return "vapid t=\(token.text), k=\(publicKey)" }
            let expires = Date(timeIntervalSince1970: (now.timeIntervalSince1970 + 12 * 3600).rounded(.down))
            func part(_ object: [String: Any]) throws -> String { try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes]).base64URL }
            let text = try part(["typ": "JWT", "alg": "ES256"]) + "." + part(["aud": origin, "exp": Int(expires.timeIntervalSince1970), "sub": Self.contact])
            let token = text + "." + (try key.signature(for: Data(text.utf8)).rawRepresentation.base64URL)
            tokens[origin] = (token, expires)
            return "vapid t=\(token), k=\(publicKey)"
        }
    }

    // MARK: 发送

    struct Reply: Sendable {
        var status: Int
        /// 名称一律小写
        var headers: [String: String] = [:]
        var body = Data()
    }
    typealias Transport = @Sendable (URLRequest) async throws -> Reply

    static func request(_ message: Message, to phone: Subscription, address: String, identity: inout Identity) throws -> URLRequest {
        guard let url = url(phone.endpoint) else { throw LocalCertificate.Failure(text: L("订阅的地址无效")) }
        var request = URLRequest(url: url, timeoutInterval: 12)
        request.httpMethod = "POST"
        request.httpBody = try encrypt(payload(message, address: address), for: phone)
        // 主题用于取代尚未送达的同类通知。推送服务能看到它，因此以密钥求摘要，不泄露通知的类别
        let topic = Data(HMAC<SHA256>.authenticationCode(for: Data(message.tag.utf8), using: SymmetricKey(data: identity.key.rawRepresentation)).prefix(24)).base64URL
        for (name, value) in ["Authorization": try identity.authorization(for: url), "Content-Encoding": "aes128gcm", "Content-Type": "application/octet-stream", "TTL": "43200", "Urgency": "high", "Topic": topic] { request.setValue(value, forHTTPHeaderField: name) }
        return request
    }

    /// 不跟随重定向：加密的内容只交给已核对过的地址
    private final class Direct: NSObject, URLSessionTaskDelegate {
        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest) async -> URLRequest? { nil }
    }

    private static let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForResource = 20
        configuration.httpShouldSetCookies = false
        configuration.httpCookieAcceptPolicy = .never
        configuration.urlCache = nil
        // 不写明时，系统会附上用户的语言偏好
        configuration.httpAdditionalHeaders = ["User-Agent": "SessionHelper", "Accept-Language": "*"]
        return URLSession(configuration: configuration, delegate: Direct(), delegateQueue: nil)
    }()

    static let transport: Transport = { request in
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        return Reply(status: http.statusCode, headers: Dictionary(http.allHeaderFields.compactMap { name, value in (name as? String).map { ($0.lowercased(), "\(value)") } }, uniquingKeysWith: { a, _ in a }), body: data)
    }

    /// Retry-After 为秒数或时刻
    static func delay(_ text: String, now: Date = Date()) -> Double? {
        if let seconds = Double(text), seconds.isFinite { return max(0, seconds) }
        let format = DateFormatter()
        (format.locale, format.timeZone, format.dateFormat) = (Locale(identifier: "en_US_POSIX"), TimeZone(identifier: "GMT"), "EEE, dd MMM yyyy HH:mm:ss zzz")
        return format.date(from: text).map { max(0, $0.timeIntervalSince(now)) }
    }

    /// 推送服务拒绝时的说明；Apple 在正文中写明原因
    static func refusal(_ reply: Reply) -> String {
        let reason = ((try? JSONSerialization.jsonObject(with: reply.body)) as? [String: Any])?["reason"] as? String
        return L("推送服务未接受通知（\(([String(reply.status)] + [reason.map { String($0.prefix(60)) }].compactMap { $0 }).joined(separator: " "))）")
    }
}

/// 用户是否在 Mac 前。以下各项均不需要授权。
enum Presence {
    static let idleLimit = 300.0

    static var isAway: Bool { isLocked || idle >= idleLimit }

    /// 屏幕已锁定，或已切换到其他用户
    static var isLocked: Bool {
        if let session = CGSessionCopyCurrentDictionary() as? [String: Any], session["CGSSessionScreenIsLocked"] as? Bool == true || session["kCGSSessionOnConsoleKey"] as? Bool == false { return true }
        let root = IORegistryGetRootEntry(kIOMainPortDefault)
        defer { IOObjectRelease(root) }
        return IORegistryEntryCreateCFProperty(root, "IOConsoleLocked" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? Bool == true
    }

    /// 距最近一次键盘与鼠标操作的秒数。只计实际的设备，不计由程序代为点按的
    static var idle: Double {
        [CGEventType.keyDown, .flagsChanged, .mouseMoved, .leftMouseDown, .rightMouseDown, .otherMouseDown, .leftMouseDragged, .scrollWheel].map { CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: $0) }.min() ?? 0
    }
}
