import Darwin
import Foundation

/// 本机整体的内存与处理器状况。
struct SystemLoad: Equatable {
    /// 系统判定的内存压力，与“活动监视器”中的绿、黄、红一致
    enum Pressure: Int {
        case normal = 1, warning = 2, critical = 4
        var title: String { self == .normal ? L("正常") : self == .warning ? L("偏高") : L("告急") }
    }

    var memory: UInt64
    var cores: Int
    /// 系统估计的可用内存比例，0–100
    var freePercent: Int
    var pressure: Pressure
    var swapUsed: UInt64 = 0

    /// 内存压力，0–100；与“活动监视器”中的压力曲线同源
    var pressurePercent: Int { min(max(100 - freePercent, 0), 100) }
    /// 例如“内存压力 18%”；系统判定为偏高或告急时一并注明
    var pressureText: String { pressure == .normal ? L("内存压力 \(pressurePercent)%") : L("内存压力 \(pressurePercent)%，\(pressure.title)") }

    var available: UInt64 { memory / 100 * UInt64(max(0, freePercent)) }

    static func current() -> SystemLoad {
        func number(_ name: String) -> Int32? {
            var value: Int32 = 0
            var size = MemoryLayout<Int32>.size
            return sysctlbyname(name, &value, &size, nil, 0) == 0 ? value : nil
        }
        var swap = xsw_usage()
        var size = MemoryLayout<xsw_usage>.size
        let hasSwap = sysctlbyname("vm.swapusage", &swap, &size, nil, 0) == 0
        let info = ProcessInfo.processInfo
        return SystemLoad(memory: info.physicalMemory, cores: info.activeProcessorCount,
                          freePercent: Int(number("kern.memorystatus_level") ?? 100),
                          pressure: number("kern.memorystatus_vm_pressure_level").flatMap { Pressure(rawValue: Int($0)) } ?? .normal,
                          swapUsed: hasSwap ? swap.xsu_used : 0)
    }
}

/// 根据连续采样判断异常，并给出应当采取的干预。只作判断，不执行。
///
/// 干预对象仅限会话为执行命令而启动的进程。各种异常的阈值与处理方式由设置决定（AppSettings.Watch），
/// 由轻到重为：提醒、降低优先级、暂停（可恢复）、结束。次数有上限；用户选择继续运行的进程不再干预。
/// 正在监听端口的服务至多暂停，除非它自身就是持续增长的进程；已关闭的会话所遗留的进程只提醒。
final class Watchdog {
    struct Group {
        var root: Int32
        var session: String
        var processes: [ProcessUsage]
        /// 整组的 CPU 占用，含两次采样之间已结束的进程
        var cpu = 0.0
    }

    /// 同一会话中的同名进程合并判断：单个进程增长与大量进程堆积都能发现。
    struct Family: Hashable {
        var root: Int32
        var name: String
    }

    enum Finding: Hashable {
        /// 持续增长：起始与当前占用、历时、按目前速度多久后用尽可用内存
        case leak(from: UInt64, to: UInt64, span: TimeInterval, exhaustedIn: TimeInterval?)
        case leftovers(count: Int, memory: UInt64)
        case limit(total: UInt64, limit: UInt64)
        case sessionLimit(memory: UInt64, limit: UInt64)
        case shortage(freePercent: Int, swap: UInt64)
        case cpu(percent: Double, cores: Int, span: TimeInterval)
        case gpu(percent: Double, span: TimeInterval)
        /// 结束占用最多的进程后，内存仍然告急
        case elsewhere

        var kind: String {
            switch self {
            case .leak: return "leak"
            case .leftovers: return "leftovers"
            case .limit: return "limit"
            case .sessionLimit: return "sessionLimit"
            case .shortage: return "shortage"
            case .cpu: return "cpu"
            case .gpu: return "gpu"
            case .elsewhere: return "elsewhere"
            }
        }
    }

    struct Notice: Hashable {
        private var owner: Recorded?
        var process: String?
        var root: Int32?
        var finding: Finding
        var session: String? { owner?.wrappedValue }

        init(session: String? = nil, process: String? = nil, root: Int32? = nil, finding: Finding) {
            (owner, self.process, self.root, self.finding) = (session.map(Recorded.init), process, root, finding)
        }
    }

    enum Operation: String { case lowerPriority, pause, terminate }

    /// 结束进程的前提。先暂停、等待片刻后再结束时，届时须仍然成立。
    enum Condition: String, Codable { case always, tight, critical }

