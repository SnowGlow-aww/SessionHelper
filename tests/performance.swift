import AppKit
@testable import SessionHelper

func testPerformance() {
    // 一个持续占用 CPU 的下级进程，与一个不断产生短命进程的下级进程。
    let sampler = ProcessSampler()
    let root = ProcessSampler.Root(pid: getpid(), session: "test-session")
    _ = sampler.sample([root])
    let busy = child("while true; do :; done")
    usleep(300_000)
    _ = sampler.sample([root])
    usleep(1_000_000)
    let one = sampler.sample([root])[root.pid]
    let load = one?.processes.first { $0.pid == busy.processIdentifier }
    // 机器繁忙时分不到一整个核心，因此只要求量级正确。
    check((load?.cpu ?? 0) > 15 && (load?.cpu ?? 0) < 115, "持续占用一个核心的进程，上限约为 100%：\(Int(load?.cpu ?? 0))%")
    check((one?.memory ?? 0) > (load?.memory ?? 0) && (load?.memory ?? 0) > 0, "内存为整组合计")
    busy.terminate(); busy.waitUntilExit()

    let storm = child("while true; do /bin/zsh -c 'i=0; while ((i++ < 20000)); do :; done'; done")
    usleep(300_000)
    _ = sampler.sample([root])
    usleep(1_000_000)
    let group = sampler.sample([root])[root.pid]
    check((group?.cpu ?? 0) > 15, "两次采样之间已结束的进程也计入整组：\(Int(group?.cpu ?? 0))%")
    storm.terminate(); storm.waitUntilExit()

    // 父进程先退出、改由系统接管的进程：依据环境变量归属；此前见过的沿用原归属。
    func detach(_ command: String, _ marks: [String: String] = ["CLAUDE_CODE_CHILD_SESSION": "1"], session: String = "test-session") -> Int32 {
        let shell = Process()
        shell.executableURL = URL(fileURLWithPath: "/bin/zsh")
        shell.arguments = ["-c", command + " >/dev/null & echo $!; sleep 0.4"]
        shell.environment = ["CLAUDE_CODE_SESSION_ID": session, "PATH": "/bin:/usr/bin"].merging(marks) { $1 }
        let output = Pipe()
        shell.standardOutput = output
        try! shell.run()
        let line = String(decoding: output.fileHandleForReading.availableData, as: UTF8.self)
        _ = seen?()
        shell.waitUntilExit()
        usleep(100_000)
        return Int32(line.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 0
    }
    var seen: (() -> Void)?
    let own = detach("'\(CommandLine.arguments[0])' --sleep")
    let first = ProcessSampler().sample([root])[root.pid]?.processes.first { $0.pid == own }
    check(first?.orphaned == true && first?.isCommand == true, "脱离父进程的进程依据环境变量归属原会话，并视为命令")
    seen = { _ = sampler.sample([root]) }
    let system = detach("sleep 20")
    check(sampler.sample([root])[root.pid]?.processes.contains { $0.pid == system } == true, "环境变量不可读取的，沿用此前的归属")
    let server = detach("'\(CommandLine.arguments[0])' --listen")
    let ports = ProcessSampler().sample([root])[root.pid]?.processes
    check(ports?.first { $0.pid == server }?.listening == true && ports?.first { $0.pid == own }?.listening == false, "识别正在监听端口的进程")
    kill(server, SIGTERM)

    seen = nil
    // 处理器空转：命令已经结束而仍占用处理器的，只处理没有写入文件的一个。时间按 60 倍推进
    let written = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())-written"
    let stuck = detach("'\(CommandLine.arguments[0])' --spin"), working = detach("'\(CommandLine.arguments[0])' --spin '\(written)'")
    let alone = ProcessSampler(), watchdog = Watchdog(), started = Date()
    var options = AppSettings.Watch(), found: [Watchdog.Action] = [], notices: [Watchdog.Notice] = [], both = false
    (options.cpu, options.cpuPercent) = (.terminate, 10)
    while Date().timeIntervalSince(started) < 9, found.isEmpty {
        let processes = alone.sample([root])[root.pid]?.processes ?? [], busy = processes.filter { [stuck, working].contains($0.pid) && $0.cpu > 10 && $0.orphaned && $0.isCommand }
        both = both || Set(busy.map(\.pid)) == [stuck, working]
        let result = watchdog.evaluate([.init(root: root.pid, session: "会话", processes: processes)], system: .current(), options: options, now: Date(timeIntervalSince1970: 3_000_000 + Date().timeIntervalSince(started) * 60))
        (found, notices) = (found + result.actions.filter { $0.cause == .cpu }, notices + result.notices.filter { $0.finding.kind == "spinning" })
        usleep(150_000)
    }
    check(both && notices.count == 1 && found.map { $0.targets.map(\.pid) } == [[stuck]], "真实的空转进程：提醒并处理；同样占用处理器而在写入文件的不算 \(found.map { $0.targets.map(\.pid) })")
    kill(stuck, SIGKILL); kill(working, SIGKILL)
    try? FileManager.default.removeItem(atPath: written)

    // 哪些可以干预
    let helper = detach("'\(CommandLine.arguments[0])' --sleep", [:])
    let other = ProcessSampler().sample([root])[root.pid]?.processes.first { $0.pid == helper }
    check(other != nil && other?.isCommand == false, "没有命令标记的（例如 MCP 服务留下的进程）归入会话，但不视为命令")
    let left = detach("'\(CommandLine.arguments[0])' --sleep", session: "closed-session")
    check(ProcessSampler().sample([root])[ProcessSampler.ended]?.processes.contains { $0.pid == left && $0.isCommand } == true, "会话已关闭的，归入单独的一组")
    let codex = ProcessSampler.Root(pid: getpid(), session: "test-session", hasCommands: false)
    let shell = child("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true; sleep 5; true")
    usleep(200_000)
    let one1 = ProcessSampler().sample([root])[root.pid]?.processes.filter { $0.parent == shell.processIdentifier || $0.pid == shell.processIdentifier }
    let two1 = ProcessSampler().sample([codex])[root.pid]?.processes.filter { $0.parent == shell.processIdentifier || $0.pid == shell.processIdentifier }
    check(one1?.count == 2 && one1?.allSatisfy(\.isCommand) == true && two1?.count == 2 && two1?.contains(where: \.isCommand) == false, "只有能够区分命令的工具才可干预")
    shell.terminate()

    // 命令的外壳退出前没有见过、环境变量又不可读取的，依据进程会话号
    let own2 = ProcessSampler()
    let leader = spawnDetached("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null; sleep 0.6; sleep 21 >/dev/null & true")
    check(leader > 0, "启动独立会话号的命令")
    usleep(300_000)
    _ = own2.sample([root])
    waitpid(leader, nil, 0)
    usleep(100_000)
    let late = own2.sample([root])[root.pid]?.processes.first { $0.orphaned && $0.name == "sleep" && getsid($0.pid) == leader }
    check(late?.isCommand == true, "依据进程会话号识别命令留下的进程")
    if let late { kill(late.pid, SIGTERM) }

    // 用 open 打开的应用：继承了环境变量，但不属于会话
    let app = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/Opened.app", fm = FileManager.default
    try! fm.createDirectory(atPath: app + "/Contents/MacOS", withIntermediateDirectories: true)
    try! fm.copyItem(atPath: CommandLine.arguments[0], toPath: app + "/Contents/MacOS/Opened")
    let info: NSDictionary = ["CFBundleExecutable": "Opened", "CFBundleIdentifier": "com.amia.sessionhelper.tests.opened", "CFBundlePackageType": "APPL", "LSBackgroundOnly": true]
    info.write(toFile: app + "/Contents/Info.plist", atomically: true)
    func launch(_ app: String, _ arguments: [String]) {
        let opener = Process()
        opener.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        opener.arguments = ["-g", "-n", app, "--args"] + arguments
        opener.environment = ["CLAUDE_CODE_SESSION_ID": "test-session", "CLAUDE_CODE_CHILD_SESSION": "1", "PATH": "/bin:/usr/bin", "HOME": NSHomeDirectory()]
        try! opener.run()
        opener.waitUntilExit()
    }
    launch(app, ["--sleep"])
    usleep(700_000)
    let running = NSRunningApplication.runningApplications(withBundleIdentifier: "com.amia.sessionhelper.tests.opened").map(\.processIdentifier)
    let groups = ProcessSampler().sample([root]).values.flatMap(\.processes).map(\.pid)
    check(!running.isEmpty && running.allSatisfy { !groups.contains($0) }, "用 open 打开的应用不归入会话")
    for pid in running + [helper, left] { kill(pid, SIGTERM) }

    // 会话打开的应用（例如终端）里，由用户启动、又脱离该应用的任务
    let note = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/job"
    launch(app, ["--spawn", note])
    usleep(900_000)
    let job = (try? String(contentsOfFile: note, encoding: .utf8)).flatMap { Int32($0.trimmingCharacters(in: .whitespacesAndNewlines)) } ?? 0
    let strays = ProcessSampler().sample([root]).values.flatMap(\.processes).map(\.pid)
    check(job > 1 && kill(job, 0) == 0 && !strays.contains(job), "用户在所打开的应用中启动的任务，脱离后也不归入会话")
    for pid in NSRunningApplication.runningApplications(withBundleIdentifier: "com.amia.sessionhelper.tests.opened").map(\.processIdentifier) + [job] where pid > 1 { kill(pid, SIGTERM) }

    testNesting()

    // 稍后才开始监听端口的服务；由短命子进程完成工作的脚本
    let later = child("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true; '\(CommandLine.arguments[0])' --listen --late; true")
    let script = child("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true; while true; do /bin/zsh -c 'i=0; while ((i++ < 20000)); do :; done'; done")
    let watcher = ProcessSampler()
    usleep(300_000)
    _ = watcher.sample([root])
    usleep(1_500_000)
    let busy1 = watcher.sample([root])[root.pid]?.processes.first { $0.pid == script.processIdentifier }
    check((busy1?.activity ?? 0) > 10 && (busy1?.cpu ?? 100) < (busy1?.activity ?? 0) / 2, "短命子进程的工作计入父进程的活动：自身 \(Int(busy1?.cpu ?? 0))%，合计 \(Int(busy1?.activity ?? 0))%")
    usleep(4_500_000)
    check(watcher.sample([root])[root.pid]?.processes.contains { $0.parent == later.processIdentifier && $0.listening } == true, "稍后才开始监听端口的服务也能识别")
    for process in [later, script] { process.terminate(); process.waitUntilExit() }
    for p in watcher.sample([root])[root.pid]?.processes ?? [] where p.orphaned { kill(p.pid, SIGTERM) }
    kill(own, SIGTERM)
    kill(system, SIGTERM)
}

