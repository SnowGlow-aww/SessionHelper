import Foundation

/// 虚构的用量数据，用于界面截图与测试。同样的参数总是得到同样的结果。
final class DemoBackend: UsageBackend, @unchecked Sendable {
    private struct Profile { var app: String; var provider: String; var model: String; var effort: String; var weight: Double; var input: Double; var output: Double }
    private static let profiles = [
        Profile(app: "claude", provider: "Claude (Session)", model: "claude-opus-5-6", effort: "xhigh", weight: 1, input: 5, output: 25),
        Profile(app: "claude", provider: "Claude (Session)", model: "claude-haiku-5-5", effort: "high", weight: 0.45, input: 1, output: 5),
        Profile(app: "claude", provider: "Claude (Session)", model: "claude-sonnet-5-6", effort: "medium", weight: 0.3, input: 3, output: 15),
        Profile(app: "codex", provider: "Codex (Session)", model: "gpt-5-codex", effort: "high", weight: 0.25, input: 1.25, output: 10),
        Profile(app: "agy", provider: "Antigravity (Session)", model: "gemini-4-neon", effort: "high", weight: 0.2, input: 2, output: 12),
        Profile(app: "claude", provider: "Claude (Session)", model: "claude-opus-5-6", effort: "high", weight: 0.35, input: 5, output: 25),
    ]

    private let lock = NSLock()
    private var pricing: [[String: Any]] = Dictionary(grouping: profiles, by: \.model).values.map { $0[0] }.sorted { $0.model < $1.model }.map {
        ["modelId": $0.model, "displayName": $0.model, "inputCostPerMillion": MoneyFormat.trimmed($0.input, digits: 4), "outputCostPerMillion": MoneyFormat.trimmed($0.output, digits: 4),
         "cacheReadCostPerMillion": MoneyFormat.trimmed($0.input / 10, digits: 4), "cacheCreationCostPerMillion": MoneyFormat.trimmed($0.input * 1.25, digits: 4)]
    }
    private var catalog: [String: Any] = ["source": "models.dev", "autoSyncEnabled": false, "includeCommonModels": true, "selectedModelKeys": [String](), "excludedCommonModelKeys": [String]()]