    /// 据以处理的设置
    enum Cause: String, Codable { case leak, leftover, shortage, sessionLimit, cpu, gpu }

    struct Action: Hashable {
        var operation: Operation
        var cause: Cause
        var root: Int32
        var session: String
        var process: String
        var targets: [ProcessKey]
        var memory: UInt64
        /// 中文原文，见 Recorded
        var reason: String
        var condition = Condition.always
        /// 正在监听端口的不结束
        var sparesListeners = true
    }

    struct Result {
        var notices: [Notice] = []
        var actions: [Action] = []
        /// 系统内存吃紧或会话超过上限；系统内存告急
        var tight = false, critical = false
        /// 内存状况已恢复正常一分钟以上
        var calm = false
        /// 情况紧急，应缩短采样间隔
        var urgent = false
    }

    static let actionWindow: TimeInterval = 1800
    /// 结束占用最多的进程后，在此时间内再次告急，说明内存主要由会话以外的程序占用
    static let reliefWindow: TimeInterval = 300
    static let noticeInterval: TimeInterval = 600
    /// 同名进程新增达到此数才算不断增多
    static let pile = 5

    private struct Point { var at: Date; var memory: UInt64 }

    /// 持续成立的状况。短暂中断不算结束。
    private struct Streak {
        private(set) var since: Date?
        private var last: Date?

        mutating func update(_ holds: Bool, _ now: Date, gap: TimeInterval = 15) {
            if holds {
                since = since ?? now
                last = now
            } else if let last, now.timeIntervalSince(last) >= gap { (since, self.last) = (nil, nil) }
        }

        func lasted(_ now: Date) -> TimeInterval { since.map { now.timeIntervalSince($0) } ?? -1 }
    }

    /// 进程是否仍然存在。会话记录可能暂时缺失，不能以某次采样中没有出现为准。
    private let exists: (ProcessKey) -> Bool
    private var recent: [String: Date] = [:]
    private var history: [Family: [Point]] = [:]
    private var traces: [ProcessKey: [Point]] = [:]
    private var announcedLeaks: [Family: UInt64] = [:]
    private var announcedLeftovers: Set<Family> = []
    private var lastActive: [ProcessKey: Date] = [:]
    private var exempt: Set<ProcessKey> = []
    private var lowered: Set<ProcessKey> = []
    /// 已要求结束、尚未退出的进程，不重复处理
    private var terminated: Set<ProcessKey> = []
    private var lastHeavy: Date?
    private var pauses: [Date] = []
    private var terminations: [Date] = []
    private var overLimitSince: Date?
    private var announcedLimit = false
    private var pressureSince: Date?
    private var criticalSince: Date?
    private var calmSince: Date?
    private var announcedShortage = false
    /// 仅因占用最多而处理的进程，以及当时各进程的占用
    private struct Attempt { var at: Date; var keys: Set<ProcessKey>; var memory: [ProcessKey: UInt64] }
    private var attempt: Attempt?
    private var announcedElsewhere = false
    /// 最近一次要求结束的时间，以及被要求结束的进程全部退出的时间
    private var lastTermination: Date?
    private var lastExit: Date?
    /// 暂停对其无效的进程
    private var unpausable: Set<ProcessKey> = []
    private var busy = Streak()
    private var announcedCPU = false
    private var graphics = Streak()
    private var announcedGraphics = false
    private var overSession: [Int32: Date] = [:]
    private var announcedSessions: Set<Int32> = []
    private var lastSessionAction: [Int32: Date] = [:]

    init(exists: @escaping (ProcessKey) -> Bool = ProcessControl.matches) { self.exists = exists }

    /// 用户选择让该进程继续运行。
    func exempt(_ keys: [ProcessKey]) {
        exempt.formUnion(keys)
        release(keys)
    }

    /// 原定结束的进程没有结束，此后可再次处理。
    func release(_ keys: [ProcessKey]) {
        guard !terminated.isDisjoint(with: keys) || attempt.map({ !$0.keys.isDisjoint(with: keys) }) == true else { return }
        terminated.subtract(keys)
        if let attempt, !attempt.keys.isDisjoint(with: keys) { self.attempt = nil }
    }

    /// 暂停后随即又运行起来的进程，不再尝试暂停；需要时仍可结束。
    func cannotPause(_ keys: [ProcessKey]) { unpausable.formUnion(keys) }

