import Foundation

struct UsageError: LocalizedError {
    var message: String
    var errorDescription: String? { message }
}

/// 执行一条用量命令并返回 JSON。实现可以是核心库，也可以是演示数据。
protocol UsageBackend: Sendable {
    func call(_ command: String, _ arguments: [String: Any]) throws -> Data
}

/// 核心库（core/，移植自 cc-switch）的调用。命令会阻塞，请勿在主线程直接调用。
final class CoreBackend: UsageBackend {
    init(database: String) throws {
        _ = try Self.unwrap(usage_core_open(Self.text(["dbPath": database])))
    }

    func call(_ command: String, _ arguments: [String: Any]) throws -> Data {
        try Self.unwrap(usage_core_call(command, Self.text(arguments)))
    }

    private static func text(_ object: [String: Any]) throws -> String {
        String(decoding: try JSONSerialization.data(withJSONObject: object), as: UTF8.self)
    }

    private static func unwrap(_ pointer: UnsafeMutablePointer<CChar>?) throws -> Data {
        guard let pointer else { throw UsageError(message: L("核心库没有返回结果")) }
        defer { usage_core_free(pointer) }
        let data = Data(bytes: pointer, count: strlen(pointer))
        guard let envelope = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw UsageError(message: L("核心库返回的内容无法解析")) }
        if let message = envelope["error"] as? String { throw UsageError(message: message) }
        return try JSONSerialization.data(withJSONObject: envelope["ok"] ?? NSNull(), options: .fragmentsAllowed)
    }
}

/// 带类型的命令。均为异步，在后台线程执行。
struct UsageClient: Sendable {
    let backend: any UsageBackend

    func run<T: Decodable>(_ command: String, _ arguments: [String: Any?] = [:], priority: TaskPriority = .userInitiated) async throws -> T {
        let backend = backend
        nonisolated(unsafe) let given = arguments.compactMapValues { $0 }
        return try await Task.detached(priority: priority) {
            try JSONDecoder().decode(T.self, from: backend.call(command, given))
        }.value
    }

    /// 没有返回值的命令。
    func perform(_ command: String, _ arguments: [String: Any?] = [:]) async throws {
        let backend = backend
        nonisolated(unsafe) let given = arguments.compactMapValues { $0 }
        _ = try await Task.detached(priority: .userInitiated) { try backend.call(command, given) }.value
    }

    private func range(_ range: UsageRange, _ scope: UsageScope) -> [String: Any?] {
        let (start, end) = range.resolve()
        return ["startDate": start, "endDate": end, "appType": scope.appType, "providerName": scope.providerName, "model": scope.model]
    }

    func summary(_ r: UsageRange, _ s: UsageScope = .init()) async throws -> UsageSummary { try await run("get_usage_summary", range(r, s)) }
    func summaryByApp(_ r: UsageRange, _ s: UsageScope = .init()) async throws -> [UsageSummaryByApp] { try await run("get_usage_summary_by_app", range(r, s)) }
    func trends(start: Int, end: Int, _ s: UsageScope = .init()) async throws -> [DailyStats] {
        try await run("get_usage_trends", ["startDate": start, "endDate": end, "appType": s.appType, "providerName": s.providerName, "model": s.model])
    }
    /// 最早有记录的日期（YYYY-MM-DD）
    func firstDate(_ s: UsageScope = .init()) async throws -> String? {
        try await run("get_usage_first_date", ["appType": s.appType, "providerName": s.providerName, "model": s.model])
    }
    func providers(_ r: UsageRange, _ s: UsageScope = .init()) async throws -> [ProviderStats] { try await run("get_provider_stats", range(r, s)) }
    func models(_ r: UsageRange, _ s: UsageScope = .init()) async throws -> [ModelStats] { try await run("get_model_stats", range(r, s)) }
    /// 有请求明细的会话，费用从高到低
    func sessions(start: Int, end: Int, app: String?) async throws -> [SessionStats] {
        try await run("get_session_stats", ["startDate": start, "endDate": end, "appType": app])
    }
    func slices(start: Int, end: Int, app: String?, session: String?, hourly: Bool) async throws -> [UsageSlice] {
        try await run("get_usage_slices", ["startDate": start, "endDate": end, "appType": app, "sessionId": session, "hourly": hourly])
    }
    func timing(start: Int, end: Int, app: String?, session: String?, hourly: Bool) async throws -> [UsageTiming] {
        try await run("get_usage_timing", ["startDate": start, "endDate": end, "appType": app, "sessionId": session, "hourly": hourly])
    }
    func summary(start: Int, end: Int, app: String?) async throws -> UsageSummary {
        try await run("get_usage_summary", ["startDate": start, "endDate": end, "appType": app])
    }
    /// page 从 0 开始
    func logs(_ filters: LogFilters, page: Int, pageSize: Int) async throws -> PaginatedLogs {
        let object = try JSONSerialization.jsonObject(with: JSONEncoder().encode(filters))
        return try await run("get_request_logs", ["filters": object, "page": page, "pageSize": pageSize])
    }
    func detail(_ requestID: String) async throws -> RequestLog? { try await run("get_request_detail", ["requestId": requestID]) }

    func pricing() async throws -> [ModelPricing] { try await run("get_model_pricing") }
    func savePricing(_ p: ModelPricing) async throws {
        try await perform("update_model_pricing", ["modelId": p.modelId, "displayName": p.displayName, "inputCost": p.inputCostPerMillion,
                                                    "outputCost": p.outputCostPerMillion, "cacheReadCost": p.cacheReadCostPerMillion,
                                                    "cacheCreationCost": p.cacheCreationCostPerMillion])
    }
    func deletePricing(_ modelID: String) async throws { try await perform("delete_model_pricing", ["modelId": modelID]) }

    /// 首次扫描可能需要数分钟，以低优先级进行。
    func sync() async throws -> SessionSyncResult { try await run("sync_session_usage", priority: .utility) }
    /// 将超过保留天数的明细汇总为每日合计，与 cc-switch 的启动维护一致
    func maintain(retainDays: Int) async throws { try await perform("maintain", ["retainDays": retainDays]) }
    func rebuildCodex() async throws -> SessionSyncResult { try await run("rebuild_codex_usage") }
    /// path 为 cc-switch.db；只读打开
    func importCCSwitch(path: String) async throws -> ImportResult { try await run("import_cc_switch", ["path": path]) }
}
