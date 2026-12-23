import Foundation
import Network
import os

struct WebRequest: Sendable {
    var method: String
    var path: String
    var query: [String: String]
    /// 名称一律小写
    var headers: [String: String]
    var body: Data
    /// 对方的地址，不含端口
    var peer: String

    var cookies: [String: String] {
        Dictionary((headers["cookie"] ?? "").split(separator: ";").compactMap { part -> (String, String)? in
            let pair = part.split(separator: "=", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            return pair.count == 2 ? (pair[0], pair[1]) : nil
        }, uniquingKeysWith: { a, _ in a })
    }
}

struct WebResponse: Sendable {
    var status = 200
    var type = "application/json"
    var headers: [String: String] = [:]
    var body = Data()

    static func json(_ value: Any, status: Int = 200) -> WebResponse {
        .init(status: status, headers: ["Cache-Control": "no-store"], body: (try? JSONSerialization.data(withJSONObject: value, options: .sortedKeys)) ?? Data("{}".utf8))
    }
    static func problem(_ status: Int, _ text: String) -> WebResponse { json(["error": text], status: status) }
}

/// 面向局域网的小型 HTTP/1.1 服务。只接受来自私有地址的连接；请求的大小、连接的数量与闲置时间都有上限。
final class WebServer: @unchecked Sendable {
    typealias Handler = @Sendable (WebRequest) async -> WebResponse

    private let queue = DispatchQueue(label: "SessionHelper.web")
    private let listener: NWListener
    private let handler: Handler
    private var links: [ObjectIdentifier: Link] = [:]
    private var stopped = false
    /// 各地址尚可使用的次数，随时间恢复
    private var budgets: [String: (left: Double, at: DispatchTime)] = [:]

    /// 浏览器打开页面约用六条连接，取主屏幕图标时另开一组；同一部手机还可能同时开着几个页面
    private static let maximumLinks = 72, maximumPerPeer = 24
    /// 调试级别，平时不写入磁盘
    fileprivate static let log = Logger(subsystem: "com.amia.sessionhelper", category: "phone")
    fileprivate static let maximumHeader = 16 << 10, maximumBody = 64 << 10, maximumLines = 80, idle = 40.0, patience = 30.0, first = 10.0

    /// identity 为 nil 时不加密，仅用于向尚未信任证书的手机提供证书。loopback 为只在本机内监听，供测试使用。
    init(port: UInt16, identity: SecIdentity?, loopback: Bool = false, handler: @escaping Handler) throws {
        let tcp = NWProtocolTCP.Options()
        tcp.enableKeepalive = true
        tcp.keepaliveIdle = 30
        tcp.noDelay = true
        let parameters: NWParameters
        if let identity {
            guard let wrapped = sec_identity_create(identity) else { throw LocalCertificate.Failure(text: L("证书无法载入")) }
            let tls = NWProtocolTLS.Options()
            sec_protocol_options_set_local_identity(tls.securityProtocolOptions, wrapped)
            sec_protocol_options_set_min_tls_protocol_version(tls.securityProtocolOptions, .TLSv12)
            sec_protocol_options_add_tls_application_protocol(tls.securityProtocolOptions, "http/1.1")
            parameters = NWParameters(tls: tls, tcp: tcp)
        } else { parameters = NWParameters(tls: nil, tcp: tcp) }
        parameters.allowLocalEndpointReuse = true
        (parameters.defaultProtocolStack.internetProtocol as? NWProtocolIP.Options)?.version = .v4
        guard let port = NWEndpoint.Port(rawValue: port), port.rawValue > 0 else { throw LocalCertificate.Failure(text: L("端口无效")) }
        if loopback {
            parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: port)
            listener = try NWListener(using: parameters)
        } else { listener = try NWListener(using: parameters, on: port) }
        self.handler = handler
    }

