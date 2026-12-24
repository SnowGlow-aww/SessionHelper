import Foundation

/// 模型与 effort 的一个组合；nil 表示未知。
struct ModelUse: Hashable {
    var model: String?
    var effort: String?

    var modelName: String { ModelName.display(model) }
    var effortName: String { effort ?? "—" }
}

struct AgentInfo: Identifiable, Hashable {
    var id: String
    var title: String
    var type: String?
    var phase: String?
    var use: ModelUse
    var startedAt: Date?
    var lastActivity: Date?
    var parentID: String?
    var depth: Int = 0
    /// nil 为正在运行。只有 workflow 会列出已结束的代理
    var outcome: Outcome?
    var endedAt: Date?

    enum Outcome: String, Hashable {
        case done, failed
        /// 请求出错（多为达到用量上限）而停下，等待重试
        case limited

        var label: String {
            switch self {
            case .done: return L("已完成")
            case .failed: return L("失败", "状态")
            case .limited: return L("受限", "状态")
            }
        }
    }
}

struct WorkflowInfo: Identifiable, Hashable {
    var id: String
    var name: String
    /// 已启动的全部代理，按启动的次序；包括已结束的
    var agents: [AgentInfo]
    var startedAt: Date?

    var running: [AgentInfo] { agents.filter { $0.outcome == nil } }
    var finished: Int { count(.done) }
    var failed: Int { count(.failed) }
    var limited: Int { count(.limited) }
    private func count(_ outcome: AgentInfo.Outcome) -> Int { agents.lazy.filter { $0.outcome == outcome }.count }
}

enum SessionState: Hashable {
    case busy, waiting, background, idle
    case other(String)

    var label: String {
        switch self {
        case .busy: return L("运行中")
        case .waiting: return L("等待处理")
        case .background: return L("后台运行中")
        case .idle: return L("空闲")
        case .other(let raw): return raw
        }
    }

    var isActive: Bool { self != .idle }
    /// 正在处理，无需用户操作。
    var isRunning: Bool { self != .idle && self != .waiting }
}

/// 产生会话的工具。除 Antigravity 在用量统计中为 agy 以外，标识与 UsageApp 一致。
enum Tool: String, CaseIterable, Codable {
    case claude, codex, antigravity
    case opencode, pi, dsh, ftai, grokbuild

    var name: String { UsageApp(rawValue: self == .antigravity ? "agy" : rawValue)?.name ?? rawValue }
    /// 由核心库读取的，见 CoreSource
    static let shared = allCases.filter { ![.claude, .codex, .antigravity].contains($0) }
}

struct SessionInfo: Identifiable, Hashable {
    var id: String
    var tool: Tool
    var pid: Int32
    @Recorded var name: String
    var state: SessionState
    var stateSince: Date?
    var use: ModelUse
    var ultracode = false
    /// 本轮回复已结束、仍在后台执行的命令数
    var commands = 0
    /// 其中正在监听端口的，多为有意保持运行的服务
    var services = 0
    /// 等待处理的原因，由工具给出的原文
    var waitingFor: String?
    /// 在对应应用中打开此会话的链接
    var link: URL?
    var cloud: [CloudTask] = []
    var workflows: [WorkflowInfo]
    var agents: [AgentInfo]

    var isPermissionRequest: Bool {
        let raw = waitingFor?.lowercased() ?? ""
        return ["permission", "approv", "sandbox request", "worker request"].contains { raw.contains($0) }
    }

    /// 手机上一行之内的简短说法
    var waitingBrief: String {
        let raw = waitingFor?.lowercased() ?? ""
        return raw.contains("input") || raw.contains("question") ? L("等待回答") : isPermissionRequest ? L("请求授权", "简短") : L("等待处理", "简短")
    }

    var waitingReason: String {
        let raw = waitingFor?.lowercased() ?? ""
        if raw.contains("input") || raw.contains("question") { return L("有提问等待回答") }
        if isPermissionRequest { return L("请求授权") }
        return L("等待处理")
    }

