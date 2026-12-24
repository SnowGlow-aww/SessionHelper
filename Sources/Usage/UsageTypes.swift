import Foundation

// 与 cc-switch（https://github.com/farion1231/cc-switch，MIT）的 src/types/usage.ts 对应。

/// 金额与单价在库里是十进制字符串；个别接口给数字，这里一并接受。
struct Money: Codable, Hashable {
    var text: String
    var value: Double { Double(text) ?? 0 }

    init(_ text: String) { self.text = text }
    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if let s = try? c.decode(String.self) { text = s } else { text = String(try c.decode(Double.self)) }
    }
    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        try c.encode(text)
    }
}

struct UsageSummary: Codable, Hashable {
    var totalRequests: Int
    var totalCost: Money
    var totalInputTokens: Int
    var totalOutputTokens: Int
    var totalCacheCreationTokens: Int
    var totalCacheReadTokens: Int
    var successRate: Double
    /// 新增输入 + 输出 + 缓存写入 + 缓存命中
    var realTotalTokens: Int
    /// 0–1
    var cacheHitRate: Double
}

struct UsageSummaryByApp: Codable, Hashable {
    var appType: String
    var summary: UsageSummary
}

/// 一个时间段的用量。range 不足一天时按小时分段，否则按天；date 的格式随之不同。
struct DailyStats: Codable, Hashable {
    var date: String
    var requestCount: Int
    var totalCost: Money
    var totalTokens: Int
    var totalInputTokens: Int
    var totalOutputTokens: Int
    var totalCacheCreationTokens: Int
    var totalCacheReadTokens: Int
}

struct ProviderStats: Codable, Hashable {
    var providerId: String
    var appType: String
    var providerName: String
    var requestCount: Int
    var totalTokens: Int
    var totalCost: Money
    var successRate: Double
    var avgLatencyMs: Double
    var cacheReadTokens: Int
    var cacheableInputTokens: Int
    var speedOutputTokens: Int?
    var speedGenerationMs: Int?
    var estSpeedOutputTokens: Int?
    var estSpeedDurationMs: Int?
    var firstTokenMedianMs: Double?
    var estFirstTokenMedianMs: Double?
}

struct ModelStats: Codable, Hashable {
    var model: String
    var requestCount: Int
    var totalTokens: Int
    var totalCost: Money
    var avgCostPerRequest: Money
    var successRate: Double
    var cacheReadTokens: Int
    var cacheableInputTokens: Int
    var speedOutputTokens: Int?
    var speedGenerationMs: Int?
    var estSpeedOutputTokens: Int?
    var estSpeedDurationMs: Int?
    var firstTokenMedianMs: Double?
    var estFirstTokenMedianMs: Double?
}

struct RequestLog: Codable, Hashable, Identifiable {
    var requestId: String
    var providerId: String
    var providerName: String?
    var appType: String
    var model: String
    var requestModel: String?
    var reasoningEffort: String?
    /// fast / long_context / peak / off_peak，逗号分隔
    var pricingTier: String?
    var pricingModel: String?
    var costMultiplier: Money
    var inputTokens: Int
    var freshInputTokens: Int
    var outputTokens: Int
    var cacheReadTokens: Int
    var cacheCreationTokens: Int
    var inputCostUsd: Money
    var outputCostUsd: Money
    var cacheReadCostUsd: Money
    var cacheCreationCostUsd: Money
    var totalCostUsd: Money
    var isStreaming: Bool
    var latencyMs: Int
    var firstTokenMs: Int?
    var durationMs: Int?
    var statusCode: Int
    var errorMessage: String?
    /// 秒
    var createdAt: Int
    var dataSource: String?

    var id: String { requestId }
}

struct PaginatedLogs: Codable, Hashable {
    var data: [RequestLog]
    var total: Int
    var page: Int
    var pageSize: Int
}

struct LogFilters: Codable, Hashable {
    var appType: String?
    var providerName: String?
    var model: String?
    var statusCode: Int?
    var startDate: Int?
    var endDate: Int?
    var sessionId: String?
}

struct ModelPricing: Codable, Hashable, Identifiable {
    var modelId: String
    var displayName: String
    var inputCostPerMillion: String
    var outputCostPerMillion: String
    var cacheReadCostPerMillion: String
    var cacheCreationCostPerMillion: String

    var id: String { modelId }
}

struct SessionSyncResult: Codable, Hashable {
    var imported: Int
    var skipped: Int
    var filesScanned: Int
    var suspectedDuplicates: Int
    var deferredFiles: Int
    var errors: [String]
}

struct ModelsDevSyncConfig: Codable, Hashable {
    /// models.dev 或 modelinfo.dev
    var source: String?
    var autoSyncEnabled: Bool
    var includeCommonModels: Bool
    var selectedModelKeys: [String]
    var excludedCommonModelKeys: [String]
    /// 毫秒
    var lastSyncAt: Double?
    var lastSyncError: String?
}

struct ModelsDevSyncState: Codable, Hashable {
    var config: ModelsDevSyncConfig
    var configPath: String
}

/// 从 CC Switch 导入历史用量的结果。
struct ImportResult: Codable, Hashable {
    var requests: Int
    var dailyRollups: Int
    var pricing: Int
    var syncedFiles: Int
}

/// 顶栏的筛选：作用于指标、趋势图与三张表。
struct UsageScope: Hashable {
    var appType: String?
    var providerName: String?
    var model: String?
}

