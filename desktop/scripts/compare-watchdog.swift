import Foundation

// 以原版的看护逻辑与暂停清单写出随机的情形及其结果，供桌面版逐步比较（两者须完全相同）。改动任何一方的规则后运行：
//
//   B=$(mktemp -d); swiftc -Onone -swift-version 5 -D TESTING -parse-as-library -target arm64-apple-macos15 -module-cache-path $B/cache \
//     -import-objc-header core/include/usage_core.h -L <libusage_core.a 所在的文件夹> -lusage_core -o $B/compare desktop/scripts/compare-watchdog.swift $(find Sources -name '*.swift')
//   $B/compare watchdog $B/watchdog.jsonl 1 400; $B/compare pauses $B/pauses.jsonl 1 2000        种类、文件、起始的种子、个数
//   cd desktop/src-tauri; WATCHDOG_CASES=$B/watchdog.jsonl PAUSES_CASES=$B/pauses.jsonl cargo test --lib -- --ignored same_as_the_original
//
// 400 个情形约 46 MB，因此不入库。

/// SplitMix64：同一种子总得到同一情形
private struct Mix: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E3779B97F4A7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58476D1CE4E5B9
        z = (z ^ (z >> 27)) &* 0x94D049BB133111EB
        return z ^ (z >> 31)
    }
}
private var g = Mix(state: 0)
private func chance(_ p: Double) -> Bool { Double.random(in: 0..<1, using: &g) < p }
private func pick<T>(_ list: [T]) -> T { list[Int.random(in: 0..<list.count, using: &g)] }
private func real(_ a: Double, _ b: Double) -> Double { Double.random(in: a..<b, using: &g) }

private final class Actor {
    var pid: Int32, name: String, parent: Int32, root: Int32
    var command: Bool, orphaned: Bool, listening: Bool, paused = false, lowered = false
    var memory: Double, rate: Double, wobble: Double, cpu: Double, gpu: Double, activity: Double
    var stubborn: Bool, slips: Bool
    init(pid: Int32, root: Int32, parent: Int32) {
        self.pid = pid; self.root = root; self.parent = parent
        name = pick(["node", "python3", "clang", "tool", "java", "cargo"])
        command = chance(0.85); orphaned = chance(0.35); listening = chance(0.2)
        memory = pick([real(50, 400), real(200, 3000), real(1000, 12000)])
        rate = chance(0.3) ? real(0.5, 40) : 0
        wobble = chance(0.2) ? real(0, 0.4) : 0
        cpu = chance(0.3) ? real(50, 700) : chance(0.5) ? 0 : real(0, 3)
        gpu = chance(0.15) ? real(10, 100) : 0
        activity = chance(0.1) ? real(1, 50) : 0
        stubborn = chance(0.15); slips = chance(0.1)
    }
}