    /// report：开始监听时为 nil，失败时为原因
    func start(_ report: @escaping @Sendable (String?) -> Void) {
        listener.stateUpdateHandler = { state in
            switch state {
            case .ready: report(nil)
            case .failed(let error), .waiting(let error):
                if case .posix(let code) = error, code == .EADDRINUSE { report(L("端口已被其他程序占用")) } else { report(error.localizedDescription) }
            default: break
            }
        }
        // 停止之后仍可能送来已接受的连接，须明确断开，否则会一直留着
        listener.newConnectionHandler = { [weak self] connection in if let self { self.accept(connection) } else { connection.cancel() } }
        listener.start(queue: queue)
    }

    func stop() {
        listener.cancel()
        queue.async { [self] in
            stopped = true
            links.values.forEach { $0.close() }
            links = [:]
        }
    }

    private func accept(_ connection: NWConnection) {
        guard !stopped, case .hostPort(let host, _) = connection.endpoint, let peer = Self.address(host), Self.isLocal(peer), spend(4, peer) else {
            Self.log.debug("已拒绝一条连接")
            return connection.cancel()
        }
        // 同一地址的连接已满时，让出其中空闲最久的一条；浏览器会按需重新连接
        let own = links.values.filter { $0.peer == peer }
        if own.count >= Self.maximumPerPeer {
            guard let idle = own.filter({ !$0.isWorking }).min(by: { $0.quietSince < $1.quietSince }) else {
                Self.log.debug("同一地址的连接已满")
                return connection.cancel()
            }
            idle.close()
        }
        // 已满时让出占用最多的地址中空闲最久的一条，不使他人以空连接挡住新来的手机
        if links.count >= Self.maximumLinks {
            let counts = Dictionary(grouping: links.values, by: \.peer).mapValues(\.count)
            guard let idle = links.values.filter({ !$0.isWorking }).max(by: { (counts[$0.peer]!, $1.quietSince) < (counts[$1.peer]!, $0.quietSince) }) else { return connection.cancel() }
            idle.close()
        }
        let link = Link(connection, peer: peer, queue: queue, spend: { [weak self] in self?.spend(1, peer) ?? false }, handler: handler)
        links[ObjectIdentifier(link)] = link
        link.ended = { [weak self, weak link] in if let link { self?.links[ObjectIdentifier(link)] = nil } }
        link.start()
    }

    /// 每个地址每秒至多约四十次请求，可短时超出。手机正常使用远低于此。
    private func spend(_ cost: Double, _ peer: String) -> Bool {
        let now = DispatchTime.now(), limit = 160.0
        if budgets.count > 256 { budgets = budgets.filter { Double(now.uptimeNanoseconds - $0.value.at.uptimeNanoseconds) / 1e9 < limit / 40 } }
        let last = budgets[peer] ?? (limit, now), left = min(limit, last.left + Double(now.uptimeNanoseconds - last.at.uptimeNanoseconds) / 1e9 * 40)
        budgets[peer] = (max(0, left - cost), now)
        return left >= cost
    }

    private static func address(_ host: NWEndpoint.Host) -> String? {
        if case .ipv4(let address) = host { return address.rawValue.map(String.init).joined(separator: ".") }
        return nil
    }

    /// 本机与私有网段（RFC 1918、链路本地）
    static func isLocal(_ address: String) -> Bool {
        let parts = address.split(separator: ".").compactMap { UInt8($0) }
        guard parts.count == 4 else { return false }
        return parts[0] == 10 || parts[0] == 127 || (parts[0] == 172 && (16...31).contains(parts[1])) || (parts[0] == 192 && parts[1] == 168) || (parts[0] == 169 && parts[1] == 254)
    }
}

