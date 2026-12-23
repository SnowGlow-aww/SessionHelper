import Darwin
import Foundation
import IOKit

/// 一个进程在采样间隔内的占用。cpu 与 gpu 为百分比，cpu 以一个核心为 100%。
struct ProcessUsage: Identifiable, Hashable {
    var pid: Int32
    var name: String
    var cpu: Double
    var memory: UInt64
    var gpu: Double
    /// 启动时间（微秒）。与 pid 一起确定唯一的进程。
    var started: UInt64 = 0
    var parent: Int32 = 0
    /// 自身与已回收的子进程合计的 CPU 占用。由大量短命子进程完成工作的脚本，自身几乎不占用 CPU
    var activity = 0.0
    /// 会话为执行命令而启动的进程。会话进程自身、MCP 服务等为 false，不可自动干预。
    var isCommand = false
    /// 父进程已退出、由系统接管
    var orphaned = false
    /// 正在监听 TCP 端口：多为有意保持运行的本地服务
    var listening = false
    var paused = false
    /// 采样间隔内写入过文件
    var wrote = false

    var id: Int32 { pid }
    var key: ProcessKey { ProcessKey(pid: pid, started: started) }
}

struct ProcessKey: Hashable, Codable {
    var pid: Int32
    var started: UInt64
}

/// 一个会话进程及其启动的全部进程的合计。
struct GroupUsage: Hashable {
    var cpu = 0.0
    var memory: UInt64 = 0
    var gpu = 0.0
    var processes: [ProcessUsage] = []
}

/// 按会话统计 CPU、内存与 GPU 占用。CPU 与 GPU 由相邻两次采样之差得出，首次采样只有内存。
///
/// 归属：会话进程的所有下级进程；父进程已退出、改由系统接管的，沿用此前的归属，或依据进程会话号与环境变量中的会话标识。
/// 系统自带程序的环境变量不可读取，只能靠前两者。环境变量含有敏感信息，读取后只留下会话标识。
/// 所属会话已关闭的，归入编号为 ended 的一组。
///
/// 用 open 打开的应用会继承环境变量，但由系统启动，是独立的应用，不归入会话；运行会话的终端等上级进程同样如此。
final class ProcessSampler {
    struct Root: Hashable {
        var pid: Int32
        var session: String
        /// 能够区分命令与 MCP 服务。目前只有 Claude Code 可以；其他工具的进程一律不视为命令，因而不会自动干预。
        var hasCommands = true
    }

    /// 已关闭的会话所遗留的进程
    static let ended: Int32 = 0

    private struct Info {
        var pid: Int32
        var parent: Int32
        var started: UInt64
        var name: String
        var paused: Bool
        /// 进程会话号（getsid）。由系统启动的应用为 1；Claude Code 执行的每条命令各有自己的会话号。
        var group: Int32
    }

    /// 从环境变量得知的来源
    private struct Origin {
        var session: String?
        /// 带有命令才有的标记；MCP 服务与钩子没有
        var isCommand = false
        /// 执行该命令的 claude 进程
        var claude: Int32?
        /// 系统记录的、对其负责的进程；app 仅限由系统启动的应用
        var responsible: Int32?
        var app: Int32? { responsible.flatMap { getsid($0) == 1 ? $0 : nil } }
    }

    private struct Past {
        var session: String
        var isCommand: Bool
        /// 会话进程自身
        var isRoot: Bool
        /// 当时所属的会话进程。会话标识可能更换，以进程为准
        var root: ProcessKey?
    }

    private struct Counters {
        var own: UInt64
        /// 自身与已回收子进程的累计时间
        var total: UInt64
        var gpu: UInt64
        /// 累计写入文件的字节数
        var written: UInt64
    }

    private var previous: [ProcessKey: Counters] = [:]
    private var previousGroups: [Int32: UInt64] = [:]
    private var previousTime: UInt64?
    private var origins: [ProcessKey: Origin] = [:]
    private var shells: [ProcessKey: Bool] = [:]
    private var remembered: [ProcessKey: Past] = [:]
    /// 命令的进程会话号 → 会话
    private var shellGroups: [Int32: String] = [:]
    /// 曾在其他应用之下的进程，及其进程会话号。脱离该应用后同样不归入会话
    private var outsiders: Set<ProcessKey> = []
    /// 对各会话进程负责的应用
    private var applications: [ProcessKey: Int32?] = [:]
    /// 是否为 claude 进程自身
    private var agents: [ProcessKey: Bool] = [:]
    /// 终端复用器承载用户自己的窗口；其中开着会话时，不作为命令
    private static let multiplexers: Set<String> = ["tmux", "screen", "zellij"]
    private var outsideGroups: Set<Int32> = []
    private var listeners: [ProcessKey: (at: TimeInterval, value: Bool)] = [:]
    private let user = getuid()

