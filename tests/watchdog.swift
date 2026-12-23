import Foundation
@testable import SessionHelper

private let gb: UInt64 = 1 << 30

func watch(_ preset: AppSettings.Preset) -> AppSettings.Watch {
    var watch = AppSettings.Watch()
    preset.apply(to: &watch)
    return watch
}

/// 按脚本推进时间，向看护逻辑提供采样。
private final class Scene {
    var gone: Set<Int32> = []
    /// 被要求结束的进程，从采样中消失后即视为已退出；其他进程暂时缺失不算退出
    private var present: Set<Int32> = [], ended: Set<Int32> = []
    lazy var watchdog = Watchdog { [unowned self] in !gone.contains($0.pid) && (present.contains($0.pid) || !ended.contains($0.pid)) }
    var now = Date(timeIntervalSince1970: 2_000_000)
    var system = SystemLoad(memory: 36 * gb, cores: 14, freePercent: 60, pressure: .normal)
    var options = watch(.full)
    var notices: [Watchdog.Notice] = []
    var actions: [Watchdog.Action] = []

    func process(_ name: String, _ pid: Int32, _ memory: Double, cpu: Double = 5, command: Bool = true, orphaned: Bool = false, paused: Bool = false, listening: Bool = false, parent: Int32 = 0, wrote: Bool = false) -> ProcessUsage {
        ProcessUsage(pid: pid, name: name, cpu: cpu, memory: UInt64(memory * Double(gb)), gpu: 0, started: 1, parent: parent, isCommand: command, orphaned: orphaned, listening: listening, paused: paused, wrote: wrote)
    }

    var held: Set<ProcessKey> = []

    func run(_ seconds: Double, step: Double = 10, root: Int32 = 1, _ processes: (Double) -> [ProcessUsage]) {
        var elapsed = 0.0
        while elapsed <= seconds {
            let list = processes(elapsed)
            present = Set(list.map(\.pid))
            let result = watchdog.evaluate([.init(root: root, session: "会话", processes: list)], system: system, options: options, now: now, held: held)
            notices += result.notices
            actions += result.actions
            ended.formUnion(result.actions.filter { $0.operation == .terminate }.flatMap { $0.targets.map(\.pid) })
            now += step
            elapsed += step
        }
    }

    var leaks: Int { notices.filter { if case .leak = $0.finding { return true } else { return false } }.count }
    /// 除已要求结束的进程外，其余照常存在
    func alive(_ list: [ProcessUsage]) -> [ProcessUsage] { list.filter { p in !actions.contains { $0.operation == .terminate && $0.targets.contains(p.key) } } }
    var spins: Int { notices.filter { if case .spinning = $0.finding { return true } else { return false } }.count }
    func count(_ operation: Watchdog.Operation) -> Int { actions.filter { $0.operation == operation }.count }
}

