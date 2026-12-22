import Foundation

struct SessionAlert: Hashable {
    enum Kind: Hashable {
        case needsAction
        /// 附本次运行的时长
        case finished(TimeInterval)
        /// 运行途中或刚结束时会话随进程退出，附运行时长
        case exited(TimeInterval)
        /// 附 workflow 名称与完成的代理数
        case workflowFinished(String, Int)
        /// 附因请求出错停下的代理数
        case limited(Int)
        /// 附代理名称
        case quiet(String)
    }

    var session: SessionInfo
    var kind: Kind
}

/// 比较相邻两次扫描，得出应当发出与应当撤回的提醒。
final class AlertTracker {
    struct Update: Equatable {
        var alerts: [SessionAlert] = []
        /// 已处理或已关闭的会话：撤回其“需要操作”提醒
        var resolved: [String] = []
    }

    private struct Track {
        var session: SessionInfo
        /// 从扫描结果中消失的时间。记录可能暂时无法读取，片刻后仍未出现才算关闭
        var missingSince: Date?
        /// 与多个会话同时消失：多为用户退出了整个应用
        var leftTogether = false
        /// 已提醒的是哪一次等待
        var wait: String?
        var runStarted: Date?
        var idleSince: Date?
        var announced = false
        var announcedAt: Date?
        var workflows: [String: WorkflowInfo] = [:]
        var limited: Set<String> = []
        var quiet: Set<String> = []
    }

    /// 后台任务结束后，会话常会随即开始新一轮；空闲持续片刻才算结束。
    static let idleDelay: TimeInterval = 8

    private var tracks: [String: Track] = [:]
    private var scope: String?

    /// canDeliver 为假时，“需要操作”的提醒暂缓，待可以送达而会话仍在等待时再发出。
    func update(_ snapshot: Snapshot, settings: AppSettings, now: Date, canDeliver: (SessionInfo) -> Bool = { _ in true }) -> Update {
        let options = settings.alerts
        // 用户更改了显示范围，由此消失的会话并没有退出。
        let current = "\(settings.sessions.hidden)\(settings.tools)", rescoped = scope != nil && scope != current
        scope = current
        var result = Update()
        var next: [String: Track] = [:]
        for session in snapshot.sessions {
            var track = tracks[session.id] ?? Track(session: session)
            (track.session, track.missingSince) = (session, nil)
            let muted = AppSettings.matches(session.$name, options.muted)
            if session.state == .waiting {
                let since = session.stateSince ?? now, wait = "\(session.stateSince?.timeIntervalSince1970 ?? 0) \(session.waitingFor ?? "")"
                // 处理后随即再次等待，两次扫描之间没有间隔：按新的一次重新计时。
                if track.wait != wait { (track.wait, track.announcedAt) = (wait, nil) }
                let due = track.announcedAt.map { options.repeatMinutes > 0 && now.timeIntervalSince($0) >= Double(options.repeatMinutes) * 60 }
                    ?? (now.timeIntervalSince(since) >= Double(options.waitingDelay))
                if due, !muted, session.isPermissionRequest ? options.permission : options.question, canDeliver(session) {
                    track.announced = true
                    track.announcedAt = now
                    result.alerts.append(SessionAlert(session: session, kind: .needsAction))
                }
            } else {
                if track.announced { result.resolved.append(session.id) }
                (track.announced, track.announcedAt, track.wait) = (false, nil, nil)
            }
            if session.isRunning(ignoringCommands: options.finishedIgnoresCommands) {
                if track.runStarted == nil { track.runStarted = tracks[session.id] == nil ? session.stateSince ?? now : now }
                track.idleSince = nil
            } else if let started = track.runStarted {
                let idle = track.idleSince ?? now
                track.idleSince = idle
                if now.timeIntervalSince(idle) >= Self.idleDelay {
                    let duration = idle.timeIntervalSince(started)
                    if options.finished, !muted, duration >= Double(options.minimumRunMinutes) * 60 { result.alerts.append(SessionAlert(session: session, kind: .finished(duration))) }
                    track.runStarted = nil
                    track.idleSince = nil
                }
            }
            if options.workflowFinished, !muted {
                for (id, workflow) in track.workflows where !session.workflows.contains(where: { $0.id == id }) {
                    result.alerts.append(SessionAlert(session: session, kind: .workflowFinished(workflow.name, workflow.finished + workflow.running.count)))
                }
            }
            track.workflows = Dictionary(session.workflows.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            let limited = session.workflows.filter { $0.limited > 0 }, fresh = limited.filter { !track.limited.contains($0.id) }
            if options.limited, !muted, !fresh.isEmpty { result.alerts.append(SessionAlert(session: session, kind: .limited(fresh.reduce(0) { $0 + $1.limited }))) }
            track.limited = Set(limited.map(\.id))
            let quietAfter = Double(settings.sessions.quietMinutes) * 60
            let quiet = quietAfter > 0 ? session.runningAgents.filter { $0.lastActivity.map { now.timeIntervalSince($0) > quietAfter } ?? false } : []
            if options.quiet, !muted { for agent in quiet where !track.quiet.contains(agent.id) { result.alerts.append(SessionAlert(session: session, kind: .quiet(agent.title))) } }
            track.quiet = Set(quiet.map(\.id))
            next[session.id] = track
        }
        let gone = tracks.filter { next[$0.key] == nil }
        for (id, var track) in gone {
            let tool = track.session.tool, since = track.missingSince ?? now
            if track.missingSince == nil {
                track.missingSince = now
                track.leftTogether = rescoped || gone.values.filter { $0.session.tool == tool && $0.missingSince == nil }.count > 1 && !snapshot.sessions.contains { $0.tool == tool }
            }
            guard now.timeIntervalSince(since) >= Self.idleDelay else { next[id] = track; continue }
            if track.announced { result.resolved.append(id) }
            guard let started = track.runStarted, !track.leftTogether, options.finished, !AppSettings.matches(track.session.$name, options.muted) else { continue }
            let duration = (track.idleSince ?? since).timeIntervalSince(started)
            if duration >= Double(options.minimumRunMinutes) * 60 { result.alerts.append(SessionAlert(session: track.session, kind: .exited(duration))) }
        }
        tracks = next
        return result
    }
}

private extension SessionInfo {
    /// 是否仍在运行。只剩监听端口的服务时视为已结束，否则启动过开发服务器的会话永远不会“结束”。
    func isRunning(ignoringCommands: Bool) -> Bool {
        guard state == .background else { return state.isActive }
        return !runningAgents.isEmpty || !workflows.isEmpty || !(ignoringCommands || commands <= services)
    }
}
