import CryptoKit
import Foundation
import JavaScriptCore
@testable import SessionHelper

/// 浏览器一方：持有订阅的私钥，自行按 RFC 8291 与 8188 解密。密钥的推导以 HMAC 逐步写出，不借用加密时所用的函数。
private struct Browser {
    var key = P256.KeyAgreement.PrivateKey()
    var auth = PKCS12.random(16)
    var endpoint = "https://web.push.apple.com/\(UUID().uuidString)"

    var body: [String: Any] { ["endpoint": endpoint, "p256dh": key.publicKey.x963Representation.base64URL, "auth": auth.base64URL] }
    var subscription: WebPush.Subscription { .init(endpoint: endpoint, p256dh: key.publicKey.x963Representation, auth: auth)! }

    func open(_ message: Data) -> Data? {
        let bytes = [UInt8](message)
        func hash(_ key: Data, _ text: Data) -> Data { Data(HMAC<SHA256>.authenticationCode(for: text, using: SymmetricKey(data: key))) }
        guard bytes.count > 86, bytes[20] == 65, bytes[16..<20].reduce(0, { $0 << 8 | Int($1) }) >= bytes.count - 86 else { return nil }
        let salt = Data(bytes[0..<16]), sender = Data(bytes[21..<86]), sealed = Data(bytes[86...])
        guard let other = try? P256.KeyAgreement.PublicKey(x963Representation: sender), let shared = try? key.sharedSecretFromKeyAgreement(with: other).withUnsafeBytes({ Data($0) }) else { return nil }
        let input = hash(hash(auth, shared), Data("WebPush: info\0".utf8) + key.publicKey.x963Representation + sender + Data([1])), base = hash(salt, input)
        let content = hash(base, Data("Content-Encoding: aes128gcm\0".utf8) + Data([1])).prefix(16), nonce = hash(base, Data("Content-Encoding: nonce\0".utf8) + Data([1])).prefix(12)
        guard let box = try? AES.GCM.SealedBox(nonce: .init(data: nonce), ciphertext: sealed.dropLast(16), tag: sealed.suffix(16)), let plain = try? AES.GCM.open(box, using: SymmetricKey(data: content)), plain.last == 2 else { return nil }
        return plain.dropLast()
    }
    func read(_ message: Data) -> (whole: [String: Any], notification: [String: Any])? {
        guard let plain = open(message), let whole = (try? JSONSerialization.jsonObject(with: plain)) as? [String: Any], let notification = whole["notification"] as? [String: Any] else { return nil }
        return (whole, notification)
    }
}

/// 本机回环上的假推送服务：记下收到的请求，依次给出事先备好的答复。
private actor PushService {
    struct Answer { var status = 201, headers: [String: String] = [:], body = "" }
    private(set) var received: [WebRequest] = []
    private var answers: [Answer] = []
    func prepare(_ next: [Answer]) { (answers, received) = (next, []) }
    func take(_ request: WebRequest) -> WebResponse {
        received.append(request)
        let answer = answers.isEmpty ? Answer() : answers.removeFirst()
        return .init(status: answer.status, headers: answer.headers, body: Data(answer.body.utf8))
    }
}

/// 核对令牌的签名，返回其内容
private func claims(_ authorization: String, key: String) -> [String: Any]? {
    guard authorization.hasPrefix("vapid t="), authorization.hasSuffix(", k=\(key)") else { return nil }
    let parts = authorization.dropFirst(8).dropLast(", k=\(key)".count).split(separator: ".").map(String.init)
    guard parts.count == 3, let point = Data(base64URL: key), let verifier = try? P256.Signing.PublicKey(x963Representation: point), let raw = Data(base64URL: parts[2]), let signature = try? P256.Signing.ECDSASignature(rawRepresentation: raw),
          verifier.isValidSignature(signature, for: Data((parts[0] + "." + parts[1]).utf8)), let head = Data(base64URL: parts[0]).flatMap({ try? JSONSerialization.jsonObject(with: $0) }) as? [String: String], head == ["typ": "JWT", "alg": "ES256"] else { return nil }
    return Data(base64URL: parts[1]).flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any]
}

