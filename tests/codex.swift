import Foundation
@testable import SessionHelper

/// 在临时目录中搭出 Codex 的记录，由子进程持有相应文件，核对扫描结果。
func testCodex() {
    let home = root + "/codex", day = home + "/sessions/2026/12/22"
    let source = CodexSource(processes: heldProcesses)
    func scan(_ now: Date = Date()) -> [SessionInfo] { source.sessions(now: now) }
    func find(_ id: String, _ now: Date = Date()) -> SessionInfo? { scan(now).first { $0.id == id } }
    func thread(_ n: Int) -> String { String(format: "019f0000-0000-7000-8000-%012d", n) }
    func path(_ n: Int) -> String { "\(day)/rollout-2026-12-22T10-00-00-\(thread(n)).jsonl" }

    // 记录中各字段的次序与实际一致：类型总在最前。
    let stamps = ISO8601DateFormatter()
    stamps.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    func line(_ type: String, _ payload: String, _ offset: Double = 0) -> String {
        "{\"timestamp\":\"\(stamps.string(from: Date().addingTimeInterval(offset)))\",\"ordinal\":1,\"type\":\"\(type)\",\"payload\":{\(payload)}}\n"
    }
    func meta(_ n: Int, source: String = "\"cli\"", extra: String = "") -> String {
        line("session_meta", "\"id\":\"\(thread(n))\",\"timestamp\":\"2026-12-22T02:00:00.000Z\",\"cwd\":\"/demo/project\(n)\",\"originator\":\"codex_cli_rs\",\"source\":\(source)\(extra)")
    }
    func context(_ model: String, _ effort: String, policy: String = "on-request", reviewer: String = "user") -> String {
        line("turn_context", "\"turn_id\":\"t\",\"approval_policy\":\"\(policy)\",\"approvals_reviewer\":\"\(reviewer)\",\"model\":\"\(model)\",\"effort\":\"\(effort)\"")
    }
    func event(_ type: String, _ rest: String = "", _ offset: Double = 0) -> String { line("event_msg", "\"type\":\"\(type)\"\(rest)", offset) }
    func begin(_ turn: String, _ offset: Double = 0) -> String { event("task_started", ",\"turn_id\":\"\(turn)\"", offset) }
    func finish(_ turn: String, _ type: String = "task_complete") -> String { event(type, ",\"turn_id\":\"\(turn)\"") }
    func call(_ id: String, _ name: String, _ arguments: String = "{}", _ offset: Double = 0) -> String {
        line("response_item", "\"type\":\"function_call\",\"name\":\"\(name)\",\"arguments\":\"\(arguments.replacingOccurrences(of: "\"", with: "\\\""))\",\"call_id\":\"\(id)\"", offset)
    }
    func output(_ id: String, _ text: String = "ok") -> String { line("response_item", "\"type\":\"function_call_output\",\"call_id\":\"\(id)\",\"output\":\"\(text)\"") }

    /// 先由子进程打开只有首行的记录，再写入其余内容，使一轮的开始晚于进程启动。
    func open(_ files: [(path: String, meta: String, rest: String)], command: String? = nil) -> Process {
        for file in files { write(file.path, file.meta) }
        let process = hold(files.map(\.path), command: command)
        for file in files { append(file.path, file.rest) }
        return process
    }

    // 会话
    var holder = open([(path(1), meta(1), begin("a") + context("gpt-5-codex", "high") + event("token_count"))])
    check(find(thread(1))?.state == .busy, "Codex：进行中的一轮")
    check(find(thread(1))?.use == ModelUse(model: "gpt-5-codex", effort: "high"), "Codex：模型与 effort")
    check(find(thread(1))?.name == "project1", "Codex：没有名称时取文件夹名")
    append(path(1), finish("a"))
    check(find(thread(1))?.state == .idle, "Codex：一轮结束后为空闲")
    append(path(1), begin("b") + finish("b", "turn_aborted"))
    check(find(thread(1))?.state == .idle, "Codex：中断的一轮")
    append(path(1), begin("c") + finish("b", "turn_aborted"))
    check(find(thread(1))?.state == .busy, "Codex：上一轮迟到的结束记录不影响新的一轮")
    append(path(1), event("thread_settings_applied", ",\"thread_id\":\"\(thread(1))\",\"thread_settings\":{\"model\":\"gpt-6-astra\",\"reasoning_effort\":\"low\"}"))
    check(find(thread(1))?.use == ModelUse(model: "gpt-6-astra", effort: "low"), "Codex：更改设置后更新")
    append(path(1), event("thread_settings_applied", ",\"thread_id\":\"\(thread(9))\",\"thread_settings\":{\"model\":\"gpt-5\"}"))
    check(find(thread(1))?.use.model == "gpt-6-astra", "Codex：忽略复制自其他会话的设置")
    check(CodexSource(folder: home, processes: heldProcesses).sessions(now: Date()).count == 1 && CodexSource(folder: root + "/gemini", processes: heldProcesses).sessions(now: Date()).isEmpty, "Codex：指定数据文件夹时只采用其中的会话")
    let partial = finish("c")
    append(path(1), String(partial.dropLast(10)))
    check(find(thread(1))?.state == .busy, "Codex：未写完的一行暂不处理")
    append(path(1), String(partial.suffix(10)))
    check(find(thread(1))?.state == .idle, "Codex：该行写完后生效")

    // 名称
    write(home + "/session_index.jsonl", "{\"id\":\"\(thread(1))\",\"thread_name\":\"旧名\"}\n{\"id\":\"\(thread(1))\",\"thread_name\":\"新名\"}\n")
    check(find(thread(1))?.name == "新名", "Codex：名称索引以最后一条为准")
    let state = home + "/state_5.sqlite"
    database(state, "CREATE TABLE threads (id TEXT PRIMARY KEY, title TEXT, model TEXT, reasoning_effort TEXT, name TEXT); INSERT INTO threads VALUES ('\(thread(1))', '首条消息', 'gpt-5', 'medium', '数据库中的名称'), ('\(thread(2))', '只有标题', 'gpt-5.6-sol', 'xhigh', NULL)")
    check(find(thread(1), Date().addingTimeInterval(60))?.name == "数据库中的名称", "Codex：名称取自状态数据库")
    release(holder)
    check(scan().isEmpty, "Codex：进程退出后会话不再显示")

    // 异常退出后再次打开
    write(path(2), meta(2) + begin("a", -3600) + call("x", "exec_command", "{\"sandbox_permissions\":\"require_escalated\"}", -3600))
    date(path(2), created: -7200, modified: -3600)
    holder = hold([path(2)])
    check(find(thread(2))?.state == .idle, "Codex：上个进程遗留的一轮不算运行中")
    check(find(thread(2))?.use == ModelUse(model: "gpt-5.6-sol", effort: "xhigh") && find(thread(2))?.name == "只有标题", "Codex：记录中没有时取自状态数据库")
    release(holder)

    // 等待批准
    holder = open([(path(3), meta(3), begin("a") + context("gpt-5-codex", "high") + call("x", "exec_command", "{\"sandbox_permissions\":\"require_escalated\"}"))])
    let soon = Date().addingTimeInterval(10)
    check(find(thread(3))?.state == .busy, "Codex：刚发出的调用不视为等待")
    check(find(thread(3), soon)?.state == .waiting && find(thread(3), soon)?.waitingReason == "请求授权", "Codex：等待批准")
    append(path(3), output("x"))
    check(find(thread(3), soon)?.state == .busy, "Codex：批准后恢复运行")
    append(path(3), call("y", "exec_command", "{\"cmd\":\"make\"}"))
    check(find(thread(3), soon)?.state == .busy, "Codex：无需批准的命令不算等待")
    append(path(3), output("y") + call("q", "request_user_input"))
    check(find(thread(3))?.state == .waiting && find(thread(3))?.waitingReason == "有提问等待回答", "Codex：向用户提问")
    append(path(3), output("q") + line("response_item", "\"type\":\"custom_tool_call\",\"call_id\":\"s\",\"name\":\"exec\",\"input\":\"await run({sandbox_permissions: 'require_escalated'})\"")
        + line("response_item", "\"type\":\"custom_tool_call_output\",\"call_id\":\"s\",\"output\":\"Script running with cell ID 7\"") + call("w", "wait", "{\"cell_id\":\"7\"}"))
    check(find(thread(3), soon)?.state == .waiting, "Codex：脚本挂起后仍能识别等待批准")
    append(path(3), context("gpt-5-codex", "high", reviewer: "auto_review"))
    check(find(thread(3), soon)?.state == .busy, "Codex：自动审批时不算等待")
    release(holder)

    // 早期版本：没有开始与结束事件
    write(path(4), line("session_meta", "\"id\":\"\(thread(4))\",\"timestamp\":\"2025-10-01T02:00:00.000Z\",\"cwd\":\"/demo/old\",\"originator\":\"codex_cli_rs\",\"instructions\":null,\"source\":\"cli\"")
        + line("response_item", "\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"<environment_context>\"}]"))
    holder = hold([path(4)])
    check(find(thread(4))?.state == .idle, "Codex 早期版本：尚未提问")
    append(path(4), line("event_msg", "\"type\":\"user_message\",\"message\":\"早期的提问\\n第二行\"") + line("turn_context", "\"cwd\":\"/demo\",\"approval_policy\":\"on-request\",\"model\":\"gpt-5-codex\",\"effort\":\"medium\",\"summary\":\"auto\""))
    check(find(thread(4))?.state == .busy && find(thread(4))?.use == ModelUse(model: "gpt-5-codex", effort: "medium"), "Codex 早期版本：提问后运行中")
    check(find(thread(4))?.name == "早期的提问", "Codex 早期版本：名称取自首条消息")
    let says = line("event_msg", "\"type\":\"agent_message\",\"message\":\"好\"") + line("response_item", "\"type\":\"message\",\"role\":\"assistant\",\"content\":[]")
    append(path(4), says + event("token_count"))
    check(find(thread(4))?.state == .idle, "Codex 早期版本：回复后空闲")
    append(path(4), event("user_message", ",\"message\":\"再问\"") + says + call("z", "shell", "{\"command\":[\"ls\"],\"with_escalated_permissions\":true}"))
    check(find(thread(4))?.state == .busy, "Codex 早期版本：说明之后又有调用，仍在运行")
    check(find(thread(4), soon)?.state == .waiting, "Codex 早期版本：等待批准")
    append(path(4), event("exec_approval_request", ",\"call_id\":\"z\""))
    check(find(thread(4))?.state == .waiting, "Codex 早期版本：记录中的审批请求")
    append(path(4), output("z") + event("turn_aborted", ",\"reason\":\"interrupted\""))
    check(find(thread(4))?.state == .idle, "Codex 早期版本：中断")
    release(holder)

    // 子代理：由服务进程承载，两种格式的上级记录方式
    let spawn = "{\"subagent\":{\"thread_spawn\":{\"parent_thread_id\":\"\(thread(5))\",\"depth\":1,\"agent_nickname\":\"Euclid\",\"agent_role\":\"explorer\"}}}"
    let nested = "{\"subagent\":{\"thread_spawn\":{\"parent_thread_id\":\"\(thread(6))\",\"depth\":2}}}"
    let location = ",\"parent_thread_id\":\"\(thread(6))\",\"agent_nickname\":\"Hypatia\",\"agent_path\":\"/root/survey/check_links\""
    let guardian = meta(8, source: "{\"subagent\":{\"other\":\"guardian\"}}", extra: ",\"parent_thread_id\":\"\(thread(5))\"")
    holder = open([(path(5), meta(5), begin("a") + context("gpt-6-astra", "xhigh") + finish("a")),
                   (path(6), meta(6, source: spawn), begin("a") + context("gpt-5.6-sol", "low")),
                   (path(7), meta(7, source: nested, extra: location), begin("a") + context("gpt-5.6-sol", "medium")),
                   (path(8), guardian, begin("a") + context("codex-auto-review", "low") + finish("a"))])
    let main = find(thread(5))
    check(scan().count == 1 && main?.state == .background, "Codex：子代理归入上级，上级为后台运行")
    check(main?.agents.map(\.id) == [thread(6), thread(7)] && main?.agents.map(\.depth) == [0, 1], "Codex：只列出运行中的子代理，逐级嵌套")
    check(main?.agents.map(\.title) == ["Euclid", "check_links"] && main?.agents.first?.type == "explorer", "Codex：子代理的名称与类型")
    check(main?.agents.map(\.use) == [ModelUse(model: "gpt-5.6-sol", effort: "low"), ModelUse(model: "gpt-5.6-sol", effort: "medium")], "Codex：子代理各自的模型与 effort")
    append(path(6), finish("a"))
    check(find(thread(5))?.agents.map(\.id) == [thread(6), thread(7)], "Codex：等待下级的子代理继续保留")
    append(path(7), call("x", "request_user_input"))
    check(find(thread(5))?.state == .waiting, "Codex：子代理等待处理时上级也算等待")
    append(path(7), finish("a"))
    check(find(thread(5))?.agents.isEmpty == true && find(thread(5))?.state == .idle, "Codex：子代理全部结束")
    release(holder)

    // 只持有写入锁
    let locks = home + "/thread-writer-locks"
    write("\(locks)/\(thread(1)).lock", "")
    write("\(locks)/\(thread(50)).lock", "")
    write("\(locks)/.coordination.lock", "")
    let created = String(format: "%012llx", UInt64(Date().timeIntervalSince1970 * 1000))
    let fresh = "\(created.prefix(8))-\(created.suffix(4))-7000-8000-000000000001"
    let folder = DateFormatter()
    folder.locale = Locale(identifier: "en_US_POSIX")
    folder.dateFormat = "yyyy/MM/dd"
    let recent = "\(home)/sessions/\(folder.string(from: Date()))/rollout-2026-12-22T10-00-00-\(fresh).jsonl"
    write(recent, meta(1))
    write("\(locks)/\(fresh).lock", "")
    holder = hold(["\(locks)/\(fresh).lock", "\(locks)/\(thread(50)).lock", "\(locks)/.coordination.lock"])
    append(recent, begin("a") + context("gpt-5", "high"))
    check(find(fresh)?.state == .busy, "Codex：由写入锁找到对应的记录")
    check(find(thread(50))?.state == .idle && scan().count == 2, "Codex：尚无记录的新会话为空闲")
    release(holder)

    // 命令是否已经启动、是否仍在后台执行，由子进程得出
    check(CodexSource.kind(["/bin/zsh", "-lc", "make"]) == .command && CodexSource.kind(["/usr/bin/sandbox-exec", "-p", "x"]) == .command
        && CodexSource.kind(["codex", "exec-server"]) == .helper && CodexSource.kind(["node", "server.js"]) == .other, "Codex：区分命令与其他子进程")
    holder = open([(path(10), meta(10), begin("a", -0.5) + context("gpt-5-codex", "high") + call("x", "exec_command", "{\"sandbox_permissions\":\"require_escalated\"}", -0.5))], command: "sleep 30; true")
    check(find(thread(10), soon)?.state == .busy, "Codex：命令已启动即不再等待批准")
    append(path(10), output("x") + finish("a"))
    check(find(thread(10))?.state == .background && find(thread(10))?.commands == 1, "Codex：回复结束后仍有后台命令")
    release(holder)

    // 只读打开与损坏的记录
    write(path(11), "{\"timestamp\":")
    holder = hold([path(11)])
    check(find(thread(11))?.state == .idle, "Codex：不完整的记录不影响扫描")
    release(holder)
    holder = hold([path(5)], mode: "<")
    check(scan().isEmpty, "Codex：只读打开的文件不代表会话打开着")
    release(holder)
}