/// 一条连接。所有状态只在服务的队列中访问。
private final class Link: @unchecked Sendable {
    let peer: String
    var ended: (() -> Void)?
    private let connection: NWConnection
    private let queue: DispatchQueue
    private let handler: WebServer.Handler
    private let spend: () -> Bool
    /// 最近一次收发的时刻
    private(set) var quietSince = DispatchTime.now()
    var isWorking: Bool { work != nil }
    private var buffer = Data()
    /// 已解析的请求头，等待正文到齐
    private var head: (request: WebRequest, length: Int, keep: Bool)?
    /// 已查找过请求头结尾的字节数
    private var searched = 0
    /// 整条连接共用一个定时器：反复新建的话，取消的仍会留到各自的期限
    private let timer: DispatchSourceTimer
    private var late: (() -> Void)?
    /// 正在处理的请求；为 nil 时才解析下一个
    private var work: Task<Void, Never>?
    /// 已作最后一次答复，发完即断开
    private var ending = false
    private var closed = false

    init(_ connection: NWConnection, peer: String, queue: DispatchQueue, spend: @escaping () -> Bool, handler: @escaping WebServer.Handler) {
        (self.connection, self.peer, self.queue, self.spend, self.handler) = (connection, peer, queue, spend, handler)
        timer = DispatchSource.makeTimerSource(queue: queue)
    }

    func start() {
        connection.stateUpdateHandler = { [weak self] state in
            switch state {
            case .failed(let error):
                // 对方不接受证书时，只有此处能够得知
                WebServer.log.debug("连接失败：\(String(describing: error), privacy: .public)")
                self?.close()
            case .cancelled: self?.close()
            default: break
            }
        }
        timer.setEventHandler { [weak self] in
            guard let self else { return }
            if let late = self.late { late() } else { self.close() }
        }
        // 尚未发来过完整请求的，时限较短
        watch(WebServer.first)
        timer.resume()
        connection.start(queue: queue)
        receive()
    }

    func close() {
        guard !closed else { return }
        closed = true
        timer.cancel()
        late = nil
        work?.cancel()
        connection.stateUpdateHandler = nil
        connection.cancel()
        ended?()
    }

    private func watch(_ seconds: Double, _ late: (() -> Void)? = nil) {
        quietSince = .now()
        self.late = late
        timer.schedule(deadline: .now() + seconds, leeway: .milliseconds(500))
    }

