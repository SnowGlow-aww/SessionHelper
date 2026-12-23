import Darwin
import Foundation

/// 一次已执行的干预。
struct Intervention: Codable, Identifiable, Hashable {
    /// lowerPriority 只见于 1.1.0 及更早版本留下的记录，不再执行
    enum Kind: String, Codable { case lowerPriority, pause, resume, terminate }

    var id = UUID()
    var date: Date
    var kind: Kind
    @Recorded var session: String
    var process: String
    var pids: [Int32]
    var starts: [UInt64]
    var memory: UInt64
    @Recorded var reason: String
    var automatic: Bool

    var keys: [ProcessKey] { zip(pids, starts).map { ProcessKey(pid: $0, started: $1) } }
}

/// 对进程执行干预。进程号可能已重新使用，因此每次操作前都核对启动时间与所有者。
enum ProcessControl {
    static func matches(_ key: ProcessKey) -> Bool {
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.stride)
        guard key.pid > 1, key.pid != getpid(), proc_pidinfo(key.pid, PROC_PIDTBSDINFO, 0, &info, size) == size else { return false }
        return info.pbi_uid == getuid() && info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec == key.started
    }

    static func isPaused(_ key: ProcessKey) -> Bool {
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.stride)
        return matches(key) && proc_pidinfo(key.pid, PROC_PIDTBSDINFO, 0, &info, size) == size && info.pbi_status == UInt32(SSTOP)
    }

    private static let shells: Set<String> = ["zsh", "sh", "bash", "dash", "ksh", "fish", "tcsh", "csh"]

    /// 暂停进程，并先停下正在等待它的各级 shell：zsh 的子 shell 发现子进程停住时，会立即使其继续运行；
    /// 交互式的 bash 则会当作命令已经结束，接着执行下一步。
    /// 返回实际暂停的进程，以及为各进程一并停下的 shell。恢复时次序相反：先恢复进程，再恢复 shell。
    static func pause(_ keys: [ProcessKey]) -> (paused: [ProcessKey], holders: [ProcessKey: [ProcessKey]]) {
        // 上级先于下级启动，按启动时间依次停下。
        let targets = keys.filter(matches).sorted { ($0.started, $0.pid) < ($1.started, $1.pid) }
        var holders: [ProcessKey: [ProcessKey]] = [:], stopped: [ProcessKey] = [], already: Set<ProcessKey> = []
        for target in targets {
            var chain: [ProcessKey] = [], current = info(target.pid)?.parent ?? 0
            while chain.count < 32, let next = info(current), shells.contains(next.name), !targets.contains(next.key) {
                chain.append(next.key)
                current = next.parent
            }
            for key in chain.reversed() where !stopped.contains(key) {
                if isPaused(key) { already.insert(key) }
                if kill(key.pid, SIGSTOP) == 0 { stopped.append(key) }
            }
            holders[target] = chain.filter(stopped.contains)
        }
        let paused = targets.filter { matches($0) && kill($0.pid, SIGSTOP) == 0 }
        // 进程恰好在此时退出的，不能让等待它的 shell 一直停着。
        holders = holders.filter { paused.contains($0.key) }
        let needed = Set(holders.values.joined())
        for key in stopped where !needed.contains(key) && !already.contains(key) { kill(key.pid, SIGCONT) }
        return (paused, holders)
    }

    private static func info(_ pid: Int32) -> (key: ProcessKey, parent: Int32, name: String)? {
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.stride)
        guard pid > 1, proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size, info.pbi_uid == getuid() else { return nil }
        let name = withUnsafeBytes(of: info.pbi_comm) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
        return (ProcessKey(pid: pid, started: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec), Int32(bitPattern: info.pbi_ppid), name)
    }

    /// 返回实际生效的进程。
    static func perform(_ kind: Intervention.Kind, _ keys: [ProcessKey]) -> [ProcessKey] {
        keys.filter { key in
            guard matches(key) else { return false }
            switch kind {
            case .lowerPriority: return false
            case .pause: return !pause([key]).paused.isEmpty
            case .resume: return kill(key.pid, SIGCONT) == 0
            case .terminate:
                guard kill(key.pid, SIGTERM) == 0 else { return false }
                // 已暂停的进程需先恢复，才能响应退出请求。
                kill(key.pid, SIGCONT)
                return true
            }
        }
    }

    /// 请求退出后仍未退出的，强制结束。
    static func forceQuit(_ keys: [ProcessKey]) {
        for key in keys where matches(key) { kill(key.pid, SIGKILL) }
    }
}

/// 干预记录，保存在 Application Support/SessionHelper/interventions.jsonl。
struct InterventionLog {
    var path: String

    func recent(_ count: Int) -> [Intervention] {
        guard let data = FileManager.default.contents(atPath: path) else { return [] }
        return data.split(separator: 0x0A).suffix(count).reversed().compactMap { try? JSONDecoder().decode(Intervention.self, from: $0) }
    }

    func append(_ item: Intervention) {
        guard var data = try? JSONEncoder().encode(item) else { return }
        data.append(0x0A)
        try? FileManager.default.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        if let handle = FileHandle(forWritingAtPath: path) {
            defer { try? handle.close() }
            _ = try? handle.seekToEnd()
            try? handle.write(contentsOf: data)
        } else {
            try? data.write(to: URL(fileURLWithPath: path))
        }
    }
}