func testWatchdog() {
    var s = Scene()
    s.run(900) { [s.process("tool", 2, 1 + $0 / 900 * 2.5)] }
    check(s.leaks == 1 && s.actions.isEmpty, "内存持续增长：提醒一次；内存充足时不干预")

    s = Scene()
    s.run(1800) { [s.process("build", 2, $0 < 120 ? 1 + $0 / 20 : 7)] }
    check(s.leaks == 0, "先升后平（加载数据、编译）不算泄漏")
    s = Scene()
    s.run(1800) { [s.process("saw", 2, 2 + 2 * ($0 / 200).truncatingRemainder(dividingBy: 1))] }
    check(s.leaks == 0, "反复涨落（垃圾回收）不算泄漏")
    s = Scene()
    s.run(1800) { t in (0..<Int32(1 + t / 60)).map { s.process("node", 10 + $0, 0.1) } }
    check(s.leaks >= 1, "同名进程越积越多时提醒")

    s = Scene(); s.system.freePercent = 12
    s.run(900) { [s.process("tool", 2, 1 + $0 / 60)] }
    check(s.count(.pause) >= 1 && s.count(.terminate) == 0, "可用内存将在 15 分钟内用尽时暂停")
    s = Scene(); s.system.freePercent = 12
    s.run(900) { [s.process("claude", 1, 1 + $0 / 60, command: false)] }
    check(s.leaks >= 1 && s.actions.isEmpty, "会话进程自身增长时只提醒，不干预")
    s = Scene(); s.system.freePercent = 12; s.options = watch(.notify)
    s.run(900) { [s.process("tool", 2, 1 + $0 / 60)] }
    check(s.leaks >= 1 && s.actions.isEmpty, "仅提醒时不干预")
    s = Scene(); s.system.freePercent = 12; s.watchdog.exempt([ProcessKey(pid: 2, started: 1)])
    s.run(900) { [s.process("tool", 2, 1 + $0 / 60)] }
    check(s.actions.isEmpty, "用户选择继续运行的进程不再干预")

    s = Scene()
    s.run(400) { [s.process("tool", 2, 2 + $0 / 60)] }
    s.system.pressure = .critical
    s.run(10) { [s.process("tool", 2, 9 + $0 / 60)] }
    check(s.actions.last?.operation == .terminate && s.actions.last?.targets.map(\.pid) == [2], "系统内存告急时结束持续增长的进程")
    s = Scene(); s.system.pressure = .critical
    s.run(0, step: 1) { _ in [s.process("tool", 2, 20)] }
    s.run(3, step: 1) { _ in [s.process("tool", 2, 20)] }
    s.system.pressure = .normal
    s.run(20, step: 1) { _ in [s.process("tool", 2, 20)] }
    check(s.actions.isEmpty, "告急须持续数秒才算")
    s = Scene(); s.system.pressure = .critical; s.options = watch(.pause)
    s.run(600) { [s.process("tool", 2, 2 + $0 / 60)] }
    check(s.count(.terminate) == 0, "仅暂停时任何情况下都不结束进程")
    s = Scene(); s.system.pressure = .critical
    s.run(1700) { t in s.alive((0..<Int32(40)).map { n in s.process("p\(n)", 100 + n, 5 + t / 100, paused: s.actions.contains { $0.operation == .pause && $0.process == "p\(n)" }) }) }
    check(s.count(.terminate) == AppSettings.Watch().maximumTerminations, "半小时内的结束次数有上限：\(s.count(.terminate))")
    s = Scene(); s.system.pressure = .critical
    s.run(60) { _ in [s.process("small", 2, 1)] }
    check(s.actions.isEmpty, "占用不大的进程，告急时也不结束")

    s = Scene()
    s.run(700) { _ in (0..<20).map { s.process("dotnet", 10 + $0, 0.1, cpu: 0, orphaned: true) } }
    check(s.notices.contains { if case .leftovers(20, _) = $0.finding { return true } else { return false } } && s.actions.isEmpty, "闲置的残留进程：提醒，内存充足时不结束")
    s.system.pressure = .warning
    s.run(20) { _ in (0..<20).map { s.process("dotnet", 10 + $0, 0.1, cpu: 0, orphaned: true) } }
    check(s.actions.first?.operation == .terminate && s.actions.first?.targets.count == 20, "内存吃紧时结束闲置的残留进程")
    s = Scene(); s.system.pressure = .warning
    s.run(900) { _ in [s.process("server", 9, 3, cpu: 4, orphaned: true), s.process("child", 8, 3, cpu: 0)] }
    check(s.count(.terminate) == 0, "仍在工作或未脱离会话的进程不算残留")

    s = Scene(); s.system.pressure = .warning
    s.run(900) { _ in [s.process("node", 9, 3, cpu: 0, orphaned: true, listening: true)] }
    check(s.actions.isEmpty && s.notices.count == 1, "正在监听端口的服务不算残留")

    s = Scene(); s.options.totalLimitGB = 20
    s.run(100) { _ in [s.process("tool", 2, 24)] }
    check(s.notices.count == 1 && s.actions.isEmpty, "超过会话内存上限时提醒一次")

    // 处理器空转
    s = Scene()
    s.run(3600) { t in
        let batch = Int32(t / 90)
        return [s.process("swift-build", 2, 0.1, cpu: 1), s.process("swift-frontend", 3, 1, cpu: 1350, parent: 2)] + (0..<14).map { s.process("clang", 100 + batch * 14 + $0, 0.5, cpu: 98, parent: 2) }
    }
    check(s.notices.isEmpty && s.actions.isEmpty, "会话正在执行的编译占满处理器一小时，既不提醒也不干预")
    s = Scene()
    s.run(3600) { t in
        let batch = Int32(t / 90)
        return [s.process("cargo", 2, 0.1, cpu: 1, orphaned: true)] + (0..<14).map { s.process("rustc", 100 + batch * 14 + $0, 0.5, cpu: 98, parent: 2) }
    }
    check(s.notices.isEmpty, "脱离会话的编译由短命进程组成，不算空转")
    s = Scene()
    s.run(3600) { t in [s.process("render", 2, 1, cpu: 1350, orphaned: true, wrote: t.truncatingRemainder(dividingBy: 200) == 0)] }
    check(s.notices.isEmpty, "脱离会话而不时写入文件的不算空转")
    s = Scene()
    s.run(3600) { t in [s.process("render.sh", 2, 1, cpu: 0, orphaned: true, wrote: t.truncatingRemainder(dividingBy: 200) == 0), s.process("worker", 3, 1, cpu: 100, parent: 2)] }
    check(s.notices.isEmpty, "写入文件的是同一条命令的其他进程时同样如此")
    s = Scene()
    s.run(900) { _ in [s.process("node", 2, 1, cpu: 100, orphaned: true, listening: true), s.process("child", 3, 1, cpu: 100, parent: 2), s.process("mcp", 4, 1, cpu: 100, command: false, orphaned: true)] }
    check(s.notices.isEmpty, "监听端口的服务及其下级、MCP 服务不算空转")
    let spin = { (paused: Bool) in [s.process("python3", 2, 1, cpu: paused ? 0 : 99, orphaned: true, paused: paused), s.process("clang", 3, 1, cpu: 1200)] }
    s = Scene()
    s.run(280) { _ in spin(false) }
    check(s.notices.isEmpty, "时间不足不提醒")
    s.run(3000) { _ in spin(false) }
    check(s.spins == 1 && s.notices.count == 1 && s.notices[0].process == "python3" && s.actions.isEmpty, "命令结束后仍占用处理器而没有写入文件的：提醒一次；全自动时也只提醒")
    s = Scene(); s.options.cpu = .pause
    s.run(900) { _ in spin(s.count(.pause) > 0) }
    check(s.spins == 1 && s.actions.map(\.operation) == [.pause] && s.actions[0].targets.map(\.pid) == [2], "设为暂停时只暂停空转的进程，不牵连正在编译的")
    s = Scene(); s.options.cpu = .terminate
    s.run(900) { _ in s.alive(spin(false)) }
    check(s.actions.map(\.operation) == [.terminate] && s.actions[0].targets.map(\.pid) == [2], "设为结束时同样如此")
    s = Scene(); s.options.cpu = .ignore
    s.run(900) { _ in spin(false) }
    check(s.notices.isEmpty, "设为不处理时不提醒")
    s = Scene(); s.watchdog.exempt([ProcessKey(pid: 2, started: 1)])
    s.run(900) { _ in spin(false) }
    check(s.notices.isEmpty, "用户选择继续运行的不再提醒")
    s = Scene(); s.options.cpu = .terminate
    s.run(900, root: ProcessSampler.ended) { _ in spin(false) }
    check(s.spins == 1 && s.actions.isEmpty, "已关闭的会话所遗留的只提醒")
    s = Scene()
    s.run(400) { t in [s.process("python3", 2, 1, cpu: t == 200 ? 30 : 99, orphaned: true)] }
    check(s.spins == 1, "偶尔一次较低不中断计时")

    // 自定义
    s = Scene(); s.options.leakGrowthMB = 200; s.options.leakGrowthPercent = 10; s.options.leakMinutes = 2; s.options.leakOnlyWhenTight = false; s.options.leak = .terminate
    s.run(150) { [s.process("tool", 2, 1 + $0 / 400)] }
    check(s.leaks == 1 && s.count(.terminate) == 1, "自定义泄漏阈值，一经发现即结束")
    s = Scene(); s.options.leak = .ignore; s.options.shortage = .ignore
    s.system.pressure = .warning
    s.run(900) { [s.process("tool", 2, 1 + $0 / 60)] }
    check(s.notices.isEmpty && s.actions.isEmpty, "设为不处理的项目既不提醒也不干预")
    s = Scene(); s.system.freePercent = 12; s.options.protectedProcesses = ["TOO"]
    s.run(900) { [s.process("tool", 2, 1 + $0 / 60)] }
    check(s.leaks >= 1 && s.actions.isEmpty, "受保护的进程只提醒")
    s = Scene(); s.system.freePercent = 12; s.options.protectedSessions = ["会"]
    s.run(900) { [s.process("tool", 2, 1 + $0 / 60)] }
    check(s.actions.isEmpty, "受保护的会话不干预")
    s = Scene(); s.options.sessionLimitGB = 6; s.options.sessionLimit = .pause
    s.run(120) { _ in [s.process("small", 2, 2), s.process("big", 3, 5, paused: !s.actions.isEmpty)] }
    check(s.notices.count == 1 && s.actions.map(\.process) == ["big"], "单个会话超过上限：提醒，并暂停占用最多的进程")
    s = Scene(); s.options.gpu = .notify; s.options.gpuMinutes = 1
    s.run(120) { _ in [ProcessUsage(pid: 2, name: "render", cpu: 1, memory: gb, gpu: 97, started: 1, isCommand: true)] }
    check(s.notices.count == 1, "图形处理器持续占满时提醒")
    s = Scene(); s.system.pressure = .critical; s.options.maximumTerminations = 0
    s.run(600) { _ in [s.process("tool", 2, 20)] }
    check(s.actions.isEmpty, "次数上限设为零时不结束进程")

    // 只处理真正造成问题的进程
    s = Scene()
    s.run(400) { [s.process("swift-frontend", 2, 1 + $0 / 250), s.process("hog", 3, 25)] }
    s.system.pressure = .critical
    s.run(10, step: 1) { [s.process("swift-frontend", 2, 2.6 + $0 / 250), s.process("hog", 3, 25)] }
    check(s.actions.filter { $0.operation == .terminate }.map(\.process) == ["hog"], "告急时先处理占去内存的，而不是恰好在增长的")
    s = Scene()
    s.run(400) { [s.process("node", 2, 2 + $0 / 100), s.process("node", 3, 0.2, listening: true), s.process("mongod", 4, 5, listening: true)] }
    s.system.pressure = .critical
    s.run(120) { t in [s.process("node", 3, 0.2, listening: true), s.process("mongod", 4, 5, paused: s.actions.contains { $0.process == "mongod" }, listening: true)] + (t < 20 ? [s.process("node", 2, 6.2)] : []) }
    check(s.actions.first { $0.operation == .terminate }?.targets.map(\.pid) == [2] && s.count(.terminate) == 1, "同名进程中只结束持续增长的一个")
    check(s.actions.filter { $0.targets.map(\.pid) == [4] }.map(\.operation) == [.pause] && !s.actions.contains { $0.targets.contains { $0.pid == 3 } }, "正在监听端口的服务至多暂停")
    s = Scene(); s.system.pressure = .critical; s.options.leakOnlyWhenTight = false
    s.run(400) { [s.process("tool", 2, 1 + $0 / 250, paused: !s.actions.isEmpty)] }
    check(s.count(.pause) == 1 && s.count(.terminate) == 0, "告急而没有达到占用下限的进程时，仍按泄漏的设置处理")

    // 父进程等待下级完成
    s = Scene(); s.system.pressure = .warning
    s.run(900) { _ in [s.process("python3", 2, 3, cpu: 0, orphaned: true), s.process("python3", 3, 0.3, cpu: 97, parent: 2), s.process("python3", 4, 0.3, cpu: 0, parent: 3)] }
    check(s.notices.allSatisfy { if case .leftovers = $0.finding { return false } else { return true } } && s.actions.isEmpty, "下级进程仍在工作的父进程不算残留")
    s.run(900) { _ in [s.process("python3", 2, 3, cpu: 0, orphaned: true), s.process("python3", 3, 0.3, cpu: 0, parent: 2)] }
    check(s.actions.first?.targets.map(\.pid).sorted() == [2, 3], "全部闲置后，连同下级进程一并结束")
    s = Scene(); s.system.pressure = .critical
    s.run(900, root: ProcessSampler.ended) { _ in [s.process("java", 2, 6, cpu: 0, orphaned: true)] }
    check(s.actions.isEmpty && s.notices.contains { if case .leftovers = $0.finding { return true } else { return false } }, "已关闭的会话所遗留的进程只提醒")

    // 内存主要由其他程序占用
    s = Scene(); s.system.pressure = .critical
    s.run(600) { t in (0..<8).map { s.process("job\($0)", 10 + $0, 4.5) }.filter { p in !s.actions.contains { $0.targets.contains(p.key) } } }
    check(s.count(.terminate) == 1 && s.notices.filter { $0.finding == .elsewhere }.count == 1, "结束占用最多的进程后没有好转，不再继续，并提醒一次")

    s = Scene(); s.system.pressure = .critical
    s.run(10) { _ in s.alive([s.process("tool", 2, 24)]) }
    s.system.pressure = .normal
    s.run(150) { _ in [] }
    s.system.pressure = .critical
    s.run(60) { _ in [s.process("tool", 3, 24)] }
    check(s.actions.map { $0.targets[0].pid } == [2, 3], "结束后又启动的同一命令再次占满内存时，照常处理")
    s = Scene(); s.system.pressure = .critical
    s.run(200) { _ in s.actions.isEmpty ? [s.process("a", 2, 8), s.process("b", 3, 7)] : [s.process("b", 3, 7)] }
    check(s.notices.contains { $0.finding == .elsewhere } && s.actions.count == 1, "一直告急时不继续结束没有增长的进程")
    s.system.pressure = .warning
    s.run(1200) { _ in [s.process("b", 3, 7)] }
    s.system.pressure = .critical
    s.run(60) { _ in [s.process("b", 3, 7), s.process("c", 4, 25)] }
    check(s.actions.count == 2 && s.actions[1].process == "c", "此后新出现的大进程仍会处理")
    s = Scene(); s.system.pressure = .critical
    s.run(120) { _ in [s.process("mongod", 2, 6, listening: true), s.process("job", 3, 5.5)].filter { p in !s.actions.contains { $0.operation == .terminate && $0.targets.contains(p.key) } } }
    check(s.actions.first?.process == "job" && s.actions.first?.operation == .terminate, "先结束能够结束的，而不是先暂停监听端口的服务")

    // 是否真在增长
    s = Scene(); s.system.pressure = .warning; s.watchdog.exempt([ProcessKey(pid: 2, started: 1)])
    s.run(600) { [s.process("python3", 2, 2 + $0 / 100), s.process("python3", 3, 1.8)] }
    s.system.pressure = .critical
    s.run(60) { [s.process("python3", 2, 8 + $0 / 100), s.process("python3", 3, 1.8)] }
    check(s.leaks >= 1 && s.actions.isEmpty, "增长的是用户选择继续运行的进程时，不牵连同名的其他进程")
    s = Scene(); s.system.pressure = .warning
    s.run(600) { t in [s.process("node", 2, 1 + t / 100, command: false)] + (t > 100 ? [s.process("node", 3, 1.5)] : []) }
    check(s.leaks >= 1 && s.actions.isEmpty, "增长的是 MCP 服务时，不牵连同名的命令")
    s = Scene()
    s.run(400) { t in (0..<3).filter { Double($0) * 90 <= t }.map { s.process("node", 10 + $0, 1.8, listening: true) } }
    s.system.pressure = .critical
    s.run(60) { _ in (0..<3).map { s.process("node", 10 + $0, 1.8, listening: true) } }
    check(s.count(.terminate) == 0, "先后启动、各自平稳的服务不算增长，不会结束")
    s = Scene(); s.system.pressure = .warning
    s.run(600) { t in (0..<8).map { s.process("worker", 10 + $0, 0.5 + t / 1500) } }
    check(s.count(.pause) >= 1 && s.actions[0].targets.count >= 6, "多个同名进程各自少量增长、合计较多时一并处理")
    s = Scene(); s.system.pressure = .warning
    s.run(900) { t in (0..<Int32(1 + t / 30)).map { s.process("jest", 10 + $0, 0.2) } }
    check(s.count(.pause) >= 1 && s.actions[0].reason.contains("不断增多"), "同名进程越积越多时，内存吃紧即暂停新增的")

    // 手动暂停、无法暂停，以及由短命子进程完成工作的脚本
    s = Scene(); s.system.pressure = .critical; s.held = [ProcessKey(pid: 2, started: 1)]
    s.run(120) { _ in [s.process("parked", 2, 8, paused: true)] }
    check(s.actions.isEmpty, "用户手动暂停的进程不作处理")
    s = Scene(); s.system.freePercent = 12; s.watchdog.cannotPause([ProcessKey(pid: 2, started: 1)])
    s.run(900) { [s.process("tool", 2, 1 + $0 / 60)] }
    check(s.actions.isEmpty, "暂停无效的进程不再反复暂停")
    s.system.pressure = .critical
    s.run(20) { [s.process("tool", 2, 16 + $0 / 60)] }
    check(s.count(.terminate) == 1, "暂停无效的进程，告急时仍可结束")
    s = Scene(); s.system.pressure = .warning
    s.run(900) { _ in
        var p = s.process("build.sh", 2, 3, cpu: 0, orphaned: true)
        p.activity = 9
        return [p]
    }
    check(s.actions.isEmpty, "由短命子进程完成工作的脚本不算闲置")

    // 结束之后
    s = Scene(); s.system.pressure = .critical
    s.run(1500) { t in s.alive([s.process("old", 2, 24), s.process("steady", 3, 12)] + (t >= 60 ? [s.process("new", 4, min(11.5, (t - 60) / 2))] : [])) }
    check(s.actions.map(\.process) == ["old", "new"], "已有更大而平稳的进程时，之后新出现的大进程照样处理")
    s = Scene(); s.system.pressure = .critical; s.options.leakMinutes = 1
    s.run(3600) { t in t == 100 ? [] : s.alive([s.process("a", 2, 8), s.process("b", 3, 7), s.process("c", 4, 6)]) }
    check(s.count(.terminate) == 1, "长时间告急或采样暂时缺失后，平稳的进程仍不会逐个结束")
    s = Scene(); s.system.pressure = .critical
    s.run(300) { _ in s.alive([s.process("hog", 2, 10), s.process("node", 3, 3.2, listening: true), s.process("node", 4, 1.2)]) }
    check(s.actions.map(\.process) == ["hog"], "同名的服务与普通进程分开计算，不凑成下限")
    s = Scene(); s.system.pressure = .critical
    s.run(120) { _ in s.alive([s.process("server", 2, 30, paused: s.count(.pause) > 0, listening: true), s.process("job", 3, 5)]) }
    check(s.actions.map(\.process) == ["server"] && s.actions.first?.operation == .pause, "监听端口的服务占用多得多时使其停住，不牵连其他平稳的进程")
    s = Scene(); s.system.pressure = .critical
    s.run(20) { _ in [s.process("one", 2, 12), s.process("two", 3, 10)] }
    s.watchdog.exempt([ProcessKey(pid: 2, started: 1)])
    s.run(60) { _ in s.alive([s.process("two", 3, 10)]) + [s.process("one", 2, 12)] }
    check(s.actions.map(\.process) == ["one", "two"] && !s.notices.contains { $0.finding == .elsewhere }, "用户选择继续运行后，按没有结束过处理")
    s = Scene()
    s.run(700) { _ in (0..<5).map { s.process("idle\($0)", 10 + $0, 1.1, cpu: 0, orphaned: true) } }
    s.system.pressure = .critical
    s.run(60) { _ in s.alive((0..<5).map { s.process("idle\($0)", 10 + $0, 1.1, cpu: 0, orphaned: true) } + [s.process("hog", 2, 25)]) }
    check(s.actions.filter { $0.operation == .terminate }.map(\.process).last == "hog" && s.count(.terminate) == 6, "残留进程全部结束后，随即处理占去内存的")
    s = Scene()
    s.run(700) { _ in (0..<5).map { s.process("idle\($0)", 10 + $0, 1.1, cpu: 0, orphaned: true) } }
    s.system.pressure = .critical
    s.run(30) { _ in s.alive((0..<5).map { s.process("idle\($0)", 10 + $0, 1.1, cpu: 0, orphaned: true) }) }
    check(s.count(.terminate) == 5, "残留进程一次全部结束")
    s = Scene()
    s.run(400) { [s.process("stuck", 2, 2 + $0 / 20), s.process("job", 3, 5)] }
    s.system.pressure = .critical
    s.run(50, step: 5) { _ in [s.process("stuck", 2, 22), s.process("job", 3, 5)] }
    check(s.count(.terminate) == 1 && s.actions.allSatisfy { $0.process == "stuck" }, "被要求结束的进程尚未退出时，不处理下一个")
    s = Scene(); s.system.pressure = .critical; s.options.maximumTerminations = 1
    s.run(200) { t in s.alive([s.process("x", 2, 6 + t / 50), s.process("y", 3, t > 100 ? 14 : 1, paused: s.count(.pause) > 0)]) }
    check(s.count(.terminate) == 1 && s.actions.contains { $0.operation == .pause && $0.process == "y" }, "结束的次数用尽后改为暂停")

    s = Scene(); s.system.pressure = .critical
    s.run(300) { _ in s.alive((0..<5).map { s.process("python3", 10 + $0, 1.3) }) }
    check(s.actions.isEmpty, "不同命令中的同名进程互不相关，不合并计算")
    s = Scene(); s.system.pressure = .critical
    s.run(20) { _ in s.alive([s.process("cargo", 2, 0.2), s.process("rustc", 3, 3, parent: 2), s.process("ld", 4, 3, parent: 2)]) }
    check(s.actions.count == 1 && s.actions[0].targets.map(\.pid).sorted() == [3, 4], "同一条命令的各级进程合并计算")
    s = Scene(); s.system.pressure = .critical
    s.run(200, step: 3) { t in s.alive([s.process("first", 2, 12), s.process("second", 3, 9 + t * 4 / 60)]) }
    check(s.actions.map(\.process) == ["first", "second"], "结束后又增长数 GB 的进程随即处理，不必等到翻倍")
    s = Scene()
    s.run(1700) { t in t.truncatingRemainder(dividingBy: 340) < 330 ? [s.process("job", 100 + Int32(t / 340), 0.5 + t.truncatingRemainder(dividingBy: 340) / 60)] : [] }
    check((1...3).contains(s.leaks), "反复启动的同类任务，十分钟内只提醒一次：\(s.leaks)")

    // 单个会话的上限只处理有意义的
    s = Scene(); s.options.sessionLimitGB = 6; s.options.sessionLimit = .pause
    s.run(300) { _ in [s.process("claude", 1, 3.5, command: false), s.process("node", 5, 3, command: false), s.process("git", 2, 0.05)] }
    check(s.actions.isEmpty && s.notices.count == 1, "超出上限的不是命令时，不去处理占用很小的命令")

    // 用户的选择
    s = Scene(); s.system.pressure = .critical; s.watchdog.exempt([ProcessKey(pid: 2, started: 1)])
    s.run(30) { _ in [s.process("train", 2, 8)] }
    s.run(10) { _ in [] }
    s.run(60) { _ in [s.process("train", 2, 8)] }
    check(s.actions.isEmpty, "会话记录暂时缺失后，用户选择继续运行的进程仍不干预")
    s.gone = [2]; s.run(0) { _ in [] }; s.gone = []
    s.run(30) { _ in [s.process("train", 2, 8)] }
    check(s.actions.count == 1, "进程退出后不再保留该选择")

    // 单个会话的上限
    s = Scene(); s.options.sessionLimitGB = 10; s.options.sessionLimit = .pause
    s.run(600) { t in [s.process("a", 2, 11, paused: !s.actions.isEmpty), s.process("b", 3, 1)] }
    check(s.actions.map(\.process) == ["a"], "暂停后其余进程未超过上限，不再处理")
    s.run(600) { t in [s.process("a", 2, 11, paused: true), s.process("b", 3, min(30, 1 + t / 20), paused: s.actions.count > 1)] }
    check(s.actions.map(\.process) == ["a", "b"], "其余进程又超过上限时继续处理")
}

