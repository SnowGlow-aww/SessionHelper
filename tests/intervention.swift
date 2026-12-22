import Foundation
@testable import SessionHelper

/// 供测试使用的泄漏进程：每 0.1 秒多占 32 MB，至 2.5 GB 为止；stubborn 为真时忽略退出请求。
func leakForever(stubborn: Bool) -> Never {
    if stubborn { signal(SIGTERM, SIG_IGN) }
    var blocks: [UnsafeMutableRawPointer] = []
    let size = 32 << 20
    while true {
        if blocks.count < 80 {
            let block = UnsafeMutableRawPointer.allocate(byteCount: size, alignment: 16384)
            arc4random_buf(block, size)
            blocks.append(block)
        }
        usleep(100_000)
    }
}

/// 以真实进程走完整条路径：增长、暂停、恢复、告急、结束。系统内存状况由测试给出，时间按 60 倍推进。
func testIntervention() {
    let shell = child("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true; '\(CommandLine.arguments[0])' --leak; true")
    defer { shell.terminate() }
    let sampler = ProcessSampler(), watchdog = Watchdog()
    let root = ProcessSampler.Root(pid: getpid(), session: "test-session")
    var system = SystemLoad(memory: 36 << 30, cores: 14, freePercent: 60, pressure: .normal)
    var options = watch(.full)
    options.criticalMinimumMB = 512
    let start = Date()
    var virtual = Date(timeIntervalSince1970: 3_000_000)
    var last = start

    func step() -> (leak: ProcessUsage?, result: Watchdog.Result) {
        usleep(150_000)
        virtual += Date().timeIntervalSince(last) * 60
        last = Date()
        let group = sampler.sample([root])[root.pid] ?? GroupUsage()
        let result = watchdog.evaluate([.init(root: root.pid, session: "会话", processes: group.processes)], system: system, options: options, now: virtual)
        return (group.processes.first { $0.isCommand && $0.name.hasPrefix("tests") }, result)
    }

    var noticed = false, paused: ProcessUsage?
    while Date().timeIntervalSince(start) < 9, paused == nil {
        let (leak, result) = step()
        noticed = noticed || result.notices.contains { if case .leak = $0.finding { return true } else { return false } }
        if noticed { system.pressure = .warning }
        if let action = result.actions.first {
            check(action.operation == .pause, "内存吃紧时先暂停")
            check(ProcessControl.perform(.pause, action.targets) == action.targets, "暂停生效")
            paused = leak
        }
    }
    check(noticed && paused != nil, "真实的泄漏进程：先提醒，后暂停")
    guard let paused else { return }
    let one = step().leak
    usleep(600_000)
    let two = step().leak
    check(two?.paused == true && one?.memory == two?.memory, "暂停后内存不再增长：\((two?.memory ?? 0) >> 20) MB")
    check(ProcessControl.perform(.terminate, [ProcessKey(pid: paused.pid, started: paused.started + 1)]).isEmpty && ProcessControl.matches(paused.key), "启动时间不符时不操作")

    _ = ProcessControl.perform(.resume, [paused.key])
    usleep(200_000)
    check(step().leak?.paused == false, "恢复后继续运行")
    system.pressure = .critical
    var ended: Watchdog.Action?
    for _ in 0..<4 where ended == nil { ended = step().result.actions.first { $0.operation == .terminate } }
    check(ended?.targets.contains(paused.key) == true, "告急时选中该进程")
    _ = ProcessControl.perform(.terminate, ended?.targets ?? [])
    usleep(400_000)
    check(!ProcessControl.matches(paused.key), "进程已结束")

    // zsh 的子 shell 会使停住的子进程立即继续运行，因此须一并停下
    for script in ["(cd /tmp; '\(CommandLine.arguments[0])' --sleep; true); true", "for i in 1; do '\(CommandLine.arguments[0])' --sleep; true; done | cat; true", "x=$('\(CommandLine.arguments[0])' --sleep; true); true", "bash -ic \"'\(CommandLine.arguments[0])' --sleep; true\" 2>/dev/null; true"] {
        let command = child("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true; " + script)
        usleep(400_000)
        guard let tool = sampler.sample([root])[root.pid]?.processes.first(where: { $0.isCommand && $0.name.hasPrefix("tests") }) else { check(false, "找到子 shell 中的进程"); continue }
        let (stopped, holders) = ProcessControl.pause([tool.key])
        usleep(500_000)
        let shells = Array(holders.values.joined())
        check(stopped == [tool.key] && !shells.isEmpty && ProcessControl.isPaused(tool.key), "子 shell 中的进程能够停住（一并停下 \(shells.count) 个 shell）")
        _ = ProcessControl.perform(.resume, stopped)
        _ = ProcessControl.perform(.resume, shells)
        usleep(200_000)
        check(!ProcessControl.isPaused(tool.key) && shells.allSatisfy { !ProcessControl.isPaused($0) } && ProcessControl.matches(tool.key), "恢复后全部继续运行")
        _ = ProcessControl.perform(.terminate, [tool.key])
        let deadline = Date().addingTimeInterval(3)
        while command.isRunning, Date() < deadline { usleep(50_000) }
        check(!command.isRunning, "进程结束后，外层命令照常执行完毕")
        if command.isRunning { command.terminate() }
    }

    // 进程恰好在暂停时退出，等待它的 shell 不能一直停着
    let churn = child("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true; for i in {1..100000}; do /usr/bin/true; done")
    usleep(200_000)
    var frozen = false
    for _ in 0..<300 {
        for pid in Processes.children(of: churn.processIdentifier) {
            guard let started = Processes.startTime(of: pid) else { continue }
            let key = ProcessKey(pid: pid, started: UInt64((started.timeIntervalSince1970 * 1_000_000).rounded()))
            let result = ProcessControl.pause([key])
            _ = ProcessControl.perform(.resume, result.paused)
            _ = ProcessControl.perform(.resume, Array(result.holders.values.joined()))
            if result.paused.isEmpty, !result.holders.isEmpty { frozen = true }
        }
    }
    usleep(200_000)
    let shellKey = sampler.sample([root])[root.pid]?.processes.first { $0.pid == churn.processIdentifier }
    check(!frozen && shellKey?.paused == false, "进程在暂停的同时退出，等待它的 shell 照常运行")
    churn.terminate(); churn.waitUntilExit()

    let stubborn = Process()
    stubborn.executableURL = URL(fileURLWithPath: CommandLine.arguments[0])
    stubborn.arguments = ["--leak", "--stubborn"]
    try! stubborn.run()
    usleep(300_000)
    if let key = sampler.sample([root])[root.pid]?.processes.first(where: { $0.pid == stubborn.processIdentifier })?.key {
        _ = ProcessControl.perform(.pause, [key])
        _ = ProcessControl.perform(.terminate, [key])
        usleep(300_000)
        let survived = ProcessControl.matches(key)
        ProcessControl.forceQuit([key])
        stubborn.waitUntilExit()
        check(survived && !ProcessControl.matches(key), "忽略退出请求的进程，最终强制结束")
    } else { check(false, "找到第二个测试进程") }

    let log = InterventionLog(path: NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/log/interventions.jsonl")
    for i in 0..<3 { log.append(Intervention(date: Date(), kind: .pause, session: "s", process: "p\(i)", pids: [1], starts: [2], memory: 3, reason: "r", automatic: true)) }
    check(log.recent(2).map(\.process) == ["p2", "p1"], "干预记录可读回，新的在前")
}