/// 在 JavaScriptCore 中运行手机页面的脚本。浏览器、推送服务与 Mac 均为替身：subscription 为浏览器持有的订阅，known 为 Mac 记录的订阅地址。
private func page(_ pages: String) -> (JSContext, (String) -> String) {
    let context = JSContext()!
    context.evaluateScript("""
    var window = globalThis, self = globalThis, isSecureContext = true, PushManager = 1, subscription = null, known = null, made = 0, key = "k", saved = {}, handlers = {}, shown = [], broken = false;
    var atob = (text) => text, matchMedia = () => ({ matches: true }), AbortSignal = { timeout: () => null }, localStorage = { getItem: (name) => saved[name], setItem: (name, value) => { saved[name] = value; } };
    var Notification = { permission: "default", requestPermission: async () => Notification.permission = "granted" };
    var pushManager = { getSubscription: async () => subscription, subscribe: async ({ applicationServerKey }) => {
      const endpoint = "e" + ++made;
      return subscription = { endpoint, options: { applicationServerKey }, toJSON: () => ({ endpoint, keys: { p256dh: "p", auth: "a" } }), unsubscribe: async () => { if (broken) throw new Error("AbortError"); subscription = null; return true; } };
    } };
    var navigator = { userAgent: "Android", serviceWorker: { register: async () => {}, ready: Promise.resolve({ pushManager }), getRegistration: async () => ({ pushManager }) } };
    var registration = { showNotification: async (title, options) => { shown.push([title, options.tag, options.body, options.data.navigate].join("|")); } }, addEventListener = (name, work) => { handlers[name] = work; };
    var fetch = async (path, options) => {
      if (path === "/api/push/off") known = null; else if (options.method) known = JSON.parse(options.body).endpoint;
      return { ok: true, json: async () => ({ key, on: known !== null }) };
    };
    """)
    for name in ["push.js", "sw.js"] { context.evaluateScript((try? String(contentsOfFile: "\(pages)/\(name)", encoding: .utf8)) ?? "") }
    // 替身都立即作答，返回时各项已经完成
    return (context, { context.evaluateScript("var result = '未完成'; (async () => \($0))().then((value) => result = value, (error) => result = error.message)"); return context.evaluateScript("[result, subscription?.endpoint, known].join()").toString() })
}

