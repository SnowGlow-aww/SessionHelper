import Darwin
import Foundation

/// 由核心库读取的各工具的会话，见 core/src/live。进程信息在此提供，核心库只读取文件。
final class CoreSource: SessionSource {
    private struct Reply<Value: Decodable>: Decodable { var ok: Value? }

    struct Session: Decodable {
        struct Agent: Decodable {
            var id: String
            var title: String?
            var kind: String?
            var model: String?
            var effort: String?
            var started: Double?
            var active: Double?
            var parent: String?
            var depth: Int
        }

        var id: String
        var tool: Tool
        var pid: Int32
        var title: String?
        var folder: String?
        var state: String
        var since: Double?
        var model: String?
        var effort: String?
        var waiting: String?
        var commands: Int
        var agents: [Agent]
    }

    private let arguments: String

    /// off 为已关闭的工具
    init(off: [Tool]) {
        let data = try? JSONSerialization.data(withJSONObject: ["off": off.map(\.rawValue)])
        arguments = data.map { String(decoding: $0, as: UTF8.self) } ?? "{}"
    }

    func sessions(now: Date) -> [SessionInfo] {
        // 出错的那一项略去，不影响其余的
        let found: [Lenient<Session>] = Self.read(usage_core_live(arguments) { CoreSource.answer($0) }) ?? []
        return found.compactMap(\.value).map(Self.info)
    }

    /// 设置中列出的工具：各自读取的三种，以及本机有数据的
    static func listed() -> [Tool] { [.claude, .codex, .antigravity] + found() }

    /// 由核心库读取、本机有数据的工具
    static func found() -> [Tool] {
        let ids: [String] = read(usage_core_live_found()) ?? []
        return Tool.shared.filter { ids.contains($0.rawValue) }
    }

    private struct Lenient<Value: Decodable>: Decodable {
        var value: Value?
        init(from decoder: Decoder) throws { value = try? Value(from: decoder) }
    }

    private static func read<Value: Decodable>(_ pointer: UnsafeMutablePointer<CChar>?) -> Value? {
        guard let pointer else { return nil }
        defer { usage_core_free(pointer) }
        return (try? JSONDecoder().decode(Reply<Value>.self, from: Data(bytes: pointer, count: strlen(pointer))))?.ok
    }

    static func info(_ session: Session) -> SessionInfo {
        func date(_ milliseconds: Double?) -> Date? { milliseconds.map { Date(timeIntervalSince1970: $0 / 1000) } }
        let state: SessionState = switch session.state {
        case "busy": .busy
        case "waiting": .waiting
        case "background": .background
        default: .idle
        }
        let folder = session.folder.map { ($0 as NSString).lastPathComponent }.flatMap { $0.isEmpty || $0 == "/" ? nil : $0 }
        return SessionInfo(id: session.id, tool: session.tool, pid: session.pid,
                           name: session.title.flatMap(SessionTitle.clean) ?? folder ?? Recorded.L("未命名会话"),
                           state: state, stateSince: date(session.since), use: ModelUse(model: session.model, effort: session.effort),
                           commands: state == .background ? session.commands : 0,
                           waitingFor: state == .waiting ? session.waiting : nil, workflows: [],
                           agents: session.agents.map {
                               AgentInfo(id: $0.id, title: $0.title.flatMap(SessionTitle.clean) ?? $0.kind ?? L("代理 \($0.id.prefix(8))"), type: $0.kind,
                                         use: ModelUse(model: $0.model, effort: $0.effort), startedAt: date($0.started), lastActivity: date($0.active),
                                         parentID: $0.parent, depth: $0.depth)
                           })
    }

    // MARK: 进程信息

    /// 回答核心库的询问，见 usage_core.h。返回值由核心库释放。
    private static func answer(_ request: UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? {
        guard let request, let ask = (try? JSONSerialization.jsonObject(with: Data(bytes: request, count: strlen(request)))) as? [String: Any] else { return nil }
        let pid = (ask["pid"] as? NSNumber)?.int32Value ?? 0
        let reply: Any? = switch ask["ask"] as? String {
        case "processes": OpenFiles.processes { _ in true }.map { ["pid": Int($0.pid), "parent": Int($0.parent), "name": $0.name, "started": Int64($0.started.timeIntervalSince1970 * 1000)] as [String: Any] }
        case "arguments": Processes.arguments(of: pid)
        case "environment": Processes.environment(of: pid, ask["names"] as? [String] ?? [])
        case "folder": OpenFiles.workingDirectory(of: pid)
        case "writable": OpenFiles.writable(by: pid)
        default: nil
        }
        guard let reply, let data = try? JSONSerialization.data(withJSONObject: reply, options: .fragmentsAllowed) else { return nil }
        return strdup(String(decoding: data, as: UTF8.self))
    }
}