    func call(_ command: String, _ a: [String: Any]) throws -> Data {
        lock.lock()
        defer { lock.unlock() }
        let value: Any
        switch command {
        case "get_usage_summary": value = summary(cells(a))
        case "get_usage_summary_by_app":
            value = Dictionary(grouping: cells(a), by: \.profile.app).sorted { $0.key < $1.key }.map { ["appType": $0.key, "summary": summary($0.value)] as [String: Any] }
        case "get_usage_trends": value = trends(a)
        case "get_usage_first_date": value = Self.day.string(from: Date().addingTimeInterval(-200 * 86400))
        case "get_provider_stats":
            value = Dictionary(grouping: cells(a), by: \.profile.provider).sorted { $0.key < $1.key }.map { group($0.value).merging(["providerId": "_session", "appType": $0.value[0].profile.app, "providerName": $0.key, "avgLatencyMs": 9200]) { $1 } }
        case "get_model_stats":
            value = Dictionary(grouping: cells(a), by: \.profile.model).sorted { $0.key < $1.key }.map { item -> [String: Any] in
                let total = item.value.reduce(0) { $0 + $1.cost }, count = item.value.reduce(0) { $0 + $1.requests }
                return group(item.value).merging(["model": item.key, "avgCostPerRequest": String(total / Double(max(count, 1)))]) { $1 }
            }
        case "get_session_stats":
            value = Dictionary(grouping: cells(a), by: \.session).sorted { $0.key < $1.key }.map { item -> [String: Any] in
                let s = group(item.value), app = Self.sessions.first { $0.id == item.key }!.app
                return ["sessionId": item.key, "appType": app, "requestCount": s["requestCount"]!, "totalTokens": s["totalTokens"]!, "totalCost": s["totalCost"]!, "cacheReadTokens": s["cacheReadTokens"]!,
                        "cacheableInputTokens": s["cacheableInputTokens"]!, "firstAt": Int(item.value.map(\.date).min()!.timeIntervalSince1970), "lastAt": Int(item.value.map(\.date).max()!.timeIntervalSince1970)]
            }
        case "get_usage_slices":
            let hourly = a["hourly"] as? Bool ?? false
            value = Dictionary(grouping: cells(a)) { "\((hourly ? Self.hour : Self.day).string(from: $0.date))|\($0.profile.app)|\($0.profile.model)|\($0.profile.effort)" }.sorted { $0.key < $1.key }.map { item -> [String: Any] in
                let s = summary(item.value), p = item.value[0].profile
                var row: [String: Any] = ["bucket": String(item.key.split(separator: "|")[0]), "appType": p.app, "model": p.model, "requestCount": s["totalRequests"]!, "totalTokens": s["realTotalTokens"]!,
                                          "freshInputTokens": s["totalInputTokens"]!, "outputTokens": s["totalOutputTokens"]!, "cacheReadTokens": s["totalCacheReadTokens"]!, "cacheCreationTokens": s["totalCacheCreationTokens"]!, "totalCost": s["totalCost"]!]
                if !p.effort.isEmpty { row["reasoningEffort"] = p.effort }
                return row
            }
        case "get_usage_timing":
            let hourly = a["hourly"] as? Bool ?? false, all = cells(a)
            // 每个模型与 effort 各有固定的速度，合计由各项得出
            func seed(_ cell: Cell) -> Int { (cell.profile.model + cell.profile.effort).unicodeScalars.reduce(0) { ($0 * 31 + Int($1.value)) % 997 } }
            func row(_ level: String, _ key: [String], _ items: [Cell]) -> [String: Any] {
                let requests = max(1, items.reduce(0) { $0 + $1.requests })
                func average(_ value: (Int) -> Int) -> Int { items.reduce(0) { $0 + value(seed($1)) * $1.requests } / requests }
                return ["level": level, "key": key, "speedOutputTokens": items.reduce(0) { $0 + $1.output }, "speedDurationMs": items.reduce(0) { $0 + $1.output * (11 + seed($1) % 7) },
                        "firstTokenMs": average { 1300 + $0 % 9 * 130 }, "firstTokenSamples": requests, "durationMs": average { 7000 + $0 % 7 * 900 }, "durationSamples": requests, "estimated": true]
            }
            func grouped(_ level: String, _ key: (Cell) -> [String]) -> [[String: Any]] { Dictionary(grouping: all, by: key).map { row(level, $0.key, $0.value) } }
            value = [row("total", [], all)] + grouped("bucket") { [(hourly ? Self.hour : Self.day).string(from: $0.date)] } + grouped("app") { [$0.profile.app] }
                + grouped("model") { [$0.profile.app, $0.profile.model] } + grouped("session") { [$0.session] } + grouped("effort") { [$0.profile.app, $0.profile.model, $0.profile.effort] }
        case "get_request_logs": value = logs(a)
        case "get_request_detail": value = log(Int((a["requestId"] as? String)?.split(separator: "-").last ?? "0") ?? 0)
        case "get_model_pricing": value = pricing
        case "update_model_pricing":
            pricing.removeAll { $0["modelId"] as? String == a["modelId"] as? String }
            pricing.append(["modelId": a["modelId"] ?? "", "displayName": a["displayName"] ?? "", "inputCostPerMillion": a["inputCost"] ?? "0", "outputCostPerMillion": a["outputCost"] ?? "0",
                            "cacheReadCostPerMillion": a["cacheReadCost"] ?? "0", "cacheCreationCostPerMillion": a["cacheCreationCost"] ?? "0"])
            value = NSNull()
        case "delete_model_pricing":
            pricing.removeAll { $0["modelId"] as? String == a["modelId"] as? String }
            value = NSNull()
        case "get_models_dev_sync_config": value = ["config": catalog, "configPath": "model-pricing.json"]
        case "save_models_dev_sync_config": catalog = a["config"] as? [String: Any] ?? catalog; value = NSNull()
        case "record_models_dev_sync_result": value = 0
        case "sync_session_usage", "rebuild_codex_usage":
            value = ["imported": 12, "skipped": 0, "filesScanned": 86, "suspectedDuplicates": 0, "deferredFiles": 0, "errors": [String]()] as [String: Any]
        case "import_cc_switch": value = ["requests": 1200, "dailyRollups": 90, "pricing": 40, "syncedFiles": 300]
        case "maintain": value = NSNull()
        default: throw UsageError(message: L("演示数据不支持 \(command)"))
        }
        return try JSONSerialization.data(withJSONObject: value, options: .fragmentsAllowed)
    }