    private static let timebase: Double = {
        var info = mach_timebase_info_data_t()
        mach_timebase_info(&info)
        return Double(info.numer) / Double(info.denom)
    }()

    /// 清除上次采样，用于中断后重新开始。
    func reset() {
        previous = [:]
        previousGroups = [:]
        previousTime = nil
    }

    func sample(_ roots: [Root]) -> [Int32: GroupUsage] {
        let now = mach_absolute_time()
        let elapsed = previousTime.map { Double(now - $0) * Self.timebase }
        let all = processes()
        let (owner, commands) = classify(all, roots)
        let gpu = Self.gpuTime()

        var groups: [Int32: GroupUsage] = [:]
        var counters: [ProcessKey: Counters] = [:]
        var totals: [Int32: UInt64] = [:]
        var alive: [Int32: UInt64] = [:]
        for info in all.values {
            guard let root = owner[info.pid], let usage = Self.usage(of: info.pid) else { continue }
            let key = ProcessKey(pid: info.pid, started: info.started)
            let current = Counters(own: usage.own, total: usage.total, gpu: gpu[info.pid] ?? 0, written: usage.written)
            counters[key] = current
            totals[root, default: 0] += current.total
            let before = previous[key]
            var cpuShare = 0.0, gpuShare = 0.0, activity = 0.0
            if let elapsed, elapsed > 0 {
                let own = current.own &- min(before?.own ?? 0, current.own)
                alive[root, default: 0] += own
                cpuShare = Double(own) * Self.timebase / elapsed * 100
                activity = Double(current.total &- min(before?.total ?? 0, current.total)) * Self.timebase / elapsed * 100
                gpuShare = Double(current.gpu &- min(before?.gpu ?? 0, current.gpu)) / elapsed * 100
            }
            groups[root, default: GroupUsage()].processes.append(
                ProcessUsage(pid: info.pid, name: info.name, cpu: cpuShare, memory: usage.memory, gpu: gpuShare, started: info.started, parent: info.parent, activity: activity,
                             isCommand: commands.contains(info.pid), orphaned: info.parent == 1,
                             listening: commands.contains(info.pid) && listens(info.pid, key), paused: info.paused, wrote: current.written > before?.written ?? 0))
        }
        for (root, group) in groups {
            var group = group
            group.memory = group.processes.reduce(0) { $0 + $1.memory }
            group.gpu = group.processes.reduce(0) { $0 + $1.gpu }
            group.processes.sort { ($0.cpu, Double($0.memory), Double($0.pid)) > ($1.cpu, Double($1.memory), Double($1.pid)) }
            if let elapsed, elapsed > 0 {
                // 编译一类任务由大量短命进程组成，两次采样之间就已结束。它们的时间会计入回收它们的父进程，
                // 因此整组“自身加已回收”的增量更完整；与逐个进程的增量取较大者。
                let whole = previousGroups[root].map { totals[root]! &- min($0, totals[root]!) } ?? 0
                group.cpu = Double(max(whole, alive[root] ?? 0)) * Self.timebase / elapsed * 100
            }
            groups[root] = group
        }
        previous = counters
        listeners = listeners.filter { counters[$0.key] != nil }
        previousGroups = totals
        previousTime = now
        return groups
    }

    // MARK: 进程

    /// 打开的文件较多时查询较慢，因此沿用一段时间；尚未监听的可能随时开始，沿用得短一些。
    private func listens(_ pid: Int32, _ key: ProcessKey) -> Bool {
        let now = ProcessInfo.processInfo.systemUptime
        if let known = listeners[key], now - known.at < (known.value ? 60 : 5) { return known.value }
        let value = Self.listens(pid)
        listeners[key] = (now, value)
        return value
    }