    /// options 为各项阈值与处理方式。level 相关的取舍都体现在其中，此处不作额外假定。held 为用户手动暂停的进程，不作处理。
    func evaluate(_ groups: [Group], system: SystemLoad, options: AppSettings.Watch, now: Date, held: Set<ProcessKey> = []) -> Result {
        var result = Result()
        var families: [Family: [ProcessUsage]] = [:]
        var names: [Int32: String] = [:]
        for group in groups {
            names[group.root] = group.session
            for process in group.processes { families[Family(root: group.root, name: process.name), default: []].append(process) }
        }
        let spans = [1.0, 2, 4, 6].map { Double(options.leakMinutes) * 60 * $0 }
        let trees = groups.map { Tree($0.processes) }
        trackActivity(trees, now: now)
        history = record(history, families.mapValues { $0.reduce(0) { $0 + $1.memory } }, keep: spans.last! + 60, now: now)
        traces = record(traces, Dictionary(groups.flatMap { $0.processes.map { ($0.key, $0.memory) } }, uniquingKeysWith: { a, _ in a }), keep: spans.last! + 60, now: now)
        pauses.removeAll { now.timeIntervalSince($0) > Self.actionWindow }
        terminations.removeAll { now.timeIntervalSince($0) > Self.actionWindow }

        // 系统内存状况：持续 5 秒才算，避免瞬时波动。
        pressureSince = system.pressure == .normal ? nil : pressureSince ?? now
        criticalSince = system.pressure == .critical ? criticalSince ?? now : nil
        let short = pressureSince.map { now.timeIntervalSince($0) >= 5 } ?? false, critical = criticalSince.map { now.timeIntervalSince($0) >= 5 } ?? false
        let total = groups.reduce(UInt64(0)) { $0 + $1.processes.reduce(0) { $0 + $1.memory } }
        let limit = UInt64(options.totalLimitGB) << 30
        let overLimit = limit > 0 && total > limit
        overLimitSince = overLimit ? overLimitSince ?? now : nil
        let aboveLimit = overLimitSince.map { now.timeIntervalSince($0) >= 30 } ?? false
        let tight = short || aboveLimit
        calmSince = system.pressure == .normal && !overLimit ? calmSince ?? now : nil
        let calm = calmSince.map { now.timeIntervalSince($0) } ?? 0
        (result.tight, result.critical, result.calm) = (tight, critical, calm >= 60)

        func allowed(_ family: Family, _ process: ProcessUsage) -> Bool {
            family.root != ProcessSampler.ended && process.isCommand && !exempt.contains(process.key) && !terminated.contains(process.key) && !held.contains(process.key)
                && !AppSettings.matches(process.name, options.protectedProcesses) && !AppSettings.matches(names[family.root] ?? "", options.protectedSessions)
        }

        /// 对该进程实际采取的操作；无需操作时为 nil。growing 表示该进程自身在持续增长。
        func operation(_ response: AppSettings.Response, _ family: Family, _ process: ProcessUsage, growing: Bool) -> Operation? {
            guard allowed(family, process) else { return nil }
            let pause: Operation? = process.paused || unpausable.contains(process.key) ? nil : .pause
            switch response {
            case .ignore, .notify: return nil
            case .lowerPriority: return process.lowered || lowered.contains(process.key) || process.listening ? nil : .lowerPriority
            case .pause: return pause
            case .terminate: return !process.listening || growing ? .terminate : pause
            }
        }

        @discardableResult
        func act(_ cause: Cause, _ response: AppSettings.Response, _ family: Family, _ processes: [ProcessUsage], _ reason: String, _ condition: Condition = .always, growing: Bool = false, counts: Bool = true) -> Bool {
            var acted = false
            for (kind, targets) in Dictionary(grouping: processes, by: { operation(response, family, $0, growing: growing) }) {
                guard let kind else { continue }
                switch kind {
                case .pause:
                    guard pauses.count < options.maximumPauses else { continue }
                    pauses.append(now)
                case .terminate:
                    guard terminations.count < options.maximumTerminations || !counts else { continue }
                    if counts { terminations.append(now) }
                    lastTermination = now
                    terminated.formUnion(targets.map(\.key))
                case .lowerPriority: lowered.formUnion(targets.map(\.key))
                }
                acted = true
                result.actions.append(Action(operation: kind, cause: cause, root: family.root, session: names[family.root] ?? "", process: family.name, targets: targets.map(\.key),
                                             memory: targets.reduce(0) { $0 + $1.memory }, reason: reason, condition: condition, sparesListeners: !growing))
            }
            return acted
        }

        /// 占用最多的一条命令中，占去大部分内存的进程。以命令的整棵进程树为单位：不同命令中的同名进程互不相关，不合并计算。
        /// kind 限定实际采取的操作，where 进一步限定进程，root 限定会话。
        func largest(_ response: AppSettings.Response, atLeast minimum: UInt64, root: Int32? = nil, kind: Operation? = nil, where eligible: (ProcessUsage) -> Bool = { _ in true }) -> (family: Family, processes: [ProcessUsage], memory: UInt64)? {
            // 一次只作一种操作：监听端口的服务与其他进程分开计算，各自须达到下限。
            guard let kind else { return [.terminate, .pause].compactMap { largest(response, atLeast: minimum, root: root, kind: $0, where: eligible) }.max { $0.memory < $1.memory } }
            var best: (family: Family, processes: [ProcessUsage], memory: UInt64)?
            for (group, tree) in zip(groups, trees) where root == nil || group.root == root {
                let able = group.processes.filter { $0.isCommand && eligible($0) && operation(response, Family(root: group.root, name: $0.name), $0, growing: false) == kind }
                for (_, processes) in Dictionary(grouping: able, by: { tree.command(of: $0).pid }) {
                    let chosen = Self.major(processes) { Double($0.memory) }, memory = chosen.reduce(UInt64(0)) { $0 + $1.memory }
                    guard memory >= max(minimum, 1), memory > best?.memory ?? 0, let first = chosen.first else { continue }
                    best = (Family(root: group.root, name: first.name), chosen, memory)
                }
            }
            return best
        }

        if options.shortage != .ignore {
            if short, !announcedShortage {
                announcedShortage = true
                result.notices.append(Notice(finding: .shortage(freePercent: system.freePercent, swap: system.swapUsed)))
            }
            // 恢复正常持续五分钟后，再次吃紧才重新提醒。
            if calm > 300 { (announcedShortage, announcedElsewhere) = (false, false) }
        }
        if aboveLimit, !announcedLimit {
            announcedLimit = true
            result.notices.append(Notice(finding: .limit(total: total, limit: limit)))
        } else if !overLimit, total < limit / 10 * 9 {
            announcedLimit = false
        }

        // 持续增长。提醒以同名进程的合计为准；干预只针对自身确在增长的进程，或大量新增的同名进程。
        var suspects: [(family: Family, processes: [ProcessUsage], memory: UInt64, exhaustedIn: TimeInterval?, growing: Bool)] = []
        if options.leak != .ignore {
            for (family, processes) in families {
                let able = processes.filter { allowed(family, $0) }
                let whole = leak(history[family] ?? [], spans: spans, minimum: Double(options.leakGrowthMB), options: options, available: system.available)
                let each = able.compactMap { p in leak(traces[p.key] ?? [], spans: spans, minimum: 64, options: options, available: system.available).map { (process: p, leak: $0) } }
                let growth = each.reduce(0.0) { $0 + Double($1.process.memory) - Double($1.leak.from) }
                let grows = growth >= Double(options.leakGrowthMB) * 1_048_576
                guard let shown = whole ?? (grows ? each.max { $0.process.memory < $1.process.memory }?.leak : nil) else { continue }

                if grows {
                    let from = Dictionary(uniqueKeysWithValues: each.map { ($0.process.key, Double($0.leak.from)) })
                    let growing = Self.major(each.map(\.process)) { Double($0.memory) - (from[$0.key] ?? 0) }
                    suspects.append((family, growing, growing.reduce(0) { $0 + $1.memory }, shown.exhaustedIn, true))
                } else if whole != nil {
                    let new = able.filter { !$0.listening && (traces[$0.key]?.first).map { now.timeIntervalSince($0.at) < shown.span * 0.9 } ?? false }
                    let memory = new.reduce(UInt64(0)) { $0 + $1.memory }
                    if new.count >= Self.pile, memory >= UInt64(options.leakGrowthMB) << 20 { suspects.append((family, new, memory, shown.exhaustedIn, false)) }
                }
                let memory = processes.reduce(UInt64(0)) { $0 + $1.memory }
                // 已提醒过的，占用再翻一倍才重新提醒。
                if announcedLeaks[family].map({ memory >= $0 * 2 }) ?? true {
                    announcedLeaks[family] = memory
                    result.notices.append(Notice(session: names[family.root], process: family.name, root: family.root,
                                                 finding: .leak(from: shown.from, to: whole == nil ? shown.to : memory, span: shown.span, exhaustedIn: shown.exhaustedIn)))
                }
            }
            suspects.sort { $0.memory > $1.memory }
        }
        announcedLeaks = announcedLeaks.filter { families[$0.key] != nil }

        // 残留进程：父进程已退出，且连同全部下级进程长期没有占用处理器
        var leftovers: [(family: Family, processes: [ProcessUsage], memory: UInt64)] = []
        if options.leftover != .ignore {
            var found: [Family: [ProcessUsage]] = [:]
            for (group, tree) in zip(groups, trees) {
                for process in group.processes where process.orphaned && process.isCommand {
                    let whole = tree.descendants(of: process)
                    guard whole.allSatisfy({ $0.isCommand && !$0.listening && !$0.paused && !exempt.contains($0.key) }),
                          now.timeIntervalSince(lastActive[process.key] ?? now) >= Double(options.leftoverMinutes) * 60 else { continue }
                    found[Family(root: group.root, name: process.name), default: []] += whole
                }
            }
            for (family, idle) in found {
                let memory = idle.reduce(UInt64(0)) { $0 + $1.memory }
                guard memory >= UInt64(options.leftoverMB) << 20 else { continue }
                leftovers.append((family, idle, memory))
                if announcedLeftovers.insert(family).inserted {
                    result.notices.append(Notice(session: names[family.root], process: family.name, root: family.root, finding: .leftovers(count: idle.count, memory: memory)))
                }
            }
            leftovers.sort { $0.memory > $1.memory }
        }
        announcedLeftovers = announcedLeftovers.filter { family in leftovers.contains { $0.family == family } }

        // 要求结束的进程全部退出后，再留出时间让系统回收内存；始终不退出的不无限等待。
        terminated = terminated.filter(exists)
        if terminated.isEmpty, let last = lastTermination { (lastExit, lastTermination) = (max(last, now), nil) }
        let since = { (time: Date?) in time.map { now.timeIntervalSince($0) } ?? .infinity }
        let settling = since(lastTermination) < Double(options.graceSeconds) + 60 || since(lastExit) < 10 || since(pauses.max()) < 15

        // 系统内存告急时每次只处理一组；没有可处理的，仍按各项设置处理。
        var handled = false
        if critical, options.shortage.intervenes {
            let minimum = UInt64(options.criticalMinimumMB) << 20
            // 结束的次数用尽后改为暂停，至少使其不再增长。
            let ends = options.shortage == .terminate, spent = ends && options.maximumTerminations > 0 && terminations.count >= options.maximumTerminations
            let response: AppSettings.Response = spent ? .pause : options.shortage

            // 刚结束过占用最多的进程而仍然告急，说明内存主要由会话以外的程序占用，不再结束其他只是较大的进程；其后才启动或增长起来的除外。
            let useless = attempt.map { criticalSince! <= $0.at || since($0.at) < Self.reliefWindow } ?? false
            func remember(_ processes: [ProcessUsage]) {
                attempt = Attempt(at: now, keys: Set(processes.map(\.key)), memory: Dictionary(groups.flatMap { $0.processes.map { ($0.key, $0.memory) } }, uniquingKeysWith: { a, _ in a }))
            }
            func fresh(_ process: ProcessUsage) -> Bool {
                guard useless, let attempt else { return true }
                return Double(process.memory) - Double(attempt.memory[process.key] ?? 0) >= min(Double(process.memory) / 2, Double(minimum))
            }
            // 同名进程增多而各自没有增长的，可能分属互不相关的命令，不据此结束；同一条命令的由占用最多一项处理。
            let suspect = suspects.first { s in s.growing && s.memory >= minimum && s.processes.contains { operation(response, s.family, $0, growing: s.growing) != nil } }
            let ending = response == .terminate ? largest(response, atLeast: minimum, kind: .terminate, where: fresh) : nil
            // 暂停不会释放内存，因此先考虑能够结束的，除非监听端口的服务占用多得多。
            let pausing = largest(response, atLeast: minimum, kind: .pause)
            let biggest = max(ending?.memory ?? 0, pausing?.memory ?? 0)
            let idle = response == .terminate ? leftovers.filter { item in item.processes.contains { allowed(item.family, $0) } } : []

            if settling {
                handled = true
            } else if !idle.isEmpty {
                // 闲置的残留进程一次全部结束，计为一次。
                for item in idle { handled = act(.shortage, .terminate, item.family, item.processes, Recorded.L("系统内存告急，结束长期闲置的残留进程"), .critical, counts: !handled) || handled }
            } else if let suspect, suspect.memory >= biggest / 2 {
                // 占用相差悬殊时，先处理真正占去内存的，而不是恰好在增长的。
                handled = act(.shortage, response, suspect.family, suspect.processes, Recorded.L("系统内存告急，且该进程的内存持续增长"), .critical, growing: true)
            } else if let ending, ending.memory >= (pausing?.memory ?? 0) / 2 {
                handled = act(.shortage, response, ending.family, ending.processes, Recorded.L("系统内存告急，该进程占用最多"), .critical)
                if handled { remember(ending.processes) }
            } else if let pausing {
                handled = act(.shortage, response, pausing.family, pausing.processes, Recorded.L("系统内存告急，该进程占用最多"), .critical)
                // 内存主要由它占用，此后同样不再结束其他只是较大的进程。
                if handled, response == .terminate { remember(pausing.processes) }
            } else if useless, !announcedElsewhere, largest(response, atLeast: minimum) != nil {
                announcedElsewhere = true
                result.notices.append(Notice(finding: .elsewhere))
            }
        }
        if !handled {
            var counted = false
            for item in leftovers where tight || !options.leftoverOnlyWhenTight {
                counted = act(.leftover, options.leftover, item.family, item.processes, short ? Recorded.L("系统内存吃紧，进程已长期闲置") : tight ? Recorded.L("会话内存超过上限，进程已长期闲置") : Recorded.L("进程已长期闲置"), options.leftoverOnlyWhenTight ? .tight : .always, counts: !counted) || counted
            }
            for item in suspects {
                let soon = item.exhaustedIn.map { $0 <= Double(options.leakExhaustMinutes) * 60 } ?? false
                guard tight || soon || !options.leakOnlyWhenTight else { continue }
                let reason = short ? item.growing ? Recorded.L("系统内存吃紧，且该进程的内存持续增长") : Recorded.L("系统内存吃紧，且同名进程不断增多")
                    : tight ? item.growing ? Recorded.L("会话内存超过上限，且该进程的内存持续增长") : Recorded.L("会话内存超过上限，且同名进程不断增多")
                    : soon ? Recorded.L("按目前的增长速度，可用内存将在 \(options.leakExhaustMinutes) 分钟内用尽")
                    : item.growing ? Recorded.L("该进程的内存持续增长") : Recorded.L("同名进程不断增多")
                act(.leak, options.leak, item.family, item.processes, reason,
                    options.leakOnlyWhenTight && !soon ? .tight : .always, growing: item.growing)
            }
        }

        // 单个会话的上限。已暂停的进程不会再增长，不计入；其余的仍超过上限时继续处理。
        let sessionLimit = UInt64(options.sessionLimitGB) << 30
        if sessionLimit > 0, options.sessionLimit != .ignore {
            for group in groups where group.root != ProcessSampler.ended {
                let memory = group.processes.reduce(UInt64(0)) { $0 + $1.memory }
                guard memory > sessionLimit else {
                    overSession[group.root] = nil
                    if memory < sessionLimit / 10 * 9 { announcedSessions.remove(group.root) }
                    continue
                }
                let since = overSession[group.root] ?? now
                overSession[group.root] = since
                guard now.timeIntervalSince(since) >= 30 else { continue }
                if announcedSessions.insert(group.root).inserted {
                    result.notices.append(Notice(session: group.session, root: group.root, finding: .sessionLimit(memory: memory, limit: sessionLimit)))
                }
                // 正在结束的同样不计；本轮已有处理的，待其生效后再看。占用很小的命令，处理了也无济于事。
                let running = group.processes.reduce(UInt64(0)) { $1.paused || terminated.contains($1.key) ? $0 : $0 + $1.memory }
                guard result.actions.isEmpty, running > sessionLimit, lastSessionAction[group.root].map({ now.timeIntervalSince($0) >= Double(30 + options.graceSeconds) }) ?? true,
                      let item = largest(options.sessionLimit, atLeast: sessionLimit / 10, root: group.root) else { continue }
                if act(.sessionLimit, options.sessionLimit, item.family, item.processes, Recorded.L("会话内存超过上限，该进程占用最多")) { lastSessionAction[group.root] = now }
            }
        }
        overSession = overSession.filter { names[$0.key] != nil }
        lastSessionAction = lastSessionAction.filter { names[$0.key] != nil }
        announcedSessions.formIntersection(names.keys)

        // 处理器
        if options.cpu != .ignore {
            let percent = groups.reduce(0.0) { $0 + max($1.cpu, $1.processes.reduce(0) { $0 + $1.cpu }) }
            let saturated = percent >= Double(system.cores * options.cpuPercent)
            busy.update(saturated, now)
            if busy.lasted(now) >= Double(options.cpuMinutes) * 60 {
                if !announcedCPU {
                    announcedCPU = true
                    result.notices.append(Notice(finding: .cpu(percent: percent, cores: system.cores, span: busy.lasted(now))))
                }
                if options.cpu == .lowerPriority {
                    // 从命令的最上层起降低，此后新启动的下级进程随之继承，不必逐个处理。
                    for (group, tree) in zip(groups, trees) {
                        let heavy = Dictionary(grouping: group.processes.filter { $0.isCommand && $0.cpu >= 50 }) { tree.command(of: $0) }
                        for (top, processes) in heavy where !top.lowered && !lowered.contains(top.key) {
                            guard let name = processes.max(by: { $0.cpu < $1.cpu })?.name else { continue }
                            act(.cpu, .lowerPriority, Family(root: group.root, name: name), tree.descendants(of: top), Recorded.L("会话持续占满处理器"))
                        }
                    }
                } else if options.cpu.intervenes, lastHeavy.map({ now.timeIntervalSince($0) >= 60 }) ?? true {
                    // 暂停或结束时每分钟只处理占用最多的一组。
                    let load = families.mapValues { $0.filter { $0.cpu >= 50 && !$0.paused } }
                        .filter { item in item.value.contains { operation(options.cpu, item.key, $0, growing: false) != nil } }
                    if let item = load.max(by: { $0.value.reduce(0) { $0 + $1.cpu } < $1.value.reduce(0) { $0 + $1.cpu } }) {
                        lastHeavy = now
                        act(.cpu, options.cpu, item.key, item.value, Recorded.L("会话持续占满处理器，该进程占用最多"))
                    }
                }
            } else if busy.since == nil { announcedCPU = false }
        }

        // 图形处理器
        if options.gpu != .ignore {
            let percent = groups.reduce(0.0) { $0 + $1.processes.reduce(0) { $0 + $1.gpu } }
            graphics.update(percent >= Double(options.gpuPercent), now)
            if graphics.lasted(now) >= Double(options.gpuMinutes) * 60 {
                if !announcedGraphics {
                    announcedGraphics = true
                    result.notices.append(Notice(finding: .gpu(percent: percent, span: graphics.lasted(now))))
                    let load = families.mapValues { $0.reduce(0.0) { $0 + $1.gpu } }
                    if let item = load.filter({ $0.value > 0 }).max(by: { $0.value < $1.value })?.key {
                        act(.gpu, options.gpu, item, families[item]!.filter { $0.gpu >= 10 }, Recorded.L("会话持续占满图形处理器，该进程占用最多"))
                    }
                }
            } else if graphics.since == nil { announcedGraphics = false }
        }

        lowered = lowered.filter(exists)
        exempt = exempt.filter(exists)
        unpausable = unpausable.filter(exists)
        // 反复涨落或反复启动的进程会多次符合条件，同一情况十分钟内只提醒一次。
        recent = recent.filter { now.timeIntervalSince($0.value) < Self.noticeInterval }
        result.notices = result.notices.filter { notice in
            let key = "\(notice.root ?? -1)|\(notice.process ?? "")|\(notice.finding.kind)"
            guard recent[key] == nil else { return false }
            recent[key] = now
            return true
        }
        result.urgent = pressureSince != nil || !suspects.isEmpty
        return result
    }

