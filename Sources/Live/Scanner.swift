import Foundation

/// 一种工具的会话来源。每次调用返回当前打开的全部会话；实现只读文件与进程信息，不改动任何内容。
/// 调用方保证同一实例不会被并发调用，因此实现可以自行缓存。
protocol SessionSource: AnyObject {
    func sessions(now: Date) -> [SessionInfo]
}

/// 汇总各工具的会话。
final class Scanner {
    private let fixed: [SessionSource]?
    private var sources: [SessionSource] = []
    private var tools: AppSettings.Tools?

    /// sources 供测试指定；平时依照设置建立。
    init(sources: [SessionSource]? = nil) {
        fixed = sources
    }

    func scan(settings: AppSettings = AppSettings(), now: Date = Date()) -> Snapshot {
        if let fixed { sources = fixed } else if tools != settings.tools {
            tools = settings.tools
            sources = Self.sources(for: settings.tools)
        }
        let all = sources.flatMap { $0.sessions(now: now) }, hidden = all.filter { AppSettings.matches($0.$name, settings.sessions.hidden) }
        return Snapshot(sessions: Self.sorted(hidden.isEmpty ? all : all.filter { !AppSettings.matches($0.$name, settings.sessions.hidden) }, by: settings.sessions.order), hidden: hidden)
    }

    private static func sources(for tools: AppSettings.Tools) -> [SessionSource] {
        func folder(_ path: String) -> String? { path.isEmpty ? nil : (path as NSString).expandingTildeInPath }
        var result: [SessionSource] = []
        if tools.claude { result.append(ClaudeSource(folder: folder(tools.claudeFolder))) }
        if tools.codex { result.append(CodexSource()) }
        if tools.antigravity { result.append(AntigravitySource()) }
        let off = Tool.shared.filter { !tools[keyPath: AppSettings.Tools.isOn($0)] }
        if off.count < Tool.shared.count { result.append(CoreSource(off: off)) }
        return result
    }

    static func sorted(_ sessions: [SessionInfo], by order: AppSettings.SessionOrder) -> [SessionInfo] {
        sessions.sorted { a, b in
            switch order {
            case .state: if a.state.isActive != b.state.isActive { return a.state.isActive }
            case .agents: if a.runningAgents.count != b.runningAgents.count { return a.runningAgents.count > b.runningAgents.count }
            case .recent: if a.stateSince != b.stateSince { return (a.stateSince ?? .distantPast) > (b.stateSince ?? .distantPast) }
            case .name: break
            }
            let names = a.name.localizedStandardCompare(b.name)
            return names == .orderedSame ? a.id < b.id : names == .orderedAscending
        }
    }
}