    static func listens(_ pid: Int32) -> Bool {
        let size = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, nil, 0)
        if size > 0 {
            var list = [proc_fdinfo](repeating: proc_fdinfo(), count: Int(size) / MemoryLayout<proc_fdinfo>.stride + 16)
            let used = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, &list, Int32(list.count * MemoryLayout<proc_fdinfo>.stride))
            for item in list.prefix(max(0, Int(used)) / MemoryLayout<proc_fdinfo>.stride) where item.proc_fdtype == UInt32(PROX_FDTYPE_SOCKET) {
                var info = socket_fdinfo()
                let wanted = Int32(MemoryLayout<socket_fdinfo>.stride)
                guard proc_pidfdinfo(pid, item.proc_fd, PROC_PIDFDSOCKETINFO, &info, wanted) == wanted, info.psi.soi_kind == Int32(SOCKINFO_TCP) else { continue }
                if info.psi.soi_proto.pri_tcp.tcpsi_state == Int32(TSI_S_LISTEN) { return true }
            }
        }
        return false
    }

    private func processes() -> [Int32: Info] {
        var pids = [Int32](repeating: 0, count: 8192)
        let count = Int(proc_listallpids(&pids, Int32(pids.count * MemoryLayout<Int32>.stride)))
        var result: [Int32: Info] = [:]
        for pid in pids.prefix(max(0, count)) where pid > 1 {
            var info = proc_bsdinfo()
            let size = Int32(MemoryLayout<proc_bsdinfo>.stride)
            guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size, info.pbi_uid == user else { continue }
            let long = withUnsafeBytes(of: info.pbi_name) { Self.text($0) }
            let short = withUnsafeBytes(of: info.pbi_comm) { Self.text($0) }
            result[pid] = Info(pid: pid, parent: Int32(bitPattern: info.pbi_ppid), started: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
                               name: long.isEmpty ? short : long, paused: info.pbi_status == UInt32(SSTOP), group: getsid(pid))
        }
        return result
    }

    private static func text(_ bytes: UnsafeRawBufferPointer) -> String {
        String(decoding: bytes.prefix { $0 != 0 }, as: UTF8.self)
    }

    /// 各进程所属的会话进程，以及其中属于命令的进程。
    private func classify(_ all: [Int32: Info], _ roots: [Root]) -> (owner: [Int32: Int32], commands: Set<Int32>) {
        let byPID = Dictionary(roots.map { ($0.pid, $0) }, uniquingKeysWith: { a, _ in a })
        let bySession = Dictionary(roots.map { ($0.session, $0.pid) }, uniquingKeysWith: { a, _ in a })
        let rootGroups = Set(roots.compactMap { all[$0.pid]?.group })
        // 会话进程的上级：终端、桌面版等。由另一个会话的命令启动的，上级仍是那个会话的命令。
        var hosts: Set<Int32> = []
        for root in roots {
            var chain: [Int32] = [], next = all[root.pid]?.parent ?? 0
            while next > 1, byPID[next] == nil, !chain.contains(next) {
                chain.append(next)
                next = all[next]?.parent ?? 0
            }
            if byPID[next] == nil { hosts.formUnion(chain) }
        }

        enum Owner { case root(Int32), none, blocked }
        var known: [Int32: Owner] = [:], commands: Set<Int32> = [], used: Set<ProcessKey> = []
        var outside: Set<ProcessKey> = [], outsideNow: Set<Int32> = []

        func application(ofRoot pid: Int32) -> Int32? {
            guard let info = all[pid] else { return nil }
            let key = ProcessKey(pid: pid, started: info.started)
            if let known = applications[key] { return known }
            let app = Self.responsible(for: pid).flatMap { getsid($0) == 1 ? $0 : nil }
            applications[key] = .some(app)
            return app
        }

        /// claude 进程，包括没有列出的：隐藏的会话，以及由命令启动、尚未写入记录的
        func isClaude(_ pid: Int32) -> Bool {
            guard let info = all[pid], info.name == "claude" || info.name.first?.isNumber == true else { return false }
            let key = ProcessKey(pid: pid, started: info.started)
            if let known = agents[key] { return known }
            // 同一程序也以其他名称充当 grep 等工具，因此以参数中的名称为准。
            let answer = Processes.arguments(of: pid)?.first.map { ($0 as NSString).lastPathComponent == "claude" } ?? false
            agents[key] = answer
            return answer
        }

        func find(_ pid: Int32) -> Owner {
            if byPID[pid] != nil { return .root(pid) }
            if let answer = known[pid] { return answer }
            // 上级属于其他用户（例如终端里的 login），来源不明。
            guard let info = all[pid] else { return .blocked }
            known[pid] = .blocked
            let detached = info.parent <= 1, parent = detached ? Owner.none : find(info.parent)
            let key = ProcessKey(pid: pid, started: info.started), past = remembered[key]
            func owner(of session: String?, _ root: ProcessKey? = nil) -> Owner? {
                guard let session else { return nil }
                if let root = bySession[session] { return .root(root) }
                if let root, byPID[root.pid] != nil, all[root.pid]?.started == root.started { return .root(root.pid) }
                return detached && past?.isRoot != true ? .root(Self.ended) : nil
            }

            var answer = Owner.none, isCommand = false
            let isHost = hosts.contains(pid)
            if isHost, Self.multiplexers.contains(info.name) {
                answer = .blocked
            } else if case .root(let root) = parent {
                answer = parent
                let listed = byPID[info.parent], within = byPID[root]
                if listed?.hasCommands ?? isClaude(info.parent) {
                    isCommand = isShell(pid, key)
                    if isCommand, info.group == pid, let session = within?.session { shellGroups[pid] = session }
                } else if listed == nil { isCommand = commands.contains(info.parent) || past?.isCommand == true }
                if within?.hasCommands == false || isClaude(pid) { isCommand = false }
            } else if let past, let found = owner(of: past.session, past.root) {
                (answer, isCommand) = (found, past.isCommand)
            } else if let found = owner(of: shellGroups[info.group]) {
                (answer, isCommand) = (found, true)
            } else if case .blocked = parent {
                answer = .blocked
            } else if detached && info.group <= 1 || outsiders.contains(key) || outsideGroups.contains(info.group) {
                answer = .blocked
            } else {
                used.insert(key)
                let origin = origins[key] ?? {
                    var origin = Self.origin(of: pid)
                    origin.responsible = Self.responsible(for: pid)
                    return origin
                }()
                origins[key] = origin
                // 会话标识可能已更换，此时以执行命令的 claude 进程为准。
                let root = origin.session.flatMap { bySession[$0] } ?? origin.claude.flatMap { origin.isCommand && byPID[$0] != nil && (all[$0]?.started ?? .max) <= info.started ? $0 : nil }
                // 会话打开的应用（例如终端）里由用户运行的程序，同样继承了会话的环境变量，但与会话无关。
                // 在终端中启动的会话，其命令与会话进程由同一应用负责，不在此列。
                if origin.session != nil, let app = origin.app, root.flatMap(application(ofRoot:)) != app {
                    answer = .blocked
                } else if isHost, !origin.isCommand {
                    answer = .blocked
                } else if let found = root.map(Owner.root) ?? owner(of: origin.session) {
                    (answer, isCommand) = (found, origin.isCommand)
                    // 同一命令中环境变量不可读取的系统程序，此后可凭进程会话号识别。
                    if isCommand, info.group > 1, !rootGroups.contains(info.group), let session = origin.session { shellGroups[info.group] = session }
                } else if detached, let claude = origin.responsible, byPID[claude]?.hasCommands == true, !rootGroups.contains(info.group) {
                    // 单独运行的系统程序：计入会话，但无从确认是否为命令，因此只提醒。
                    answer = .root(claude)
                }
            }
            known[pid] = answer
            if isCommand { commands.insert(pid) }
            if case .blocked = answer, info.group > 1, !isHost, past == nil, shellGroups[info.group] == nil {
                outside.insert(key)
                outsideNow.insert(info.group)
            }
            return answer
        }

        var result: [Int32: Int32] = [:]
        for pid in all.keys { if case .root(let root) = find(pid) { result[pid] = root } }
        origins = origins.filter { used.contains($0.key) }
        shells = shells.filter { all[$0.key.pid]?.started == $0.key.started }
        applications = applications.filter { all[$0.key.pid]?.started == $0.key.started }
        agents = agents.filter { all[$0.key.pid]?.started == $0.key.started }
        let groups = Set(all.values.map(\.group))
        shellGroups = shellGroups.filter { groups.contains($0.key) }
        outsiders = outside
        // 会话进程自身所在的进程会话号不能算作外部：在终端里启动的会话与其终端标签页共用同一个。
        outsideGroups = outsideNow.union(outsideGroups.filter { groups.contains($0) }).subtracting(rootGroups).subtracting(shellGroups.keys)
        // 会话记录暂时缺失时，其进程这一次没有归属，但仍须记得。
        let earlier = remembered.filter { all[$0.key.pid]?.started == $0.key.started }
        remembered = Dictionary(uniqueKeysWithValues: result.compactMap { pid, root in
            guard let info = all[pid] else { return nil }
            let key = ProcessKey(pid: pid, started: info.started)
            guard let session = byPID[root]?.session ?? remembered[key]?.session ?? shellGroups[info.group] ?? origins[key]?.session else { return nil }
            return (key, Past(session: session, isCommand: commands.contains(pid), isRoot: pid == root, root: all[root].map { ProcessKey(pid: root, started: $0.started) } ?? remembered[key]?.root))
        }).merging(earlier) { new, _ in new }
        // 脱离了命令而仍承载着某个会话的进程，只计入、不干预：结束它会连带其中的会话；它等待该会话时看上去也是闲置的。
        commands.subtract(hosts)
        return (result, commands)
    }

    private func isShell(_ pid: Int32, _ key: ProcessKey) -> Bool {
        if let answer = shells[key] { return answer }
        let answer = Self.isCommand(pid)
        shells[key] = answer
        return answer
    }

    /// claude 的直接子进程是否为命令：参数中有环境快照或命令的收尾标记；命令以 exec 换成其他程序后，则凭独立的进程会话号与环境变量中的标记。
    /// 载入环境快照失败的会话没有前者。claude 自身使用的 git 等也有独立的进程会话号，但没有命令的标记。
    static func isCommand(_ pid: Int32) -> Bool {
        if let arguments = Processes.arguments(of: pid), arguments.contains(where: { $0.contains("shell-snapshots/snapshot-") || $0.contains("__CLAUDE_CC_RETURN_TO") }) { return true }
        return getsid(pid) == pid && origin(of: pid).isCommand
    }

    /// 进程环境变量中的 CLAUDE_CODE_SESSION_ID，以及是否带有命令的标记。
    private static func origin(of pid: Int32) -> Origin {
        var mib: [Int32] = [CTL_KERN, KERN_PROCARGS2, pid]
        var size = 0
        guard sysctl(&mib, 3, nil, &size, nil, 0) == 0, size > 4 else { return Origin() }
        var buffer = [UInt8](repeating: 0, count: size)
        guard sysctl(&mib, 3, &buffer, &size, nil, 0) == 0 else { return Origin() }
        return buffer.withUnsafeBytes { bytes -> Origin in
            func end(of marker: StaticString) -> Int? {
                guard let base = bytes.baseAddress, let hit = memmem(base, size, marker.utf8Start, marker.utf8CodeUnitCount) else { return nil }
                return UnsafeRawPointer(hit) - base + marker.utf8CodeUnitCount
            }
            func value(of marker: StaticString) -> String? { end(of: marker).map { String(decoding: bytes[$0..<size].prefix { $0 != 0 }, as: UTF8.self) } }
            guard let session = value(of: "\0CLAUDE_CODE_SESSION_ID=") else { return Origin() }
            return Origin(session: session, isCommand: end(of: "\0CLAUDE_CODE_CHILD_SESSION=") != nil, claude: value(of: "\0CLAUDE_PID=").flatMap { Int32($0) })
        }
    }

    /// 系统记录的、对该进程负责的进程。父进程退出后仍可查到；没有此接口时返回 nil。
    private static func responsible(for pid: Int32) -> Int32? {
        typealias Query = @convention(c) (pid_t) -> pid_t
        guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "responsibility_get_pid_responsible_for_pid") else { return nil }
        let answer = unsafeBitCast(symbol, to: Query.self)(pid)
        return answer > 1 && answer != pid ? answer : nil
    }

    private static func usage(of pid: Int32) -> (own: UInt64, total: UInt64, memory: UInt64, written: UInt64)? {
        var info = rusage_info_v4()
        let status = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
        }
        guard status == 0 else { return nil }
        let own = info.ri_user_time + info.ri_system_time
        return (own, own + info.ri_child_user_time + info.ri_child_system_time, info.ri_phys_footprint, info.ri_logical_writes)
    }

    // MARK: GPU

    /// 各进程累计占用 GPU 的时间（纳秒）。取自图形驱动登记的客户端信息；没有此信息的机型返回空。
    private static func gpuTime() -> [Int32: UInt64] {
        var result: [Int32: UInt64] = [:]
        var accelerators: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOAccelerator"), &accelerators) == KERN_SUCCESS else { return [:] }
        defer { IOObjectRelease(accelerators) }
        while case let accelerator = IOIteratorNext(accelerators), accelerator != 0 {
            defer { IOObjectRelease(accelerator) }
            var clients: io_iterator_t = 0
            guard IORegistryEntryGetChildIterator(accelerator, kIOServicePlane, &clients) == KERN_SUCCESS else { continue }
            defer { IOObjectRelease(clients) }
            while case let client = IOIteratorNext(clients), client != 0 {
                defer { IOObjectRelease(client) }
                // 形如 "pid 830, Finder"
                guard let creator = IORegistryEntryCreateCFProperty(client, "IOUserClientCreator" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? String,
                      let pid = creator.split(separator: ",").first?.split(separator: " ").last.flatMap({ Int32($0) }),
                      let usage = IORegistryEntryCreateCFProperty(client, "AppUsage" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? [[String: Any]] else { continue }
                result[pid, default: 0] += usage.reduce(0) { $0 + (($1["accumulatedGPUTime"] as? NSNumber)?.uint64Value ?? 0) }
            }
        }
        return result
    }
}
