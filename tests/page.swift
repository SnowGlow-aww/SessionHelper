import CryptoKit
import WebKit
@testable import SessionHelper

/// 手机页面：在系统自带的网页引擎中实际运行，所接的设置、登录与订阅均为真实的。网页从不显示，动画随即完成。
@MainActor
func pageTests() async {
    let host = PhoneAccess.host, folder = NSTemporaryDirectory() + "page-\(UUID().uuidString)", path = folder + "/phone.json", mobile = Authenticator()
    defer { try? FileManager.default.removeItem(atPath: folder) }
    write(path, text(["user": Data(count: 32).base64EncodedString(), "certificates": [String: Any](), "logins": [Any](), "devices": [["id": UUID().uuidString, "name": "手机", "host": host, "added": 0,
        "credential": ["id": mobile.id.base64EncodedString(), "key": mobile.key.publicKey.rawRepresentation.base64EncodedString(), "counter": 0, "synced": true] as [String: Any]] as [String: Any]]]))
    let settings = SettingsStore(defaults: nil), store = UsageStore(client: UsageClient(backend: DemoBackend()))
    // 演示数据：明细的条数与同一范围的请求数一致，配图上两处才对得上
    let shown = UsageClient(backend: DemoBackend()), end = 1_798_000_000, start = end - 7 * 86400
    for app in [nil, "codex"] {
        let filters = LogFilters(appType: app, startDate: start, endDate: end), count = try? await shown.summary(start: start, end: end, app: app).totalRequests
        let first = try? await shown.logs(filters, page: 0, pageSize: 50), last = try? await shown.logs(filters, page: Int(count ?? 0) / 50, pageSize: 50), past = try? await shown.logs(filters, page: 9_999, pageSize: 50)
        check(count.map { $0 > 100 } == true && first.map { Int($0.total) } == count.map { Int($0) } && first?.data.count == 50 && last?.data.count == Int(count ?? 0) % 50 && past?.data.isEmpty == true
            && first?.data.allSatisfy { app == nil || $0.appType == app } == true, "演示数据的明细条数与请求数一致 \(count.map { Int($0) } ?? -1)")
    }
    settings.value.phone.enabled = true
    let data = PhoneData(settings: settings, store: store, monitor: DemoPerformance.model(settings))
    data.receive(DemoSessions.snapshot())
    let phone = PhoneAccess(settings: settings, data: data, path: path, pages: (#filePath as NSString).deletingLastPathComponent + "/../phone", loopback: true)

    // 网页经不加密的回环端口访问；在此补上主机名与登录的凭据，并代为以通行密钥签名
    var cookie = ""
    func ask(_ request: WebRequest, _ body: [String: String]? = nil) async -> WebResponse {
        var request = request
        request.headers.merge(["host": String(phone.address.dropFirst(8)), "origin": phone.address, "cookie": "__Host-session=\(cookie)"]) { $1 }
        if let body { request.body = try! JSONSerialization.data(withJSONObject: body) }
        let response = await phone.answer(request)
        if let given = response.headers["Set-Cookie"] { cookie = String(given.dropFirst("__Host-session=".count).prefix { $0 != ";" }) }
        return response
    }
    func serve(_ request: WebRequest) async -> WebResponse {
        guard request.path == "/api/login/finish" else { return await ask(request) }
        var start = request
        start.path = "/api/login/start"
        let given = (try? JSONSerialization.jsonObject(with: await ask(start, [:]).body)) as? [String: Any], client = Authenticator.client("webauthn.get", given?["challenge"] as? String ?? "", phone.address), proof = mobile.data(host: host, flags: 0x05, attested: false)
        return await ask(request, ["id": mobile.id.base64URL, "clientData": client.base64URL, "authenticatorData": proof.base64URL, "signature": mobile.sign(proof, client).base64URL])
    }
    let server = try! WebServer(port: UInt16(testPort + 1), identity: nil, loopback: true) { await serve($0) }
    server.start { _ in }
    defer { server.stop() }

    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = .nonPersistent()
    configuration.preferences.inactiveSchedulingPolicy = .none
    // 页面的脚本在全局中定义了许多名称，以下均收在 probe 之中
    configuration.userContentController.addUserScript(.init(source: """
    window.probe = (() => {
    Object.defineProperty(document, "hidden", { get: () => false });
    window.requestAnimationFrame = (work) => setTimeout(() => work(performance.now()), 4);
    // 动画随即到达终点，其后停留与否、能否撤去仍由引擎决定
    const animate = Element.prototype.animate;
    Element.prototype.animate = function (...given) { const run = animate.apply(this, given); setTimeout(() => { run.finish(); run.onfinish?.(); }, 4); return run; };
    const blank = new Uint8Array(20).buffer; let subscription = null, made = 0;
    window.PublicKeyCredential = function () {}; window.PushManager = 1; window.Notification = { permission: "granted", requestPermission: async () => "granted" };
    Object.defineProperty(navigator, "credentials", { value: { get: async () => ({ rawId: blank, response: { clientDataJSON: blank, authenticatorData: blank, signature: blank } }) } });
    const pushManager = { getSubscription: async () => subscription, subscribe: async ({ applicationServerKey }) => { const endpoint = "https://web.push.apple.com/" + ++made; return subscription = { endpoint, options: { applicationServerKey }, toJSON: () => ({ endpoint, keys: { p256dh: "\(P256.KeyAgreement.PrivateKey().publicKey.x963Representation.base64URL)", auth: "\(Data(count: 16).base64URL)" } }), unsubscribe: async () => { subscription = null; return true; } }; } };
    Object.defineProperty(navigator, "serviceWorker", { value: { register: async () => {}, ready: Promise.resolve({ pushManager }), getRegistration: async () => ({ pushManager }) } });
    const pause = (time) => new Promise((done) => setTimeout(done, time)), one = (rule) => document.querySelector(`main:not(.leaving) ${rule}`), key = (name) => one(`[data-key="${name}"]`), title = () => one("h1")?.textContent;
    // 以时间而不以次数为限：页面不在前台时，定时器会放慢到每秒一次或更久
    const until = async (test) => { for (const end = performance.now() + 5000; performance.now() < end;) { const found = test(); if (found) return found; await pause(20); } return null; };
    const press = async (name) => { (await until(() => key(name))).click(); await pause(80); }, tab = async (i) => { document.querySelectorAll("nav button")[i].click(); await pause(80); };
    const enter = async () => { (await until(() => document.querySelector(".gate .primary"))).click(); await until(() => document.querySelector("[data-session]")); await pause(80); };
    return { pause, one, key, title, until, press, tab, enter };
    })();
    """, injectionTime: .atDocumentStart, forMainFrameOnly: true))
    let view = WKWebView(frame: .init(x: 0, y: 0, width: 390, height: 844), configuration: configuration)
    func run(_ script: String) async -> [String] {
        do { return (try await view.callAsyncJavaScript("const { pause, one, key, title, until, press, tab, enter } = probe; return (await (async () => { \(script) })()).map(String)", contentWorld: .page) as? [String]) ?? [] } catch { return ["\((error as NSError).userInfo["WKJavaScriptExceptionMessage"] ?? error)"] }
    }
    view.load(URLRequest(url: URL(string: "http://localhost:\(testPort + 1)/")!))
    for _ in 0..<100 { if await run("return [document.readyState === 'complete' && typeof probe]") == ["object"] { break }; try? await Task.sleep(for: .milliseconds(50)) }

    let first = await run("await enter(); return [title(), one('[data-id=waiting] h2 .num')?.textContent]"), subscribed = phone.devices[0].receives
    phone.signOutAll()
    let left = await run("await until(() => document.querySelector('.gate .primary')); return [document.querySelectorAll('nav').length]"), stopped = phone.devices[0].receives
    _ = await run("await enter(); return []")
    for _ in 0..<50 where !phone.devices[0].receives { try? await Task.sleep(for: .milliseconds(20)) }
    check(first == ["会话", "1"] && subscribed && left == ["0"] && !stopped && phone.devices[0].receives, "手机页面：登录后补上通知的订阅；退出后在同一页面中重新登录，同样补上 \(first)")

    // 打开“按时段免打扰”后多出三项，其余各项仍须可用
    let grown = await run("""
    await tab(3); await press("section/alerts"); await press("group/alerts/免打扰"); await press("alerts.quietHours"); await until(() => key("alerts.quietFrom"));
    const count = document.querySelectorAll('[data-key="alerts.muted"]').length, input = () => one('input[data-key="alerts.waitingDelay"]').value, before = input();
    await press("alerts.question"); await press("alerts.waitingDelay/more"); await pause(700); await press("group/alerts/运行情况");
    const now = [count, before, input(), key("alerts.question").getAttribute("aria-checked"), key("group/alerts/运行情况").getAttribute("aria-expanded"), key("alerts.finished").offsetHeight > 0];
    await press("alerts.quietHours"); await until(() => !key("alerts.quietFrom")); return [...now, !key("alerts.quietTo"), !!key("alerts.muted")];
    """)
    check(grown == ["1", "2", "3", "false", "true", "true", "true", "true"] && !settings.value.alerts.question && settings.value.alerts.waitingDelay == 3 && !settings.value.alerts.quietHours, "手机页面：设置的项目增减后，其余各项照常显示与更改 \(grown)")
    let folded = await run("""
    const id = "group/alerts/运行情况", tall = () => one(`[data-fold="${id}"]`).offsetHeight, open = tall(); await press(id); const shut = tall(); await press(id); return [open > 100, shut, tall() === open];
    """)
    check(folded == ["true", "0", "true"], "手机页面：收起后可再次展开 \(folded)")

    // 历史记录：连点返回只算一次；在其他标签中前进，所见与历史一致
    let moved = await run("""
    const back = document.querySelector(".back"); back.click(); back.click(); await pause(300); const once = title(); await press("section/alerts"); await tab(0); await pause(200); history.forward(); await pause(300); const ahead = title();
    back.click(); await pause(300); await press("section/appearance"); back.click(); await pause(300); return [once, ahead, title()];
    """)
    check(moved == ["设置", "提醒", "设置"], "手机页面：返回与前进 \(moved)")

    // 自定义的时间范围
    let year = Calendar.current.component(.year, from: Date())
    let ranges = await run("""
    const choose = async (from, to) => { await tab(2); document.querySelector(".range").click(); document.querySelector('[data-value="custom"]').click(); const live = document.querySelector(".popover .switch"); if (live.getAttribute("aria-checked") === "true") live.click();
      document.getElementById("from").value = from; document.getElementById("to").value = to; document.querySelector(".popover form").requestSubmit(); await pause(100); return document.querySelector(".popover .warn").textContent || document.querySelector(".range span").textContent; };
    return [await choose("\(year - 1)-02-03T10:00", "\(year)-02-03T10:00"), await choose("\(year - 1)-02-03T10:00", "\(year - 1)-02-03T12:00"), await choose("\(year - 1)-02-03T10:00", "\(year + 60)-02-03T10:00")];
    """)
    check(ranges.count == 3 && ranges[0] == "\(year - 1)/2/3 – \(year)/2/3" && ranges[1].hasPrefix("\(year - 1)/2/3 ") && ranges[1].components(separatedBy: "/2/3").count == 2 && ranges[2] == "结束时间须在一年以内", "手机页面：跨年的范围写明年份，过晚的结束时间就地说明 \(ranges)")
}