    /// 一组进程的上下级关系。
    private struct Tree {
        private var byPID: [Int32: ProcessUsage] = [:]
        private var children: [Int32: [ProcessUsage]] = [:]
        var processes: [ProcessUsage]

        init(_ processes: [ProcessUsage]) {
            self.processes = processes
            for process in processes {
                byPID[process.pid] = process
                children[process.parent, default: []].append(process)
            }
        }

        /// 自身与全部下级
        func descendants(of process: ProcessUsage) -> [ProcessUsage] {
            var result = [process], index = 0, seen: Set = [process.pid]
            while index < result.count {
                result += (children[result[index].pid] ?? []).filter { seen.insert($0.pid).inserted }
                index += 1
            }
            return result
        }

        func parent(of process: ProcessUsage) -> ProcessUsage? { process.parent == process.pid ? nil : byPID[process.parent] }

        /// 该进程所在命令的最上层进程
        func command(of process: ProcessUsage) -> ProcessUsage {
            var top = process, steps = 0
            while let next = parent(of: top), next.isCommand, steps < 64 { (top, steps) = (next, steps + 1) }
            return top
        }
    }

    /// 按数值从大到小，取合计达到八成的最少几项。
    private static func major(_ processes: [ProcessUsage], by value: (ProcessUsage) -> Double) -> [ProcessUsage] {
        let ranked = processes.map { ($0, value($0)) }.filter { $0.1 > 0 }.sorted { $0.1 > $1.1 }
        let goal = ranked.reduce(0) { $0 + $1.1 } * 0.8
        var sum = 0.0, result: [ProcessUsage] = []
        for (process, value) in ranked where sum < goal {
            result.append(process)
            sum += value
        }
        return result
    }