    /// 虚构的会话。weight 为用量的相对大小，models 为其使用的 profiles 序号
    static var sessions: [(id: String, name: String, app: String, weight: Double, models: [Int])] { [
        ("1", L("重构登录流程"), "claude", 1, [0, 1, 5]), ("6", L("性能回归排查"), "claude", 0.7, [0, 1]), ("2", L("文档站改版"), "claude", 0.5, [2, 1]), ("3", L("修复分页边界"), "codex", 0.9, [3]),
        ("7", L("数据导入脚本"), "claude", 0.22, [2]), ("4", L("图表配色方案"), "agy", 0.8, [4]), ("5", L("依赖升级"), "claude", 0.12, [5]),
    ] }
    static var names: [String: SessionNames.Entry] { Dictionary(uniqueKeysWithValues: sessions.map { ($0.id, .init(name: $0.name, link: URL(string: "https://example.com"))) }) }

    private struct Cell { var date: Date; var session: String; var profile: Profile; var requests: Int; var input: Int; var output: Int; var write: Int; var read: Int; var cost: Double }

    /// 稳定的伪随机数，0–1
    private static func noise(_ a: Int, _ b: Int) -> Double {
        var x = UInt64(bitPattern: Int64(a &* 73_856_093 ^ b &* 19_349_663)) &+ 0x9E37_79B9_7F4A_7C15
        x = (x ^ (x >> 30)) &* 0xBF58_476D_1CE4_E5B9
        x = (x ^ (x >> 27)) &* 0x94D0_49BB_1331_11EB
        return Double((x ^ (x >> 31)) % 10_000) / 10_000
    }

    /// 每小时、每个模型一格。
    private func cells(_ a: [String: Any]) -> [Cell] {
        let end = a["endDate"] as? Int ?? Int(Date().timeIntervalSince1970)
        let start = max(a["startDate"] as? Int ?? 0, end - 200 * 86400)
        let app = a["appType"] as? String, provider = a["providerName"] as? String, model = a["model"] as? String, chosen = a["sessionId"] as? String
        let sessions = Self.sessions
        var result: [Cell] = []
        for hour in stride(from: start / 3600, through: end / 3600, by: 1) {
            let date = Date(timeIntervalSince1970: TimeInterval(hour * 3600))
            let clock = Calendar.current.component(.hour, from: date)
            guard clock >= 9 || clock < 2 else { continue }
            for (n_, session) in sessions.enumerated() where (chosen ?? session.id) == session.id {
                for i in session.models {
                    let p = Self.profiles[i]
                    guard (app ?? p.app) == p.app, (provider ?? p.provider) == p.provider, (model ?? p.model) == p.model else { continue }
                    let n = Self.noise(hour, i * 11 + n_), daily = Self.noise(hour / 24, i + n_ * 7 + 50)
                    guard daily > 0.2 else { continue }
                    let requests = Int(n * 26 * p.weight * session.weight * (0.4 + daily))
                    guard requests > 0 else { continue }
                    let input = requests * 60, output = requests * Int(300 + 500 * n), write = requests * 2_400, read = requests * Int(60_000 + 60_000 * daily)
                    let cost = (Double(input) * p.input + Double(output) * p.output + Double(write) * p.input * 1.25 + Double(read) * p.input / 10) / 1e6
                    result.append(Cell(date: date, session: session.id, profile: p, requests: requests, input: input, output: output, write: write, read: read, cost: cost))
                }
            }
        }
        return result
    }

    private func summary(_ c: [Cell]) -> [String: Any] {
        let input = c.reduce(0) { $0 + $1.input }, output = c.reduce(0) { $0 + $1.output }, write = c.reduce(0) { $0 + $1.write }, read = c.reduce(0) { $0 + $1.read }
        return ["totalRequests": c.reduce(0) { $0 + $1.requests }, "totalCost": String(c.reduce(0) { $0 + $1.cost }), "totalInputTokens": input, "totalOutputTokens": output,
                "totalCacheCreationTokens": write, "totalCacheReadTokens": read, "successRate": 100.0, "realTotalTokens": input + output + write + read,
                "cacheHitRate": Double(read) / Double(max(input + write + read, 1))]
    }

    private func group(_ c: [Cell]) -> [String: Any] {
        let s = summary(c)
        let input = s["totalInputTokens"] as! Int, write = s["totalCacheCreationTokens"] as! Int, read = s["totalCacheReadTokens"] as! Int, output = s["totalOutputTokens"] as! Int
        return ["requestCount": s["totalRequests"]!, "totalTokens": s["realTotalTokens"]!, "totalCost": s["totalCost"]!, "successRate": 100.0, "cacheReadTokens": read,
                "cacheableInputTokens": input + write + read, "estSpeedOutputTokens": output, "estSpeedDurationMs": output * 14, "estFirstTokenMedianMs": 1900]
    }