/// 在独立的进程会话中以 zsh 执行命令，与 Claude Code 执行命令的方式相同。
@discardableResult
func spawnDetached(_ script: String, _ marks: [String: String]? = nil) -> pid_t {
    var pid: pid_t = 0, attributes: posix_spawnattr_t?
    posix_spawnattr_init(&attributes)
    posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_SETSID))
    var words: [UnsafeMutablePointer<CChar>?] = (["/bin/zsh", "-c", script] as [String]).map { strdup($0) } + [nil]
    var variables: [UnsafeMutablePointer<CChar>?] = (marks ?? [:]).merging(["PATH": "/bin:/usr/bin"]) { a, _ in a }.map { strdup("\($0)=\($1)") } + [nil]
    let status = marks == nil ? posix_spawn(&pid, "/bin/zsh", nil, &attributes, &words, environ) : posix_spawn(&pid, "/bin/zsh", nil, &attributes, &words, &variables)
    return status == 0 ? pid : 0
}

/// 会话之中又有会话，以及各种不易辨认的命令。
private func testNesting() {
    let me = "'\(CommandLine.arguments[0])' --sleep", root = ProcessSampler.Root(pid: getpid(), session: "test-session")
    let marks = ["CLAUDE_CODE_SESSION_ID": "test-session", "CLAUDE_CODE_CHILD_SESSION": "1", "CLAUDE_PID": String(getpid())]
    func processes(_ sampler: ProcessSampler, _ roots: [ProcessSampler.Root] = [.init(pid: getpid(), session: "test-session")], in pid: Int32 = getpid()) -> [ProcessUsage] { sampler.sample(roots)[pid]?.processes ?? [] }

    // 命令中又启动了一个会话
    let outer = child("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true; \(me) & \(me); true")
    usleep(300_000)
    let sampler = ProcessSampler(), before = processes(sampler).filter { $0.parent == outer.processIdentifier }
    if let inner = before.first, before.count == 2 {
        let nested = ProcessSampler.Root(pid: inner.pid, session: "inner-session")
        let now = sampler.sample([root, nested])
        let mine = now[root.pid]?.processes ?? []
        check(mine.contains { $0.pid == outer.processIdentifier && $0.isCommand } && mine.contains { $0.pid == before[1].pid && $0.isCommand } && now[inner.pid]?.processes.map(\.pid) == [inner.pid], "命令中又启动了会话时，该命令仍属于外层会话")
    } else { check(false, "命令中的两个进程") }
    outer.terminate(); before.forEach { kill($0.pid, SIGTERM) }

    // 脱离了命令、又承载着会话的进程
    let marksOnly = ["CLAUDE_CODE_SESSION_ID": "test-session", "CLAUDE_CODE_CHILD_SESSION": "1", "CLAUDE_PID": String(getpid())]
    let note = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/nested"
    let launcher = spawnDetached("nohup '\(CommandLine.arguments[0])' --host '\(note)' >/dev/null 2>&1 & true", marksOnly)
    waitpid(launcher, nil, 0)
    usleep(500_000)
    let innerPID = (try? String(contentsOfFile: note, encoding: .utf8)).flatMap { Int32($0) } ?? 0
    let watching = ProcessSampler(), alone = processes(watching).first { $0.orphaned && getsid($0.pid) == launcher }
    let hosting = watching.sample([root, .init(pid: innerPID, session: "inner-session")])[root.pid]?.processes.first { $0.pid == alone?.pid }
    kill(innerPID, SIGTERM)
    usleep(200_000)
    let after = processes(watching).first { $0.pid == alone?.pid }
    check(alone?.isCommand == true && hosting?.isCommand == false && after?.isCommand == true, "承载着其他会话的后台任务只计入、不干预，该会话结束后恢复")
    if let alone { kill(alone.pid, SIGTERM) }

    // 没有列出的 claude 进程，例如隐藏的会话
    let copy = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/claude"
    try? FileManager.default.copyItem(atPath: CommandLine.arguments[0], toPath: copy)
    let hidden = child("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true; '\(copy)' --sleep; true")
    usleep(300_000)
    let agent = processes(ProcessSampler()).first { $0.parent == hidden.processIdentifier }
    check(agent?.name == "claude" && agent?.isCommand == false, "没有列出的 claude 进程不视为命令")
    hidden.terminate(); if let agent { kill(agent.pid, SIGTERM) }

    // 以 exec 换成其他程序的命令；没有环境快照的会话
    let replaced = spawnDetached("exec \(me)", marks), bare = spawnDetached("true __CLAUDE_CC_RETURN_TO; \(me); true", [:]), helper = spawnDetached("exec \(me)", ["CLAUDE_CODE_SESSION_ID": "test-session"])
    usleep(300_000)
    let direct = processes(ProcessSampler())
    check([replaced, bare].allSatisfy { pid in direct.contains { $0.pid == pid && $0.isCommand } } && direct.contains { $0.pid == helper && !$0.isCommand }, "识别以 exec 替换的命令与没有环境快照的命令，不误认 claude 自身使用的工具")

    // 后台任务的最上层为系统程序，其环境变量不可读取
    let shell = spawnDetached("nohup /bin/bash -c \"\(me); true\" >/dev/null 2>&1 & true", marks)
    waitpid(shell, nil, 0)
    usleep(300_000)
    let background = ProcessSampler()
    _ = processes(background)
    let top = processes(background).first { $0.name == "bash" && getsid($0.pid) == shell }
    check(top?.isCommand == true && top?.orphaned == true, "由系统程序带起的后台任务，凭其下级识别")

    // 会话记录暂时缺失、会话标识更换
    let steady = ProcessSampler()
    _ = processes(steady)
    _ = steady.sample([])
    kill(shell, 0)
    check(processes(steady).contains { $0.pid == replaced && $0.isCommand } && processes(steady).contains { $0.pid == top?.pid && $0.isCommand }, "会话记录暂时缺失后，仍认得其命令")
    let renamed = [ProcessSampler.Root(pid: getpid(), session: "another-id")]
    check(processes(steady, renamed).contains { $0.pid == top?.pid && $0.isCommand } && processes(ProcessSampler(), renamed).contains { $0.isCommand && $0.parent == top?.pid }, "会话标识更换后，此前的命令仍归该会话")
    for pid in [replaced, bare, helper] + processes(steady).filter({ $0.isCommand }).map(\.pid) where pid != getpid() { kill(pid, SIGTERM) }
    for pid in [replaced, bare, helper] { waitpid(pid, nil, 0) }
}