    /// 记录各项的变化。间隔不足 5 秒的只留最新一次，采样再密也不会过多。
    private func record<Key: Hashable>(_ old: [Key: [Point]], _ values: [Key: UInt64], keep: TimeInterval, now: Date) -> [Key: [Point]] {
        Dictionary(uniqueKeysWithValues: values.map { key, memory in
            var points = old[key] ?? []
            if points.count >= 2, now.timeIntervalSince(points[points.count - 2].at) < 5 { points.removeLast() }
            points.append(Point(at: now, memory: memory))
            if let first = points.firstIndex(where: { now.timeIntervalSince($0.at) <= keep }), first > 0 { points.removeFirst(first) }
            return (key, points)
        })
    }

    /// 下级进程仍在工作的，自身也算在工作：等待下级完成时本就不占用处理器。
    private func trackActivity(_ trees: [Tree], now: Date) {
        var next: [ProcessKey: Date] = [:]
        for tree in trees {
            for process in tree.processes where next[process.key] != now { next[process.key] = lastActive[process.key] ?? now }
            for process in tree.processes where max(process.cpu, process.activity) >= 1 || process.gpu >= 1 {
                var current: ProcessUsage? = process, steps = 0
                while let active = current, steps < 64 {
                    next[active.key] = now
                    (current, steps) = (tree.parent(of: active), steps + 1)
                }
            }
        }
        lastActive = next
    }