    private static let day = formatter("yyyy-MM-dd")
    private static let hour = formatter("yyyy-MM-dd'T'HH")
    private static let hourly = formatter("yyyy-MM-dd'T'HH:mm:ssXXXXX")
    private static func formatter(_ format: String) -> DateFormatter {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = format
        return f
    }

    private func trends(_ a: [String: Any]) -> [[String: Any]] {
        let end = a["endDate"] as? Int ?? Int(Date().timeIntervalSince1970), start = a["startDate"] as? Int ?? end - 86400
        let hourly = end - start <= 86400
        let calendar = Calendar.current
        let grouped = Dictionary(grouping: cells(a)) { hourly ? $0.date : calendar.startOfDay(for: $0.date) }
        var result: [[String: Any]] = []
        var at = hourly ? Date(timeIntervalSince1970: TimeInterval(start / 3600 * 3600)) : calendar.startOfDay(for: Date(timeIntervalSince1970: TimeInterval(max(start, end - 200 * 86400))))
        while at.timeIntervalSince1970 <= TimeInterval(end) {
            let s = summary(grouped[at] ?? [])
            result.append(["date": hourly ? Self.hourly.string(from: at) : Self.day.string(from: at), "requestCount": s["totalRequests"]!, "totalCost": s["totalCost"]!, "totalTokens": s["realTotalTokens"]!,
                           "totalInputTokens": s["totalInputTokens"]!, "totalOutputTokens": s["totalOutputTokens"]!, "totalCacheCreationTokens": s["totalCacheCreationTokens"]!, "totalCacheReadTokens": s["totalCacheReadTokens"]!])
            at = calendar.date(byAdding: hourly ? .hour : .day, value: 1, to: at)!
        }
        return result
    }

    private func logs(_ a: [String: Any]) -> [String: Any] {
        let f = a["filters"] as? [String: Any] ?? [:], page = a["page"] as? Int ?? 0, size = a["pageSize"] as? Int ?? 20
        // 条数与同一范围的统计一致；演示中的请求都已成功
        let found = f["statusCode"] as? Int ?? 200 == 200 ? cells(f) : [], total = found.reduce(0) { $0 + $1.requests }
        let kinds = Set(found.map { $0.profile.model + $0.profile.effort }), wanted = page * size ..< min((page + 1) * size, max(total, page * size))
        var rows: [[String: Any]] = [], passed = 0, index = 0
        // 每六条左右有一条属于某一模型；index 有上限，不会无休止地取下去
        while passed < wanted.upperBound, !wanted.isEmpty, index < (total + 100) * 20 {
            let row = log(index)
            index += 1
            guard kinds.contains((row["model"] as? String ?? "") + (row["reasoningEffort"] as? String ?? "")) else { continue }
            if wanted.contains(passed) { rows.append(row) }
            passed += 1
        }
        return ["data": rows, "total": total, "page": page, "pageSize": size]
    }

    private func log(_ i: Int) -> [String: Any] {
        let p = Self.profiles[Int(Self.noise(i, 7) * Double(Self.profiles.count))]
        let output = Int(80 + 1800 * Self.noise(i, 1)), input = 54, write = Int(4_000 * Self.noise(i, 2)), read = Int(120_000 + 200_000 * Self.noise(i, 3))
        let costs = [Double(input) * p.input / 1e6, Double(output) * p.output / 1e6, Double(read) * p.input / 1e7, Double(write) * p.input * 1.25 / 1e6]
        var row: [String: Any] = [
            "requestId": "demo-\(i)", "providerId": "_session", "providerName": p.provider, "appType": p.app, "model": p.model, "costMultiplier": "1", "inputTokens": input, "freshInputTokens": input,
            "outputTokens": output, "cacheReadTokens": read, "cacheCreationTokens": write, "inputCostUsd": String(costs[0]), "outputCostUsd": String(costs[1]), "cacheReadCostUsd": String(costs[2]),
            "cacheCreationCostUsd": String(costs[3]), "totalCostUsd": String(costs.reduce(0, +)), "isStreaming": true, "latencyMs": output * 14 + 1500, "firstTokenMs": 1500, "statusCode": 200,
            "createdAt": Int(Date().timeIntervalSince1970) - i * 97, "dataSource": "session_log",
        ]
        if !p.effort.isEmpty { row["reasoningEffort"] = p.effort }
        return row
    }
}