    var runningAgents: [AgentInfo] { agents + workflows.flatMap(\.running) }
}

/// 从本机会话派出、在云端运行的会话。
struct CloudTask: Identifiable, Hashable {
    var id: String
    @Recorded var title: String
    /// 取自桌面应用的缓存；未知时为 nil
    var state: SessionState?
    var link: URL? { URL(string: "https://claude.ai/code/\(id)") }
}

struct UseCount: Identifiable, Hashable {
    var use: ModelUse
    var count: Int
    var id: ModelUse { use }

    static func tally(_ agents: [AgentInfo]) -> [UseCount] {
        Dictionary(grouping: agents, by: \.use)
            .map { UseCount(use: $0.key, count: $0.value.count) }
            .sorted {
                if $0.count != $1.count { return $0.count > $1.count }
                return ($0.use.modelName, $0.use.effortName) < ($1.use.modelName, $1.use.effortName)
            }
    }
}

struct Snapshot: Equatable {
    var sessions: [SessionInfo] = []
    /// 按设置隐藏的会话。不显示、不提醒，仅用于判断进程的归属
    var hidden: [SessionInfo] = []

    var runningSessions: Int { sessions.filter(\.state.isRunning).count }
    var waitingSessions: Int { sessions.filter { $0.state == .waiting }.count }
    var agents: [AgentInfo] { sessions.flatMap(\.runningAgents) }
    var workflowCount: Int { sessions.reduce(0) { $0 + $1.workflows.count } }
}

enum ModelName {
    /// claude-opus-5-6 → Opus 5.6；opus → Opus；无法识别的名称原样返回。
    static func display(_ raw: String?) -> String {
        guard var name = raw, !name.isEmpty else { return "—" }
        var suffix = ""
        if let bracket = name.firstIndex(of: "[") {
            suffix = " " + name[bracket...].trimmingCharacters(in: CharacterSet(charactersIn: "[]")).uppercased()
            name = String(name[..<bracket])
        }
        let isClaude = name.hasPrefix("claude-")
        var parts = name.split(separator: "-").map(String.init)
        if isClaude { parts.removeFirst() }
        if let last = parts.last, last.count == 8, Int(last) != nil { parts.removeLast() }
        let numbers = parts.filter { Int($0) != nil }
        let words = parts.filter { Int($0) == nil }
        guard isClaude || ["opus", "sonnet", "haiku", "fable", "mythos"].contains(name), !words.isEmpty else {
            return (vendor(name) ?? name) + suffix
        }
        let family = words.map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined(separator: " ")
        return (numbers.isEmpty ? family : family + " " + numbers.joined(separator: ".")) + suffix
    }

    /// gpt-5-codex → GPT-5 Codex，gemini-4-neon → Gemini 4 Neon
    private static func vendor(_ name: String) -> String? {
        var parts = name.split(separator: "-").map(String.init)
        guard let first = parts.first, ["gpt", "gemini", "codex"].contains(first), parts.count > 1 else { return nil }
        if let last = parts.last, last.count == 8, Int(last) != nil { parts.removeLast() }
        let rest = parts.dropFirst().map { $0.prefix(1).uppercased() + $0.dropFirst() }
        if first == "gpt" { return (["GPT-" + (rest.first ?? "")] + rest.dropFirst()).joined(separator: " ") }
        return ([first.prefix(1).uppercased() + first.dropFirst()] + rest).joined(separator: " ")
    }
}

enum Elapsed {
    static func text(from start: Date?, to now: Date) -> String {
        guard let start else { return "—" }
        let s = max(0, Int(now.timeIntervalSince(start)))
        if s < 60 { return L("\(s) 秒") }
        if s < 3600 { return L("\(s / 60) 分") }
        if s < 86400 {
            let m = s % 3600 / 60
            return m == 0 ? L("\(s / 3600) 时") : L("\(s / 3600) 时 \(m) 分")
        }
        return L("\(s / 86400) 天")
    }
}