@main
enum Compare {
    /// 一个随机的情形：其中的进程各自增长、涨落、启动与退出，并照看护的决定暂停或结束
    static func watchdog(_ seed: UInt64) -> [String: Any] {
        g = Mix(state: seed)
        var options = AppSettings.Watch()
        let all = AppSettings.Response.allCases
        if chance(0.4) { AppSettings.Preset.full.apply(to: &options) } else {
            (options.leak, options.leftover, options.sessionLimit, options.shortage, options.cpu, options.gpu) = (pick(all), pick(all), pick(all), pick(all), pick(all), pick(all))
        }
        if chance(0.5) { options.gpu = pick(all) }
        options.leakGrowthMB = pick([100, 512, 1024]); options.leakGrowthPercent = pick([10, 50]); options.leakMinutes = pick([1, 2, 5]); options.leakOnlyWhenTight = chance(0.5)
        options.leakExhaustMinutes = pick([5, 15]); options.leftoverMinutes = pick([1, 3, 10]); options.leftoverMB = pick([64, 512, 1024]); options.leftoverOnlyWhenTight = chance(0.5)
        options.totalLimitGB = pick([0, 0, 8, 20]); options.sessionLimitGB = pick([0, 0, 4, 10]); options.criticalMinimumMB = pick([512, 2048, 4096])
        options.cpuPercent = pick([50, 85]); options.cpuMinutes = pick([1, 3]); options.gpuPercent = pick([50, 90]); options.gpuMinutes = pick([1, 3])
        options.graceSeconds = pick([0, 10, 30]); options.maximumPauses = pick([0, 2, 5]); options.maximumTerminations = pick([0, 1, 5])
        if chance(0.15) { options.protectedProcesses = [pick(["node", "to", "zzz"])] }
        if chance(0.1) { options.protectedSessions = [pick(["会话1", "x"])] }
        let cores = pick([4, 14])
        var system = SystemLoad(memory: 36 << 30, cores: cores, freePercent: pick([8, 30, 60]), pressure: .normal, swapUsed: 1 << 30)

        var actors: [Actor] = [], next: Int32 = 100, world: Set<Int32> = [], held: Set<Int32> = []
        let roots: [Int32] = chance(0.3) ? [1, 2, 0] : chance(0.5) ? [1, 0] : [1]
        func spawn() {
            let root = pick(roots), siblings = actors.filter { $0.root == root }
            actors.append(Actor(pid: next, root: root, parent: !siblings.isEmpty && chance(0.5) ? pick(siblings).pid : pick([0, root])))
            next += 1
        }
        (0..<Int.random(in: 1...9, using: &g)).forEach { _ in spawn() }
        let dog = Watchdog { world.contains($0.pid) }
        var now = 1_000_000.0, steps: [[String: Any]] = [], phase = 0
        for _ in 0..<Int.random(in: 60...260, using: &g) {
            let dt = pick([1.0, 3, 5, 10, 10, 10])
            now += dt
            if phase == 0 {
                system.pressure = pick([.normal, .normal, .warning, .critical, .critical]); phase = Int.random(in: 1...40, using: &g)
                system.freePercent = pick([4, 12, 40, 60])
            }
            phase -= 1
            if chance(0.04) { spawn() }
            if chance(0.02), !actors.isEmpty { actors.remove(at: Int.random(in: 0..<actors.count, using: &g)) }
            for a in actors {
                if !a.paused { a.memory += a.rate * dt / 5 }
                if chance(0.01) { a.rate = chance(0.5) ? 0 : real(0, 60) }
                if chance(0.01) { a.cpu = chance(0.5) ? 0 : real(0, 900) }
                if chance(0.005) { a.listening.toggle() }
                if a.slips { a.paused = false }
            }
            world = Set(actors.map(\.pid))
            // 会话记录偶尔暂时缺失
            let missing = chance(0.03) ? pick(roots) : -1
            var pre: [[Any]] = []
            if chance(0.02), let a = actors.randomElement(using: &g) { dog.exempt([ProcessKey(pid: a.pid, started: 1)]); pre.append(["exempt", a.pid]) }
            if chance(0.02), let a = actors.randomElement(using: &g) { dog.release([ProcessKey(pid: a.pid, started: 1)]); pre.append(["release", a.pid]) }
            if chance(0.02), let a = actors.randomElement(using: &g) { dog.cannotPause([ProcessKey(pid: a.pid, started: 1)]); pre.append(["cannotPause", a.pid]) }
            if chance(0.02), let a = actors.randomElement(using: &g) { held.formSymmetricDifference([a.pid]) }
            var groups: [Watchdog.Group] = [], shown: [[String: Any]] = []
            for root in roots where root != missing {
                let list = actors.filter { $0.root == root }.map { a -> ProcessUsage in
                    let memory = UInt64(max(1, a.memory * (1 - a.wobble * real(0, 1))) * 1_048_576) + UInt64(a.pid)
                    let cpu = a.paused ? 0 : a.cpu * real(0.8, 1.2)
                    return ProcessUsage(pid: a.pid, name: a.name, cpu: cpu, memory: memory, gpu: a.paused ? 0 : a.gpu, started: 1, parent: a.parent, activity: a.activity,
                                        isCommand: a.command, orphaned: a.orphaned, listening: a.command && a.listening, paused: a.paused, lowered: a.lowered)
                }
                let cpu = chance(0.2) ? real(0, 1500) : 0
                groups.append(.init(root: root, session: "会话\(root)", processes: list, cpu: cpu))
                shown.append(["root": root, "cpu": cpu, "processes": list.map { [$0.pid, $0.name, $0.parent, $0.cpu, $0.memory, $0.gpu, $0.activity, $0.isCommand, $0.orphaned, $0.listening, $0.paused, $0.lowered] as [Any] }])
            }
            let out = dog.evaluate(groups, system: system, options: options, now: Date(timeIntervalSince1970: now), held: Set(held.map { ProcessKey(pid: $0, started: 1) }))
            func text(_ n: Watchdog.Notice) -> String {
                let f: String
                switch n.finding {
                case .leak(let a, let b, let s, let e): f = "\(a) \(b) \(String(format: "%.3f", s)) \(e.map { String(format: "%.2f", $0) } ?? "-")"
                case .leftovers(let c, let m): f = "\(c) \(m)"
                case .limit(let a, let b): f = "\(a) \(b)"
                case .sessionLimit(let a, let b): f = "\(a) \(b)"
                case .shortage(let p, let s): f = "\(100 - p) \(s)"
                case .cpu(let p, let c, let s): f = "\(String(format: "%.4f", p)) \(c) \(String(format: "%.3f", s))"
                case .gpu(let p, let s): f = "\(String(format: "%.4f", p)) \(String(format: "%.3f", s))"
                case .elsewhere: f = ""
                }
                return "\(n.finding.kind)|\(n.root ?? -1)|\(n.process ?? "")|\(n.session ?? "")|\(f)"
            }
            let actions = out.actions.map { "\($0.operation)|\($0.cause)|\($0.root)|\($0.session)|\($0.process)|\($0.targets.map(\.pid).sorted())|\($0.memory)|\($0.reason)|\($0.condition)|\($0.sparesListeners)" }
            steps.append(["now": now, "pressure": system.pressure.rawValue, "free": system.freePercent, "held": Array(held), "world": Array(world), "pre": pre, "groups": shown,
                          "notices": out.notices.map(text).sorted(), "actions": actions.sorted(), "flags": [out.tight, out.critical, out.calm, out.urgent]])
            // 照决定执行
            for action in out.actions {
                for key in action.targets {
                    guard let a = actors.first(where: { $0.pid == key.pid }) else { continue }
                    switch action.operation {
                    case .lowerPriority: a.lowered = true
                    case .pause: a.paused = true
                    case .terminate: if !a.stubborn, chance(0.8) { actors.removeAll { $0.pid == key.pid } }
                    }
                }
            }
            if chance(0.03), let a = actors.first(where: \.paused) { a.paused = false; if chance(0.5) { dog.exempt([ProcessKey(pid: a.pid, started: 1)]); pre = [["exempt", a.pid]]; steps[steps.count - 1]["post"] = pre } }
        }
        let watch = try! JSONSerialization.jsonObject(with: JSONEncoder().encode(options))
        return ["seed": seed, "options": watch, "cores": cores, "steps": steps]
    }