    /// 处理请求期间也继续接收，以便得知对方已断开。
    private func receive() {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 32 << 10) { [weak self] data, _, complete, error in
            guard let self, !self.closed else { return }
            if let data, !data.isEmpty {
                // 自收到第一个字节起，整个请求须在时限内到齐；此后逐字节拖延不能延长时限
                if self.buffer.isEmpty, self.head == nil, self.work == nil { self.watch(WebServer.idle) }
                self.buffer.append(data)
                guard self.buffer.count <= WebServer.maximumHeader + WebServer.maximumBody else { return self.close() }
                self.advance()
            }
            if self.closed { return }
            if complete || error != nil { return self.close() }
            self.receive()
        }
    }

    /// 请求完整时交付处理；同一连接上的请求依次进行。
    private func advance() {
        guard work == nil, !ending, !closed else { return }
        if head == nil {
            // 只查找新到的部分；结尾标记可能跨在两次接收之间
            let from = buffer.startIndex + max(0, searched - 3)
            guard let end = buffer.range(of: Data("\r\n\r\n".utf8), in: from..<buffer.endIndex) else {
                searched = buffer.count
                if buffer.count > WebServer.maximumHeader { reject(431, L("请求头过长")) }
                return
            }
            searched = 0
            guard end.lowerBound - buffer.startIndex <= WebServer.maximumHeader else { return reject(431, L("请求头过长")) }
            let text = String(data: buffer[..<end.lowerBound], encoding: .utf8)
            buffer = Data(buffer[end.upperBound...])
            guard let text else { return reject(400, L("请求无效")) }
            guard parse(text) else { return }
        }
        guard let head, buffer.count >= head.length else { return }
        var request = head.request
        request.body = Data(buffer.prefix(head.length))
        buffer = Data(buffer.dropFirst(head.length))
        self.head = nil
        guard spend() else { return reject(429, L("请求过于频繁")) }
        let headOnly = request.method == "HEAD", keep = head.keep
        watch(WebServer.patience) { [weak self] in self?.reply(.problem(503, L("处理超时")), headOnly: headOnly, keep: false) }
        work = Task { [handler, queue] in
            let response = await handler(request)
            queue.async { [weak self] in
                // 已超时或断开的不再答复
                guard let self, !self.ending, !self.closed else { return }
                self.reply(response, headOnly: headOnly, keep: keep)
            }
        }
    }

    /// 解析请求头。无效时已作答复，返回假。
    private func parse(_ text: String) -> Bool {
        var lines = text.components(separatedBy: "\r\n")
        let first = lines.removeFirst().split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        guard lines.count <= WebServer.maximumLines, first.count == 3, first[2] == "HTTP/1.1" || first[2] == "HTTP/1.0", first[1].hasPrefix("/"), ["GET", "HEAD", "POST"].contains(first[0]) else { reject(400, L("请求无效")); return false }
        var headers: [String: String] = [:]
        for line in lines {
            guard let colon = line.firstIndex(of: ":"), colon != line.startIndex, !line.hasPrefix(" "), !line.hasPrefix("\t") else { reject(400, L("请求无效")); return false }
            let name = line[..<colon].lowercased(), value = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
            // 长度或主机名重复时含义不明，一律拒绝
            if headers[name] != nil, ["content-length", "host", "transfer-encoding"].contains(name) { reject(400, L("请求无效")); return false }
            headers[name] = headers[name].map { $0 + (name == "cookie" ? "; " : ", ") + value } ?? value
        }
        guard headers["transfer-encoding"] == nil else { reject(411, L("不支持分块传输")); return false }
        let given = headers["content-length"] ?? "0"
        guard !given.isEmpty, given.allSatisfy({ $0.isASCII && $0.isNumber }), let length = Int(given) else { reject(400, L("请求无效")); return false }
        guard length <= WebServer.maximumBody else { reject(413, L("请求过大")); return false }
        let parts = URLComponents(string: "http://x" + first[1])
        let query = Dictionary((parts?.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { a, _ in a })
        head = (WebRequest(method: first[0], path: parts?.path ?? "", query: query, headers: headers, body: Data(), peer: peer), length, first[2] == "HTTP/1.1" && headers["connection"]?.lowercased() != "close")
        return true
    }

    private func reject(_ status: Int, _ text: String) { reply(.problem(status, text), headOnly: false, keep: false) }

    private func reply(_ response: WebResponse, headOnly: Bool, keep: Bool) {
        guard !closed, !ending else { return }
        ending = !keep
        if ending { work?.cancel() }
        var headers = response.headers
        headers["Content-Type"] = response.type + (response.type.hasPrefix("text/") || response.type.hasSuffix("json") || response.type.hasSuffix("javascript") ? "; charset=utf-8" : "")
        headers["Content-Length"] = String(response.body.count)
        headers["Connection"] = keep ? "keep-alive" : "close"
        headers["X-Content-Type-Options"] = "nosniff"
        headers["Referrer-Policy"] = "no-referrer"
        let reason = [200: "OK", 400: "Bad Request", 401: "Unauthorized", 403: "Forbidden", 404: "Not Found", 405: "Method Not Allowed", 411: "Length Required", 413: "Content Too Large", 429: "Too Many Requests", 431: "Request Header Fields Too Large", 503: "Service Unavailable"][response.status] ?? "Status"
        let text = "HTTP/1.1 \(response.status) \(reason)\r\n" + headers.sorted { $0.key < $1.key }.map { "\($0.key): \($0.value)\r\n" }.joined() + "\r\n"
        watch(WebServer.idle)
        connection.send(content: Data(text.utf8) + (headOnly ? Data() : response.body), completion: .contentProcessed { [weak self] error in
            guard let self, !self.closed else { return }
            guard keep, error == nil else { return self.close() }
            self.work = nil
            self.watch(WebServer.idle)
            // 对方可能已接连发来下一个请求
            self.advance()
        })
    }
}
