import Foundation

/// 取回一个网址的全部内容。测试时可换成固定数据。
typealias WebFetch = @Sendable (URL) async throws -> Data

/// 汇率与模型价格目录的网络请求。除此之外，只有发往手机的通知会访问互联网（见 WebPush）。请求不携带任何用户信息，也不保存 Cookie 与缓存。
enum Web {
    /// 模型目录实际只有几 MB，超过此值视为异常响应
    static let maximumBytes = 32 * 1024 * 1024

    private static let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        // 连接或传输停顿 15 秒即放弃；模型目录在较慢的网络下读完需要更久，因此总时长放宽到 60 秒
        configuration.timeoutIntervalForRequest = 15
        configuration.timeoutIntervalForResource = 60
        configuration.httpShouldSetCookies = false
        configuration.httpCookieAcceptPolicy = .never
        configuration.urlCache = nil
        configuration.httpAdditionalHeaders = ["User-Agent": "usage-client/1.0", "Accept": "application/json"]
        return URLSession(configuration: configuration)
    }()

    static let get: WebFetch = { url in
        do { return try await load(url) } catch let error as URLError { throw UsageError(message: describe(error)) }
    }

    private static func load(_ url: URL) async throws -> Data {
        let (bytes, response) = try await session.bytes(from: url)
        if let status = (response as? HTTPURLResponse)?.statusCode, !(200..<300).contains(status) { throw UsageError(message: "HTTP \(status)") }
        if response.expectedContentLength > Int64(maximumBytes) { throw UsageError(message: L("返回的内容过大")) }
        return try await collect(bytes, limit: maximumBytes)
    }

    /// 系统给出的说明随应用的语言设置变化，常见情况在此统一为中文。
    static func describe(_ error: URLError) -> String {
        switch error.code {
        case .timedOut: return L("连接超时")
        case .notConnectedToInternet: return L("未连接到互联网")
        case .cannotFindHost, .dnsLookupFailed: return L("无法解析服务器地址")
        case .cannotConnectToHost: return L("无法连接到服务器")
        case .networkConnectionLost: return L("网络连接已中断")
        case .secureConnectionFailed, .serverCertificateUntrusted, .serverCertificateHasBadDate, .serverCertificateHasUnknownRoot, .serverCertificateNotYetValid: return L("无法建立安全连接")
        default: return error.localizedDescription
        }
    }

    /// 边读边检查大小：未声明长度的响应也不会被整体读入内存。
    static func collect<Bytes: AsyncSequence>(_ bytes: Bytes, limit: Int) async throws -> Data where Bytes.Element == UInt8 {
        var data = Data()
        var chunk: [UInt8] = []
        chunk.reserveCapacity(65_536)
        for try await byte in bytes {
            chunk.append(byte)
            guard chunk.count == 65_536 else { continue }
            data.append(contentsOf: chunk)
            chunk.removeAll(keepingCapacity: true)
            if data.count > limit { throw UsageError(message: L("返回的内容过大")) }
        }
        data.append(contentsOf: chunk)
        if data.count > limit { throw UsageError(message: L("返回的内容过大")) }
        return data
    }
}