    /// 随机地列入、移除与推进时间
    static func pauses(_ seed: UInt64) -> [String: Any] {
        g = Mix(state: seed)
        let start = Date(timeIntervalSince1970: 5_000_000)
        var list = PauseList(path: nil), uptime = 1000.0, wall = 0.0, count = 0
        var stopped: Set<Int32> = [], alive = Set((1...12).map { Int32($0) })
        func key(_ pid: Int32) -> ProcessKey { ProcessKey(pid: pid, started: 1) }
        func told(_ item: PauseList.Item) -> String { "\(item.process) \(item.keys.map(\.pid)) \(item.deadline.map { String(Int($0)) } ?? "-") \(item.resumesWhenCalm) \(item.wasPaused) \(Int(item.remindedAt.timeIntervalSince(start)))" }
        func told(_ decisions: [PauseList.Decision]) -> [String] {
            decisions.map {
                switch $0 {
                case .terminate(let i): return "terminate " + told(i)
                case .keep(let i): return "keep " + told(i)
                case .resume(let i): return "resume " + told(i)
                case .remind(let i): return "remind " + told(i)
                case .release(let keys): return "release \(keys.map(\.pid).sorted())"
                case .slipped(let i): return "slipped " + told(i)
                }
            }
        }
        var steps: [[String: Any]] = []
        for _ in 0..<80 {
            var step: [String: Any] = [:]
            switch Int.random(in: 0..<10, using: &g) {
            case 0..<4:
                let keys = Array(Set((0..<Int.random(in: 1...3, using: &g)).map { _ in Int32.random(in: 1...12, using: &g) })).sorted(), deadline = chance(0.5) ? uptime + pick([0, 5, 30]) : nil
                var holders: [ProcessKey: [ProcessKey]] = [:]
                for pid in keys where chance(0.6) { holders[key(pid)] = Array(Set((0..<Int.random(in: 1...3, using: &g)).map { _ in Int32.random(in: 9...16, using: &g) })).sorted().map(key) }
                let condition = pick([Watchdog.Condition.always, .tight, .critical]), automatic = chance(0.8), at = start + wall
                count += 1
                list.add(.init(date: at, keys: keys.map(key), holders: holders, session: "s", process: "p\(count)", memory: 1, reason: "r", automatic: automatic, deadline: deadline, condition: condition, remindedAt: at))
                stopped.formUnion(keys)
                step = ["do": "add", "process": "p\(count)", "keys": keys, "holders": holders.map { [$0.key.pid, $0.value.map(\.pid)] as [Any] }, "deadline": deadline as Any? ?? NSNull(), "condition": condition.rawValue, "automatic": automatic, "out": [String]()]
            case 4:
                let keys = [Int32.random(in: 1...12, using: &g), Int32.random(in: 1...12, using: &g)]
                step = ["do": "remove", "keys": keys, "out": ["\(list.remove(keys.map(key)).map(\.pid).sorted())"]]
                stopped.subtract(keys)
            default:
                let by = pick([1.0, 5, 30, 600, 3600])
                (uptime, wall) = (uptime + by, wall + by)
                if chance(0.2) { stopped.remove(Int32.random(in: 1...12, using: &g)) }
                if chance(0.1) { alive.formSymmetricDifference([Int32.random(in: 1...12, using: &g)]) }
                let tight = chance(0.4), critical = chance(0.3), calm = chance(0.3), may = chance(0.6)
                let out = list.step(uptime: uptime, tight: tight, critical: critical, calm: calm, now: start + wall, isPaused: { stopped.contains($0.pid) }, exists: { alive.contains($0.pid) }, mayTerminate: { _ in may })
                step = ["do": "step", "tight": tight, "critical": critical, "calm": calm, "may": may, "stopped": Array(stopped), "alive": Array(alive), "out": told(out)]
            }
            (step["uptime"], step["wall"]) = (uptime, wall)
            step["items"] = list.items.map { told($0) + " " + $0.holders.map { "\($0.key.pid):\($0.value.map(\.pid))" }.sorted().joined(separator: ",") }
            step["held"] = list.held.map(\.pid).sorted()
            step["remaining"] = list.remaining(uptime: uptime) as Any? ?? NSNull()
            steps.append(step)
        }
        return ["seed": seed, "steps": steps]
    }

    static func main() {
        let arguments = CommandLine.arguments
        guard arguments.count == 5, let first = UInt64(arguments[3]), let count = UInt64(arguments[4]) else { print("用法见文件开头"); exit(1) }
        FileManager.default.createFile(atPath: arguments[2], contents: nil)
        let file = FileHandle(forWritingAtPath: arguments[2])!
        for seed in first..<(first + count) {
            file.write(try! JSONSerialization.data(withJSONObject: arguments[1] == "pauses" ? pauses(seed) : watchdog(seed)) + [10])
        }
        exit(0)
    }
}