func testPauseList() {
    let path = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/paused.json"
    let start = Date(timeIntervalSince1970: 5_000_000)
    func item(_ pid: Int32, deadline: TimeInterval? = nil, _ condition: Watchdog.Condition = .always) -> PauseList.Item {
        .init(date: start, keys: [ProcessKey(pid: pid, started: 1)], session: "会话", process: "p\(pid)", memory: 1, reason: "r", automatic: true, deadline: deadline, condition: condition, remindedAt: start)
    }
    var stopped: Set<Int32> = [1, 2, 3, 4, 5, 6], alive = stopped
    let isPaused: (ProcessKey) -> Bool = { stopped.contains($0.pid) }
    var list = PauseList(path: path)
    func step(_ uptime: TimeInterval, tight: Bool = false, critical: Bool = false, calm: Bool = false, after: TimeInterval = 0, may: Bool = true) -> [String] {
        list.step(uptime: uptime, tight: tight, critical: critical, calm: calm, now: start + after, isPaused: isPaused, exists: { alive.contains($0.pid) }, mayTerminate: { _ in may }).map {
            switch $0 {
            case .terminate(let i): return "结束 \(i.process)"
            case .keep(let i): return "保持 \(i.process)"
            case .resume(let i): return "恢复 \(i.process)"
            case .remind(let i): return "提醒 \(i.process)"
            case .release(let keys): return "放行 \(keys.map(\.pid))"
            case .slipped(let i): return "未能暂停 \(i.process)"
            }
        }
    }
    func key(_ pid: Int32) -> ProcessKey { ProcessKey(pid: pid, started: 1) }
    list.add(item(1, deadline: 10, .critical)); list.add(item(2, deadline: 10, .tight)); list.add(item(3))
    check(list.remaining(uptime: 4) == 6 && step(9, critical: true).isEmpty, "等待期间不结束")
    check(step(10, tight: true) == ["保持 p1", "结束 p2"], "期满时重新核对：不再告急的不结束")
    list.remove([key(2)])
    check(step(11).isEmpty && step(80, calm: true) == ["恢复 p1"], "内存恢复正常后自动继续运行")
    list.remove([key(1)])
    check(step(90, after: 3600) == ["提醒 p3"] && step(91, after: 3700).isEmpty, "仍处于暂停状态的，每小时提醒一次")
    list.add(item(3, deadline: 100, .critical))
    check(step(100) == ["保持 p3"] && step(200, calm: true).isEmpty, "先前已暂停的进程，取消结束后仍保持暂停")
    list.add(item(1, deadline: 10))
    check(step(10, may: false) == ["保持 p1"], "期满时设置已更改、用户已选择继续运行或已开始监听端口的，不结束")
    list.add(item(1, deadline: 20)); stopped.remove(1)
    check(step(15).isEmpty && step(20) == ["结束 p1"], "等待期间又运行起来的进程，期满仍予结束")
    list.remove([key(1)]); list.add(item(1))
    check(step(21, after: 5) == ["未能暂停 p1"] && list.items.map(\.process) == ["p3"], "刚暂停就又运行起来的，说明暂停无效")

    // 一并停下的 shell
    var one = item(5), two = item(6)
    one.holders = [key(5): [key(50), key(51)]]; two.holders = [key(6): [key(50)]]
    list.add(one); list.add(two)
    check(list.remove([key(5)]).map(\.pid) == [51], "仍有其他暂停的进程需要时，shell 暂不恢复")
    alive.remove(6)
    check(step(30) == ["放行 [50]"], "暂停的进程自行退出后，恢复等待它的 shell")

    // 同一项中的各进程分属不同命令，各自的 shell 随各自的进程恢复
    stopped.formUnion([7, 8]); alive.formUnion([7, 8])
    var pair = item(7); pair.keys = [key(7), key(8)]; pair.holders = [key(7): [key(70)], key(8): [key(80)]]
    list.add(pair)
    check(list.remove([key(7)]).map(\.pid) == [70] && list.remove([key(8)]).map(\.pid) == [80], "只恢复其中一个进程时，等待它的 shell 随之恢复")
    // 同一进程先后暂停两次
    list.add(pair); list.add({ var again = item(7, deadline: 1000); again.holders = [key(7): [key(70)]]; return again }())
    check(list.remove([key(7)]).map(\.pid) == [70] && list.remove([key(8)]).map(\.pid) == [80], "同一进程先后两次暂停后，等待它的 shell 仍会恢复")
    var shell = item(9); shell.automatic = false; stopped.formUnion([9, 10]); alive.formUnion([9, 10])
    var inner = item(10); inner.holders = [key(10): [key(9)]]
    list.add(shell); list.add(inner)
    check(list.remove([key(10)]).isEmpty && list.remove([key(9)]).isEmpty, "用户手动暂停的 shell 不随其中的进程恢复")

    // 两次取消结束，之后仍自动继续运行
    list.add(item(1, deadline: 10, .critical)); stopped.insert(1); alive.insert(1)
    _ = step(10); list.add(item(1, deadline: 40, .critical)); _ = step(40)
    check(step(400, calm: true).contains("恢复 p1"), "先后两次取消结束的进程，内存恢复正常后仍自动继续运行")
    list.remove([key(1)])
    list.add(item(4, deadline: 200))
    var again = PauseList(path: path)
    check(again.items.map(\.process) == ["p3", "p4"], "保存到磁盘")
    let decisions = again.recover(now: start, isPaused: isPaused)
    check(decisions.count == 2 && decisions.contains { if case .resume(let i) = $0 { return i.process == "p4" } else { return false } } && decisions.contains { if case .remind(let i) = $0 { return i.process == "p3" } else { return false } },
          "重新启动后：等待结束的恢复运行，其余重新提醒")
    var saved = try! JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: path))) as! [Any]
    saved.insert(["id": "坏的一项"], at: 0)
    try! JSONSerialization.data(withJSONObject: saved).write(to: URL(fileURLWithPath: path))
    check(PauseList(path: path).items.count == 2, "一项无法识别时，其余的照常读取")
    let old = "[{\"keys\":[{\"pid\":3,\"started\":1}],\"holders\":[{\"pid\":30,\"started\":1}],\"process\":\"旧\",\"date\":0}]"
    try! old.write(toFile: path, atomically: true, encoding: .utf8)
    var previous = PauseList(path: path)
    check(previous.items.first?.process == "旧" && previous.remove([key(3)]).map(\.pid) == [30], "较早版本保存的内容仍可处理")
    again.remove([key(3), key(4)])
    check(!FileManager.default.fileExists(atPath: path), "没有暂停的进程时不留文件")
    var manual = item(3); manual.automatic = false
    again.add(manual)
    check(again.held == [key(3)], "手动暂停的进程不由看护逻辑处理")
    again.remove([key(3)])
}