/// 有用量统计的工具。顺序即筛选栏的顺序，取自 cc-switch 的 KNOWN_APP_TYPES。
enum UsageApp: String, CaseIterable, Identifiable {
    case claude, codex, gemini, grokbuild, opencode, pi, mcode, kimi, dsh, ftai, agy, omp, copilot, workbuddy, codebuddy, zcode, qoder

    var id: String { rawValue }

    var name: String {
        switch self {
        case .claude: return "Claude Code"
        case .codex: return "Codex"
        case .gemini: return "Gemini CLI"
        case .grokbuild: return "Grok Build"
        case .opencode: return "OpenCode"
        case .pi: return "Pi"
        case .mcode: return "MiniMax Code"
        case .kimi: return "Kimi Code"
        case .dsh: return "DeepSeek Harness"
        case .ftai: return "FtAi"
        case .agy: return "Antigravity"
        case .omp: return "Oh My Pi"
        case .copilot: return "GitHub Copilot CLI"
        case .workbuddy: return "WorkBuddy"
        case .codebuddy: return "CodeBuddy"
        case .zcode: return "ZCode"
        case .qoder: return "Qoder CLI"
        }
    }

    static func name(of appType: String) -> String {
        appType == "claude-desktop" ? "Claude Desktop" : UsageApp(rawValue: appType)?.name ?? appType
    }
}

enum UsageRange: Hashable {
    case today, day, week, twoWeeks, month, all
    /// liveEnd 为真时，结束时间始终是当前时间。
    case custom(start: Date, end: Date, liveEnd: Bool)

    static let presets: [UsageRange] = [.today, .day, .week, .twoWeeks, .month, .all]

    var label: String {
        switch self {
        case .today: return L("当天")
        case .day: return L("近 24 小时")
        case .week: return L("近 7 天")
        case .twoWeeks: return L("近 14 天")
        case .month: return L("近 30 天")
        case .all: return L("全部")
        case .custom: return L("自定义")
        }
    }

    /// 起止时间（秒）。多日范围从本地日历的零点算起。
    func resolve(now: Date = Date(), calendar: Calendar = .current) -> (start: Int, end: Int) {
        let end = Int(now.timeIntervalSince1970)
        func lookback(_ days: Int) -> Int {
            let start = calendar.date(byAdding: .day, value: 1 - days, to: calendar.startOfDay(for: now)) ?? now
            return Int(calendar.startOfDay(for: start).timeIntervalSince1970)
        }
        switch self {
        case .today: return (lookback(1), end)
        case .day: return (end - 86400, end)
        case .week: return (lookback(7), end)
        case .twoWeeks: return (lookback(14), end)
        case .month: return (lookback(30), end)
        case .all: return (0, end)
        case .custom(let start, let fixed, let live):
            return (Int(start.timeIntervalSince1970), live ? end : Int(fixed.timeIntervalSince1970))
        }
    }
}

/// 一个会话在所选范围内的用量。
struct SessionStats: Codable, Hashable {
    var sessionId: String
    var appType: String
    var requestCount: Int
    var totalTokens: Int
    var totalCost: Money
    var cacheReadTokens: Int
    var cacheableInputTokens: Int
    /// 秒
    var firstAt: Int
    var lastAt: Int
}

/// 一组请求的速度与等待时间；分组方式见核心库的 get_usage_timing。
struct UsageTiming: Codable, Hashable {
    var level: String
    var key: [String]
    var speedOutputTokens: Int
    var speedDurationMs: Int
    var firstTokenMs: Int?
    var firstTokenSamples: Int
    var durationMs: Int?
    var durationSamples: Int
    /// 由会话日志的时间戳推算，而非实际计时
    var estimated: Bool

    /// 每秒输出的 Token
    var speed: Double? { speedDurationMs > 0 && speedOutputTokens > 0 ? Double(speedOutputTokens) / Double(speedDurationMs) * 1000 : nil }

    /// 相邻时段合并。中位数不能相加，以样本数加权近似。
    func merged(_ other: UsageTiming) -> UsageTiming {
        func middle(_ a: Int?, _ n: Int, _ b: Int?, _ m: Int) -> Int? {
            guard let a else { return b }
            guard let b, n + m > 0 else { return a }
            return Int((Double(a) * Double(n) + Double(b) * Double(m)) / Double(n + m))
        }
        var sum = self
        sum.speedOutputTokens += other.speedOutputTokens
        sum.speedDurationMs += other.speedDurationMs
        sum.firstTokenMs = middle(firstTokenMs, firstTokenSamples, other.firstTokenMs, other.firstTokenSamples)
        sum.firstTokenSamples += other.firstTokenSamples
        sum.durationMs = middle(durationMs, durationSamples, other.durationMs, other.durationSamples)
        sum.durationSamples += other.durationSamples
        sum.estimated = estimated || other.estimated
        return sum
    }
}

/// 一个时段内，同一工具、模型与 effort 的用量。
struct UsageSlice: Codable, Hashable {
    /// 本地时间：2026-12-22，或按小时的 2026-12-22T21
    var bucket: String
    var appType: String
    var model: String
    /// 每日合计与不支持 effort 的模型为空
    var reasoningEffort: String?
    var requestCount: Int
    var totalTokens: Int
    var freshInputTokens: Int
    var outputTokens: Int
    var cacheReadTokens: Int
    var cacheCreationTokens: Int
    var totalCost: Money
}