@MainActor
func pushTests() async {
    // RFC 8291 附录 A
    let sender = try! P256.KeyAgreement.PrivateKey(rawRepresentation: Data(base64URL: "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")!)
    let example = Browser(key: try! P256.KeyAgreement.PrivateKey(rawRepresentation: Data(base64URL: "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94")!), auth: Data(base64URL: "BTBZMqHH6r4Tts7J_aSIgg")!)
    let plain = Data("When I grow up, I want to be a watermelon".utf8), sealed = try! WebPush.encrypt(plain, for: example.subscription, ephemeral: sender, salt: Data(base64URL: "DGv6ra1nlYgDCS1FRnbzlw")!)
    check(sender.publicKey.x963Representation.base64URL == "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8" && example.key.publicKey.x963Representation.base64URL == "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4"
          && sealed.prefix(86).base64URL == "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8"
          && Data(sealed.dropFirst(86)).base64URL == "8pfeW0KbunFT06SuDKoJH9Ql87S1QUrdirN6GcG7sFz1y1sqLgVi1VhjVkHsUoEsbI_0LpXMuGvnzQ", "加密结果与 RFC 8291 的示例逐字节相同")
    let once = try! WebPush.encrypt(plain, for: example.subscription), twice = try! WebPush.encrypt(plain, for: example.subscription)
    check(example.open(sealed) == plain && example.open(once) == plain && once != twice && Browser().open(once) == nil, "只有持有私钥的一方能够解密；每次使用不同的密钥与盐")

    // 订阅的核对
    let good = ["https://web.push.apple.com/abc", "https://api.push.apple.com/3/device/x", "https://fcm.googleapis.com/fcm/send/a:b", "https://updates.push.services.mozilla.com/wpush/v2/x", "https://wns2-par02p.notify.windows.com/w/?token=x", "https://FCM.googleapis.com:443/x"]
    let bad = ["http://web.push.apple.com/abc", "https://push.apple.com/x", "https://web.push.apple.com.evil.example/x", "https://evilpush.apple.com/x", "https://notify.windows.com/x", "https://a.fcm.googleapis.com/x", "https://web.push.apple.com:8443/x", "https://user@web.push.apple.com/x",
               "https://evil.example%2F.push.apple.com/x", "https://evil.example/.push.apple.com", "https://evil.example\\@web.push.apple.com/x", "https://web.push.apple.com@evil.example/", "https://evil.example#.push.apple.com", "https://evil.example?.push.apple.com", "https://192.168.1.1/x", "https://localhost/x", "web.push.apple.com", "", "https://web.push.apple.com/" + String(repeating: "x", count: 2048)]
    check(good.allSatisfy { WebPush.url($0) != nil } && bad.filter { WebPush.url($0) != nil }.isEmpty, "只接受已知推送服务的 https 地址")
    let point = example.key.publicKey.x963Representation, off = point.dropLast() + Data([point.last! ^ 1]), place = good[0]
    check(WebPush.Subscription(endpoint: place, p256dh: point, auth: example.auth) != nil && WebPush.Subscription(endpoint: place, p256dh: off, auth: example.auth) == nil && WebPush.Subscription(endpoint: place, p256dh: point.dropFirst(), auth: example.auth) == nil
          && WebPush.Subscription(endpoint: place, p256dh: Data(count: 65), auth: example.auth) == nil && WebPush.Subscription(endpoint: place, p256dh: point, auth: example.auth.dropLast()) == nil, "公钥须是曲线上的点，auth 须为 16 字节")

    // 身份
    var identity = WebPush.Identity(P256.Signing.PrivateKey())
    let now = Date(timeIntervalSince1970: 1_800_000_000.7), apple = URL(string: good[0])!, google = URL(string: good[2])!
    let first = try! identity.authorization(for: apple, now: now), content = claims(first, key: identity.publicKey)
    check(content?["aud"] as? String == "https://web.push.apple.com" && content?["exp"] as? Int == 1_800_043_200 && content?["sub"] as? String == "https://github.com/SnowGlow-aww/SessionHelper" && content?.count == 3 && Data(base64URL: identity.publicKey)?.count == 65, "令牌以公钥核对无误，期限不超过 12 小时")
    let reused = try! identity.authorization(for: apple, now: now.addingTimeInterval(10 * 3600)), renewed = try! identity.authorization(for: apple, now: now.addingTimeInterval(11.5 * 3600)), other = try! identity.authorization(for: google, now: now)
    check(reused == first && renewed != first && claims(other, key: identity.publicKey)?["aud"] as? String == "https://fcm.googleapis.com", "令牌在有效期内复用，各推送服务分别签发")

    let ahead = try! identity.authorization(for: apple, now: now.addingTimeInterval(20 * 3600)), back = try! identity.authorization(for: apple, now: now)
    check(ahead != back && claims(back, key: identity.publicKey)?["exp"] as? Int == 1_800_043_200, "时钟由偏快改正后，不再使用期限过长的令牌")

    // 内容
    let long = WebPush.Message(title: String(repeating: "名", count: 500), subtitle: "副题", body: String(repeating: "🧑‍🧑‍🧒‍🧒\"字\n", count: 800), tag: String(repeating: "t", count: 900), session: "a b/&é")
    let big = WebPush.payload(long, address: "https://my-mac.local:8443"), shown = example.read(try! WebPush.encrypt(big, for: example.subscription)), words = shown?.notification["body"] as? String ?? ""
    check(big.count <= WebPush.maximumPayload && big.count > 3900 && (try! WebPush.encrypt(big, for: example.subscription)).count <= 4096 && words.hasPrefix("副题\n🧑‍🧑‍🧒‍🧒\"字\n") && words.hasSuffix("…") && words.dropLast().allSatisfy { "副题\n\"字🧑‍🧑‍🧒‍🧒".contains($0) }, "内容过长时截短，不截断字符，密文不超过 4096 字节")
    check(shown?.notification["navigate"] as? String == "https://my-mac.local:8443/?open=a%20b%2F%26%C3%A9" && (shown?.notification["title"] as? String)?.hasSuffix("名…") == true, "点按后打开对应的会话")
    let bare = (try? JSONSerialization.jsonObject(with: WebPush.payload(.init(title: "", body: "", tag: "x"), address: "https://my-mac.local"))) as? [String: Any], empty = bare?["notification"] as? [String: Any]
    check(bare?["web_push"] as? Int == 8030 && bare?["mutable"] == nil && empty?["title"] as? String == "Sessions Helper" && empty?["navigate"] as? String == "https://my-mac.local/", "声明式推送必需的各项均不为空")
    check(WebPush.delay("120") == 120 && WebPush.delay("Wed, 21 Oct 2015 07:28:10 GMT", now: Date(timeIntervalSince1970: 1_445_412_480)) == 10 && WebPush.delay("-3") == 0 && WebPush.delay("稍后") == nil, "识别 Retry-After 的两种写法")

    // 旧的记录：没有密钥与订阅
    let folder = NSTemporaryDirectory() + "push-\(UUID().uuidString)", path = folder + "/phone.json", host = PhoneAccess.host
    defer { try? FileManager.default.removeItem(atPath: folder) }
    let pages = (#filePath as NSString).deletingLastPathComponent + "/../phone", mobile = Authenticator(), tablet = PKCS12.random(32).base64URL, handset = PKCS12.random(32).base64URL, ids = [UUID(), UUID()]
    func digest(_ cookie: String) -> String { Data(SHA256.hash(data: Data(cookie.utf8))).base64EncodedString() }
    func stored(_ index: Int, _ key: Authenticator) -> [String: Any] {
        ["id": ids[index].uuidString, "name": "手机 \(index)", "host": host, "added": 0, "credential": ["id": key.id.base64EncodedString(), "key": key.key.publicKey.rawRepresentation.base64EncodedString(), "counter": 0, "synced": true] as [String: Any]]
    }
    let since = Date().timeIntervalSinceReferenceDate
    let old: [String: Any] = ["user": Data(count: 32).base64EncodedString(), "devices": [stored(0, mobile), stored(1, Authenticator())], "certificates": [String: Any](),
                              "logins": [["digest": digest(handset), "device": ids[0].uuidString, "since": since], ["digest": digest(tablet), "device": ids[0].uuidString, "since": since], ["digest": digest("second"), "device": ids[1].uuidString, "since": since]]]
    write(path, text(old))
    let settings = SettingsStore(defaults: nil), monitor = DemoPerformance.model(settings), data = PhoneData(settings: settings, store: UsageStore(client: UsageClient(backend: DemoBackend())), monitor: monitor)
    settings.value.phone.enabled = true
    settings.value.phone.port = testPort
    func open() -> PhoneAccess { PhoneAccess(settings: settings, data: data, path: path, pages: pages, loopback: true) }
    let phone = open()
    check(!phone.damaged && phone.devices.map(\.name) == ["手机 0", "手机 1"] && phone.devices.allSatisfy { !$0.receives }, "先前版本的记录仍可读取")

    // 假的推送服务：地址改为本机回环，其余与实际相同
    let service = PushService(), server = try! WebServer(port: UInt16(testPort + 2), identity: nil, loopback: true) { await service.take($0) }
    server.start { _ in }
    try? await Task.sleep(for: .milliseconds(200))
    var waits: [Double] = []
    phone.transport = { request in
        var local = request
        local.url = URL(string: "http://127.0.0.1:\(testPort + 2)\(request.url!.path)")!
        return try await WebPush.transport(local)
    }
    phone.pause = { waits.append($0) }
    func call(_ method: String, _ path: String, _ body: [String: Any]? = nil, cookie: String? = nil, headers: [String: String] = [:], on access: PhoneAccess? = nil) async -> (status: Int, body: [String: Any], headers: [String: String]) {
        var all = ["host": String(phone.address.dropFirst(8)), "origin": phone.address, "content-type": "application/json"]
        if let cookie { all["cookie"] = "__Host-session=\(cookie)" }
        let response = await (access ?? phone).answer(WebRequest(method: method, path: path, query: [:], headers: all.merging(headers) { $1 }, body: body.map { try! JSONSerialization.data(withJSONObject: $0) } ?? Data(), peer: "192.168.1.2"))
        return (response.status, (try? JSONSerialization.jsonObject(with: response.body)) as? [String: Any] ?? [:], response.headers)
    }
    /// 发出后等到推送服务收到 count 次请求；再稍候片刻，确认没有更多
    func arrive(_ count: Int) async -> [WebRequest] {
        for _ in 0..<100 { if await service.received.count >= count { break }; try? await Task.sleep(for: .milliseconds(20)) }
        try? await Task.sleep(for: .milliseconds(120))
        return await service.received
    }

    let browser = Browser(), closed = await [call("GET", "/api/push"), call("POST", "/api/push", browser.body), call("POST", "/api/push/off", [:]), call("POST", "/api/push/test", [:], cookie: "编造")].map(\.status)
    let foreign = await call("POST", "/api/push", browser.body, cookie: handset, headers: ["origin": "https://evil.example"]).status, form = await call("POST", "/api/push", browser.body, cookie: handset, headers: ["content-type": "text/plain"]).status
    check(closed == [401, 401, 401, 401] && foreign == 403 && form == 403, "未登录或来源不符时，不能订阅通知")
    let before = await call("GET", "/api/push", cookie: handset), key = before.body["key"] as? String ?? "", again = await call("GET", "/api/push", cookie: tablet)
    check(before.status == 200 && before.body["on"] as? Bool == false && before.body["mode"] as? String == "always" && Data(base64URL: key)?.count == 65 && again.body["key"] as? String == key && open().devices.count == 2, "首次需要时生成密钥，此后不变")
    let unready = await call("POST", "/api/push/test", [:], cookie: handset), stray = await call("POST", "/api/push", ["endpoint": "https://evil.example/x", "p256dh": browser.body["p256dh"]!, "auth": browser.body["auth"]!], cookie: handset), partial = await call("POST", "/api/push", ["endpoint": browser.endpoint], cookie: handset)
    check(unready.status == 400 && stray.status == 400 && partial.status == 400 && stray.body["error"] is String && !phone.reaches, "无效的订阅不予记录")

    let added = await call("POST", "/api/push", browser.body, cookie: handset), mine = await call("GET", "/api/push", cookie: handset), theirs = await call("GET", "/api/push", cookie: tablet)
    check(added.body["ok"] as? Bool == true && mine.body["on"] as? Bool == true && theirs.body["on"] as? Bool == false && phone.devices.map(\.receives) == [true, false] && phone.reaches, "订阅后开启；共用同一通行密钥的其他设备不受影响")
    let tested = await call("POST", "/api/push/test", [:], cookie: handset), sample = await arrive(1).first
    let token = claims(sample?.headers["authorization"] ?? "", key: key)
    check(tested.body["ok"] as? Bool == true && sample?.method == "POST" && sample?.path == URL(string: browser.endpoint)!.path && token?["aud"] as? String == "https://web.push.apple.com" && sample?.headers["content-encoding"] == "aes128gcm" && sample?.headers["ttl"] == "43200" && sample?.headers["urgency"] == "high"
          && sample?.headers["topic"]?.count == 32 && sample?.headers["cookie"] == nil && sample?.headers["user-agent"] == "SessionHelper" && sample?.headers["accept-language"] == "*", "发往推送服务的请求头")
    check(browser.read(sample?.body ?? Data())?.notification["title"] as? String == "测试通知", "推送服务收到的内容可由手机解密")

    // 由 Mac 的通知发出
    let notifier = Notifier(settings: settings), began = Date(timeIntervalSinceNow: -60)
    func waiting(_ tracker: Notifier, _ id: String) {
        let session = SessionInfo(id: id, tool: .claude, pid: 1, name: "会话甲", state: .waiting, stateSince: began, use: ModelUse(), commands: 0, workflows: [], agents: [])
        tracker.receive(Snapshot(sessions: [session]))
    }
    notifier.onSend = { [weak phone] in phone?.send($0) }
    await service.prepare([])
    waiting(notifier, "s-1")
    let held = await arrive(0).count
    notifier.reachesPhone = { [weak phone] in phone?.reaches ?? false }
    waiting(notifier, "s-1"); waiting(notifier, "s-1")
    let alerts = await arrive(1), alert = browser.read(alerts.first?.body ?? Data())?.notification
    check(held == 0 && alerts.count == 1 && alert?["title"] as? String == "会话甲" && (alert?["body"] as? String)?.contains("请前往") == true && alert?["tag"] as? String == "action-s-1" && alert?["navigate"] as? String == phone.address + "/?open=s-1", "Mac 上未允许通知时，手机仍能收到需要操作的提醒，且只有一次")
    await service.prepare([])
    notifier.post(Watchdog.Notice(session: "会话乙", root: 7, finding: .sessionLimit(memory: 8 << 30, limit: 4 << 30)))
    let notice = browser.read(await arrive(1).first?.body ?? Data())?.notification
    check(notice?["title"] as? String == "会话内存超过上限" && (notice?["body"] as? String)?.hasPrefix("会话乙\n") == true && notice?["tag"] as? String == "session-limit-7" && notice?["navigate"] as? String == phone.address + "/", "性能的通知同样发送，副标题写在正文之前")
    await service.prepare([])
    settings.value.alerts.quietHours = true
    let hour = Calendar.current.component(.hour, from: Date())
    (settings.value.alerts.quietFrom, settings.value.alerts.quietTo) = (hour * 60, (hour + 2) % 24 * 60)
    notifier.backupFailed("磁盘已满")
    let muted = await arrive(0).count
    notifier.phoneAdded("新手机")
    let guarded = await arrive(1).count
    await service.prepare([])
    settings.value.alerts.quietHours = false
    settings.value.phone.notify = .off
    notifier.backupFailed("磁盘已满")
    settings.value.phone.notify = .away
    phone.isAway = { false }
    notifier.backupFailed("磁盘已满")
    let silent = await arrive(0).count, near = phone.reaches
    phone.isAway = { true }
    notifier.phoneAdded("新手机")
    let away = await arrive(1)
    check(muted == 0 && guarded == 1, "免打扰时段内，添加手机仍然告知")
    check(silent == 0 && !near && away.count == 1 && (browser.read(away[0].body)?.notification["body"] as? String)?.contains("并修改设置") == true, "免打扰、关闭或尚未离开 Mac 时不发送")
    settings.value.phone.notify = .always
    check(Presence.idle >= 0 && Presence.idle.isFinite, "不需授权即可得知闲置时长")

    let watcher = Notifier(settings: settings)
    var absent = false
    (watcher.onSend, watcher.reachesPhone, watcher.isAway, watcher.front) = (notifier.onSend, { true }, { absent }, { "com.anthropic.claudefordesktop" })
    settings.value.alerts.skipWhenFrontmost = true
    await service.prepare([])
    waiting(watcher, "s-2")
    let watched = await arrive(0).count
    absent = true
    waiting(watcher, "s-2")
    let unseen = await arrive(1).count
    settings.value.alerts.skipWhenFrontmost = false
    check(watched == 0 && unseen == 1, "对应应用在前台时不提醒；离开后它仍在前台，照常发到手机")

    // 人还在 Mac 前时只在 Mac 上提醒，离开后仍未处理的才补发；已处理的不补发
    let sitter = Notifier(settings: settings)
    var hasLeft = false
    sitter.authorized = true
    (sitter.onSend, sitter.reachesPhone) = ({ [weak phone] in if hasLeft { phone?.send($0) } }, { hasLeft })
    await service.prepare([])
    waiting(sitter, "s-3")
    let early = await arrive(0).count
    hasLeft = true
    waiting(sitter, "s-3"); waiting(sitter, "s-3")
    let late = await arrive(1).count
    await service.prepare([])
    hasLeft = false
    waiting(sitter, "s-4")
    sitter.receive(Snapshot(sessions: []), now: Date(timeIntervalSinceNow: 60)); sitter.receive(Snapshot(sessions: []), now: Date(timeIntervalSinceNow: 120))
    hasLeft = true
    sitter.receive(Snapshot(sessions: []), now: Date(timeIntervalSinceNow: 121))
    let settled = await arrive(0).count
    check(early == 0 && late == 1 && settled == 0, "离开 Mac 后，仍在等待的提醒补发到手机，且只有一次；已处理的不补发")

    // 失败与重试
    let message = WebPush.Message(title: "甲", body: "乙", tag: "x")
    func attempt(_ answers: [PushService.Answer], _ count: Int) async -> (count: Int, waits: [Double]) {
        await service.prepare(answers); waits = []
        phone.send(message)
        let count = await arrive(count).count
        return (count, waits)
    }
    let recovered = await attempt([.init(status: 503), .init(status: 429, headers: ["Retry-After": "45"])], 3), refused = await attempt([.init(status: 500), .init(status: 500), .init(status: 500), .init(status: 500)], 3)
    check(recovered.count == 3 && recovered.waits == [2, 45] && refused.count == 3 && refused.waits == [2, 10], "繁忙时至多再试两次，并遵守对方要求的间隔")
    // 等待重试期间，发出同类的新通知，或关闭
    let wait = phone.pause
    var stopped: [Int] = []
    for change in [{ settings.value.phone.notify = .off }, { settings.value.phone.enabled = false }] {
        phone.pause = { _ in change() }
        stopped.append(await attempt([.init(status: 503)], 1).count)
        (settings.value.phone.notify, settings.value.phone.enabled) = (.always, true)
    }
    phone.pause = { _ in phone.pause = wait; phone.send(.init(title: "较新", body: "", tag: "x")); _ = await arrive(2) }
    _ = await attempt([.init(status: 503)], 2)
    try? await Task.sleep(for: .milliseconds(200))
    let titles = await service.received.map { browser.read($0.body)?.notification["title"] as? String }
    phone.pause = wait
    check(titles == ["甲", "较新"] && stopped == [1, 1], "等待重试期间已有同类的新通知，或已关闭时，不再发送")
    let tooLong = await attempt([.init(status: 429, headers: ["Retry-After": "7200"])], 1), denied = await attempt([.init(status: 403, body: "{\"reason\":\"BadJwtToken\"}")], 1), moved = await attempt([.init(status: 307, headers: ["Location": "http://127.0.0.1:\(testPort + 2)/other"])], 1)
    check(tooLong.count == 1 && tooLong.waits.isEmpty && denied.count == 1 && moved.count == 1 && phone.devices[0].receives, "要求等待过久、被拒绝或要求重定向时不再试")
    await service.prepare([.init(status: 403, body: "{\"reason\":\"BadJwtToken\"}")])
    let reason = await call("POST", "/api/push/test", [:], cookie: handset)
    let network = phone.transport
    var tries = 0
    phone.transport = { _ in await MainActor.run { tries += 1 }; throw URLError(.timedOut) }
    let offline = await call("POST", "/api/push/test", [:], cookie: handset), single = tries
    waits = []; phone.send(message)
    for _ in 0..<50 where tries < 4 { try? await Task.sleep(for: .milliseconds(20)) }
    phone.transport = network
    check(reason.status == 503 && (reason.body["error"] as? String)?.contains("403 BadJwtToken") == true && offline.body["error"] as? String == "无法连接推送服务：连接超时" && single == 1 && tries == 4 && waits == [2, 10], "测试失败时说明原因；无法连接时同样再试两次")

    // 重新登录后沿用；退出、失效或移除后不再发送
    let begun = await call("POST", "/api/login/start", [:], cookie: handset), client = Authenticator.client("webauthn.get", begun.body["challenge"] as? String ?? "", phone.address), proof = mobile.data(host: host, flags: 0x05, attested: false)
    let entered = await call("POST", "/api/login/finish", ["id": mobile.id.base64URL, "clientData": client.base64URL, "authenticatorData": proof.base64URL, "signature": mobile.sign(proof, client).base64URL], cookie: handset)
    let fresh = entered.headers["Set-Cookie"].map { String($0.dropFirst("__Host-session=".count).prefix { $0 != ";" }) } ?? "", kept = await call("GET", "/api/push", cookie: fresh)
    check(entered.status == 200 && kept.body["on"] as? Bool == true, "同一浏览器重新登录后，仍接收通知")
    let reopened = open(), restarted = await call("GET", "/api/push", cookie: fresh, on: reopened)
    check(restarted.body["on"] as? Bool == true && restarted.body["key"] as? String == key, "重新启动后，密钥与订阅不变")
    var pad = Browser(); pad.endpoint = "https://fcm.googleapis.com/fcm/send/pad"
    _ = await call("POST", "/api/push", pad.body, cookie: tablet)
    let both = await attempt([], 2).count
    _ = await call("POST", "/api/push", pad.body, cookie: "second")
    let moves = phone.devices.map { $0.push?.map(\.endpoint) ?? [] }
    check(both == 2 && moves == [[browser.endpoint], [pad.endpoint]], "同一浏览器的订阅只记在最近登录的手机名下，不会重复收到")
    let gone = await attempt([.init(status: 410), .init(status: 410)], 2)
    check(gone.count == 2 && gone.waits.isEmpty && phone.devices.allSatisfy { !$0.receives } && open().devices.allSatisfy { !$0.receives }, "推送服务告知已失效时，删除订阅")
    _ = await call("POST", "/api/push", browser.body, cookie: fresh); _ = await call("POST", "/api/push", pad.body, cookie: "second")
    let switched = await call("POST", "/api/push/off", [:], cookie: fresh), after = phone.devices.map(\.receives)
    _ = await call("POST", "/api/push", browser.body, cookie: fresh); _ = await call("POST", "/api/logout", [:], cookie: fresh)
    let left = phone.devices.map(\.receives)
    // 重试等待期间移除手机，不再发送
    phone.pause = { _ in phone.remove(phone.devices[1]) }
    let last = await attempt([.init(status: 503)], 1).count
    check(switched.body["ok"] as? Bool == true && after == [false, true] && left == [false, true] && last == 1 && phone.devices.count == 1, "关闭或退出登录后不再接收；移除手机后，尚在重试的也不再发送")
    _ = await call("POST", "/api/push", browser.body, cookie: tablet)
    let resumed = phone.reaches
    phone.signOutAll()
    check(resumed && !phone.reaches && phone.devices.count == 1, "退出所有手机的登录后，不再发送通知")
    server.stop()

    let given = AppSettings.merge(Data("{\"phone\":{\"notify\":\"away\"}}".utf8)), odd = AppSettings.merge(Data("{\"phone\":{\"notify\":\"x\",\"port\":9000}}".utf8))
    check(given?.phone.notify == .away && odd?.phone.notify == .always && odd?.phone.port == 9000 && AppSettings().phone.notify == .always, "通知的设置可导入，无法识别时采用默认值")
    let script = await call("GET", "/sw.js"), module = await call("GET", "/push.js")
    check(script.status == 200 && module.status == 200 && script.headers["Content-Security-Policy"]?.contains("worker-src 'self'") == true, "提供通知所需的页面文件")

    // 手机页面的脚本
    let (context, run) = page(pages)
    let enabled = run("Push.enable()"), steady = run("Push.refresh()")
    context.evaluateScript("known = null")
    let revived = run("Push.refresh()")
    context.evaluateScript("known = null")
    let retried = run("Push.enable()")
    context.evaluateScript("key = 'other'")
    let rekeyed = run("Push.refresh()")
    check([enabled, steady, revived, retried, rekeyed] == [",e1,e1", "on,e1,e1", "on,e2,e2", ",e3,e3", "on,e4,e4"], "订阅已被宣告失效或密钥更换后，另行订阅，不再登记原来的")
    context.evaluateScript("broken = true")
    let disabled = run("Push.disable()")
    context.evaluateScript("broken = false")
    check(disabled == ",e4," && run("Push.disable()") == ",," && run("Push.refresh()") == "off,,", "关闭后不自动恢复；浏览器无法取消订阅时，仍已告知 Mac")
    let languages = [Language.chinese, .english].map { language in Language.$override.withValue(language) { WebPush.Message(title: L("测试通知"), body: "", tag: "x") } }.map { message in
        ((try? JSONSerialization.jsonObject(with: WebPush.payload(message, address: "https://my-mac.local"))) as? [String: Any])?["notification"] as? [String: Any]
    }.map { "\($0?["lang"] ?? "") \($0?["title"] ?? "")" }
    check(languages == ["zh-Hans 测试通知", "en \(Language.$override.withValue(.english) { L("测试通知") })"], "推送内容标明所用的语言 \(languages)")
    context.setObject(String(decoding: WebPush.payload(.init(title: "甲", body: "乙", tag: "x", session: "s"), address: "https://my-mac.local"), as: UTF8.self), forKeyedSubscript: "text" as NSString)
    context.evaluateScript("handlers.push({ data: { json: () => JSON.parse(text) }, waitUntil() {} }); handlers.push({ data: null, waitUntil() {} })")
    check(context.evaluateScript("shown.join()").toString() == "甲|x|乙|https://my-mac.local/?open=s,Sessions Helper||有新的通知|", "不支持声明式推送的浏览器由 sw.js 显示，每条一次；内容无法识别时也显示")
}