private var holders: Set<Int32> = []

/// 测试中只考察由 hold 启动的进程，以免受本机正在使用的会话影响。
func heldProcesses() -> [RunningProcess] {
    OpenFiles.processes { _ in true }.filter { holders.contains($0.pid) }
}

/// 启动一个子进程，持续以可写方式打开所给文件；可另外执行一条命令。文件打开后才返回。
func hold(_ paths: [String], mode: String = "+<", command: String? = nil) -> Process {
    let process = Process(), pipe = Pipe()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/perl")
    process.arguments = ["-e", """
        my ($mode, $command, @paths) = @ARGV; my @open;
        for (@paths) { open(my $file, $mode, $_) or die; push @open, $file }
        if ($command ne '') { my $child = fork(); if (!$child) { exec('/bin/zsh', '-c', $command) } }
        $| = 1; print 'x'; sleep 120;
        """, mode, command ?? ""] + paths
    process.standardOutput = pipe
    try! process.run()
    holders.insert(process.processIdentifier)
    _ = pipe.fileHandleForReading.readData(ofLength: 1)
    if command != nil { usleep(100_000) }
    return process
}

func release(_ process: Process) {
    Processes.children(of: process.processIdentifier).forEach { kill($0, SIGKILL) }
    kill(process.processIdentifier, SIGKILL)
    process.waitUntilExit()
}

/// 以系统自带的 sqlite3 建立或修改数据库。
func database(_ path: String, _ sql: String) {
    try! fm.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
    process.arguments = [path, sql]
    process.standardOutput = FileHandle.nullDevice
    try! process.run()
    process.waitUntilExit()
}