    /// 持续增长：增幅达到设定值，全程几乎没有回落，后段没有放缓。加载数据、编译等先升后平的情形不符合。
    private func leak(_ points: [Point], spans: [TimeInterval], minimum: Double, options: AppSettings.Watch, available: UInt64) -> (from: UInt64, to: UInt64, span: TimeInterval, exhaustedIn: TimeInterval?)? {
        guard let last = points.last else { return nil }
        for span in spans {
            let window = points.filter { last.at.timeIntervalSince($0.at) <= span }
            guard let first = window.first, window.count >= 8, last.at.timeIntervalSince(first.at) >= span * 0.9 else { continue }
            let from = Double(first.memory), to = Double(last.memory), growth = to - from
            guard growth >= minimum * 1_048_576, growth >= from * Double(options.leakGrowthPercent) / 100 else { continue }
            var peak = 0.0, fall = 0.0
            for point in window {
                peak = max(peak, Double(point.memory))
                fall = max(fall, peak - Double(point.memory))
            }
            guard fall <= growth * 0.1 else { continue }
            // 三等分，每段都应有可观的增长。
            let third = last.at.timeIntervalSince(first.at) / 3
            func level(_ part: Double) -> Double { Double(window.last { $0.at.timeIntervalSince(first.at) <= third * part + 0.001 }?.memory ?? first.memory) }
            let steps = [level(1) - from, level(2) - level(1), to - level(2)]
            guard steps.allSatisfy({ $0 >= growth * 0.15 }) else { continue }
            let rate = steps[2] / third
            return (first.memory, last.memory, last.at.timeIntervalSince(first.at), rate > 0 ? Double(available) / rate : nil)
        }
        return nil
    }
}
