import Foundation

/// 读取 Codex（命令行、桌面版与编辑器扩展）写在本机的记录，得出当前打开的会话及其子代理的状态。全程只读。
///
/// 数据来源（默认为 ~/.codex，也可由 CODEX_HOME 指定到别处）：
///   sessions/年/月/日/rollout-<时间>-<会话>.jsonl   对话记录；会话打开期间由所属进程以可写方式持有
///   thread-writer-locks/<会话>.lock               新版本另有的写入锁，会话打开期间同样由所属进程持有
///   session_index.jsonl、state_<版本>.sqlite       会话名称与设置
/// 数据文件夹由进程持有的文件得出，因此不依赖环境变量，也支持同时使用多个文件夹。
final class CodexSource: SessionSource {
    private let folder: String?
    private let processes: () -> [RunningProcess]
    private var rollouts: [String: CodexRollout] = [:]
    private var located: [String: String] = [:]
    private var indexes: [String: (stamp: FileStamp, names: [String: String])] = [:]
    private var databases: [String: Database] = [:]
    private var servers: [RunningProcess: Bool] = [:]
    private var desktops: [RunningProcess: Bool] = [:]
    /// 子进程的类别；键含启动时间，进程号重新使用时不会混淆。
    private var childKinds: [String: ChildKind] = [:]

    /// folder 为 nil 时不限位置；否则只采用其中的会话。
    init(folder: String? = nil, processes: @escaping () -> [RunningProcess] = CodexSource.running) {
        self.folder = folder.map(OpenFiles.resolved)
        self.processes = processes
    }

    static func running() -> [RunningProcess] {
        OpenFiles.processes { $0.lowercased().hasPrefix("codex") }
    }

    /// 进程持有的一段会话。
    private struct Thread {
        var id: String
        var home: String
        var process: RunningProcess
        var rollout: CodexRollout?
    }

    func sessions(now: Date) -> [SessionInfo] {
        let running = processes()
        guard !running.isEmpty else {
            (rollouts, located, indexes, databases, servers, desktops, childKinds) = ([:], [:], [:], [:], [:], [:], [:])
            return []
        }
        var threads: [String: Thread] = [:]
        var stateFiles: [Int32: String] = [:]
        for process in running {
            for path in OpenFiles.writable(by: process.pid) { register(path, process, &threads, &stateFiles) }
        }
        if let folder { threads = threads.filter { OpenFiles.contains(folder, $0.value.home) } }
        locate(&threads)
        let sessions = assemble(threads, stateFiles, now: now)

        let paths = Set(threads.values.compactMap { $0.rollout?.path }), homes = Set(threads.values.map(\.home))
        rollouts = rollouts.filter { paths.contains($0.key) }
        located = located.filter { threads[$0.key] != nil }
        indexes = indexes.filter { homes.contains($0.key) }
        databases = databases.filter { homes.contains($0.key) }
        servers = servers.filter { running.contains($0.key) }
        desktops = desktops.filter { running.contains($0.key) }
        return sessions
    }

    // MARK: 打开着的会话

    private func register(_ path: String, _ process: RunningProcess, _ threads: inout [String: Thread], _ stateFiles: inout [Int32: String]) {
        let name = (path as NSString).lastPathComponent
        if name.hasPrefix("rollout-"), name.hasSuffix(".jsonl") {
            guard let id = CodexRollout.thread(in: name), let at = path.range(of: "/sessions/") ?? path.range(of: "/archived_sessions/") else { return }
            threads[id] = Thread(id: id, home: String(path[..<at.lowerBound]), process: process, rollout: rollout(path))
        } else if name.hasSuffix(".lock"), let at = path.range(of: "/thread-writer-locks/") {
            let id = String(name.dropLast(".lock".count))
            guard UUID(uuidString: id) != nil, threads[id] == nil else { return }
            threads[id] = Thread(id: id, home: String(path[..<at.lowerBound]), process: process, rollout: nil)
        } else if Self.stateVersion(name) != nil {
            // 数据库可能不在数据文件夹中，因此按所属进程记录。
            stateFiles[process.pid] = path
        }
    }

    private func rollout(_ path: String) -> CodexRollout {
        let found = rollouts[path] ?? CodexRollout(path)
        rollouts[path] = found
        return found
    }

    /// 只持有写入锁的会话，其记录可能尚未创建，也可能因写入出错而暂时关闭。
    private func locate(_ threads: inout [String: Thread]) {
        for (id, thread) in threads where thread.rollout == nil {
            if let known = located[id], FileStamp(known) != nil {
                threads[id]?.rollout = rollout(known)
            } else if let created = Self.created(id) {
                // 文件夹按本地日期划分；前后各查一天，以免时区不同。
                let formatter = DateFormatter()
                formatter.locale = Locale(identifier: "en_US_POSIX")
                formatter.dateFormat = "yyyy/MM/dd"
                for offset in [0.0, -86400, 86400] {
                    let folder = "\(thread.home)/sessions/\(formatter.string(from: created.addingTimeInterval(offset)))"
                    guard let name = Files.names(in: folder).filter({ CodexRollout.thread(in: $0) == id }).max() else { continue }
                    located[id] = "\(folder)/\(name)"
                    threads[id]?.rollout = rollout("\(folder)/\(name)")
                    break
                }
            }
        }
    }

    /// 会话编号为 UUIDv7，前 48 位是创建时间。
    private static func created(_ id: String) -> Date? {
        let digits = id.replacingOccurrences(of: "-", with: "")
        guard digits.count == 32, digits[digits.index(digits.startIndex, offsetBy: 12)] == "7",
              let milliseconds = UInt64(digits.prefix(12), radix: 16) else { return nil }
        return Date(timeIntervalSince1970: Double(milliseconds) / 1000)
    }

    // MARK: 会话与子代理

    private func assemble(_ threads: [String: Thread], _ stateFiles: [Int32: String], now: Date) -> [SessionInfo] {
        for thread in threads.values { thread.rollout?.update() }
        let records = stored(threads, stateFiles, now: now)
        var children: [String: [String]] = [:]
        for (id, thread) in threads {
            if let parent = thread.rollout?.meta?.parent, parent != id { children[parent, default: []].append(id) }
        }
        let commands = runningCommands(threads)

        func use(_ thread: Thread) -> ModelUse {
            let actual = thread.rollout?.use ?? ModelUse(), record = records[thread.id]
            return ModelUse(model: actual.model ?? record?.use.model, effort: actual.effort ?? record?.use.effort)
        }
        func activity(_ thread: Thread) -> CodexRollout.Activity {
            guard let rollout = thread.rollout else { return .init(state: .idle, since: thread.process.started) }
            return rollout.activity(since: thread.process.started, now: now) { commands.started(by: thread.process.pid, after: $0) }
        }

        var sessions: [SessionInfo] = []
        for (id, thread) in threads {
            let meta = thread.rollout?.meta
            if let parent = meta?.parent, parent != id, threads[parent] != nil { continue }
            let own = activity(thread)
            var state = own.state, waitingFor = own.waitingFor
            // 上级已不在的子代理与内部任务没有自己的界面，只在运行时显示。
            if meta?.isSubagent == true, state == .idle { continue }
            // 尚未发出任何消息的新会话：命令行界面照常显示，服务进程预先建立的则不显示。
            if thread.rollout == nil, isServer(thread.process) { continue }

            var agents: [AgentInfo] = []
            var visited: Set<String> = [id]
            func collect(_ parent: String, depth: Int) {
                let found = (children[parent] ?? []).filter { visited.insert($0).inserted }.compactMap { threads[$0] }
                    .sorted { ($0.rollout?.meta?.created ?? .distantFuture, $0.id) < ($1.rollout?.meta?.created ?? .distantFuture, $1.id) }
                for child in found {
                    let at = agents.count
                    collect(child.id, depth: depth + 1)
                    let current = activity(child)
                    if current.state == .waiting { waitingFor = waitingFor ?? current.waitingFor }
                    // 自身已回复完毕、但仍在等待下级代理的，继续保留。
                    guard current.state != .idle || agents.count > at, let meta = child.rollout?.meta else { continue }
                    agents.insert(AgentInfo(id: child.id, title: meta.agentTitle ?? meta.agentKind.map(CodexRollout.title) ?? L("代理 \(child.id.prefix(8))"), type: meta.agentType,
                                            use: use(child), startedAt: meta.created, lastActivity: child.rollout?.modified,
                                            parentID: depth == 0 ? nil : parent, depth: depth), at: at)
                }
            }
            collect(id, depth: 0)

            let count = commands.count(id)
            if waitingFor != nil { state = .waiting }
            if state == .idle, !agents.isEmpty || count > 0 { state = .background }
            let folder = (meta?.folder ?? OpenFiles.workingDirectory(of: thread.process.pid)).map { ($0 as NSString).lastPathComponent }
            sessions.append(SessionInfo(id: id, tool: .codex, pid: thread.process.pid,
                                        name: name(id, thread, records[id]) ?? folder ?? Recorded.L("未命名会话"),
                                        state: state, stateSince: own.since, use: use(thread),
                                        commands: state == .background ? count : 0, waitingFor: waitingFor,
                                        link: isDesktop(thread.process) ? URL(string: "codex://threads/\(id)") : nil,
                                        workflows: [], agents: agents))
        }
        return sessions
    }

    private func isServer(_ process: RunningProcess) -> Bool {
        if let known = servers[process] { return known }
        let found = (Processes.arguments(of: process.pid) ?? []).dropFirst().contains { $0.hasSuffix("-server") }
        servers[process] = found
        return found
    }

    /// 桌面版的服务进程随应用一同发布；其会话可由链接打开，终端中的会话则不能。
    private func isDesktop(_ process: RunningProcess) -> Bool {
        if let known = desktops[process] { return known }
        let found = OpenFiles.executable(of: process.pid)?.contains(".app/Contents/") ?? false
        desktops[process] = found
        return found
    }

    // MARK: 命令

    private struct Commands {
        var starts: [Int32: [Date]] = [:]
        var counts: [String: Int] = [:]

        func count(_ thread: String) -> Int { counts[thread] ?? 0 }
        func started(by process: Int32, after date: Date) -> Bool { starts[process]?.contains { $0 >= date } ?? false }
    }

    /// 会话执行的命令是所属进程的子进程。一个服务进程可以承载多段会话，按命令启动时正在进行的一轮归属。
    private func runningCommands(_ threads: [String: Thread]) -> Commands {
        var commands = Commands()
        var touched: Set<String> = []
        for (pid, group) in Dictionary(grouping: threads.values, by: \.process.pid) {
            var waiting = Processes.children(of: pid)
            while let child = waiting.popLast() {
                guard let started = Processes.startTime(of: child) else { continue }
                let key = "\(child):\(started.timeIntervalSince1970)"
                touched.insert(key)
                let kind = childKinds[key] ?? Self.kind(Processes.arguments(of: child) ?? [])
                childKinds[key] = kind
                if kind == .helper { waiting += Processes.children(of: child) }
                guard kind == .command else { continue }
                commands.starts[pid, default: []].append(started)
                let owner = group.compactMap { thread in thread.rollout?.turn(at: started).map { (thread.id, $0) } }.max { $0.1 < $1.1 }
                if let owner { commands.counts[owner.0, default: 0] += 1 }
            }
        }
        childKinds = childKinds.filter { touched.contains($0.key) }
        return commands
    }

    enum ChildKind {
        case command
        /// Codex 自己的辅助进程，命令可能由它启动
        case helper
        case other
    }

    /// 命令经由 shell 启动，启用沙盒时外层是 sandbox-exec；MCP 服务等其他子进程不在此列。
    static func kind(_ arguments: [String]) -> ChildKind {
        guard let first = arguments.first else { return .other }
        let name = (first as NSString).lastPathComponent
        if name == "sandbox-exec" { return .command }
        if name.lowercased().hasPrefix("codex") { return .helper }
        let isShell = ["zsh", "bash", "sh", "fish", "pwsh"].contains(name)
        return isShell && arguments.dropFirst().prefix(2).contains { ["-c", "-lc", "-ic", "-lic", "-Command"].contains($0) } ? .command : .other
    }

    // MARK: 名称与设置

    private struct Stored {
        var name: String?
        var title: String?
        var use: ModelUse
    }

    private struct Database {
        var stamp: SQLiteStamp
        var read: Date
        var threads: Set<String>
        var rows: [String: Stored]
    }

    private func name(_ id: String, _ thread: Thread, _ stored: Stored?) -> String? {
        stored?.name ?? index(thread.home)[id] ?? stored?.title ?? thread.rollout?.firstMessage
    }

    /// 会话名称索引只追加不修改，同一会话以最后一条为准。
    private func index(_ home: String) -> [String: String] {
        let path = home + "/session_index.jsonl"
        guard let stamp = FileStamp(path) else { return [:] }
        if let known = indexes[home], known.stamp == stamp { return known.names }
        guard let data = Files.read(path, from: 0, to: stamp.size) else { return indexes[home]?.names ?? [:] }
        var names: [String: String] = [:]
        for line in data.completeLines().lines {
            guard let row = Files.json(line), let id = row["id"] as? String else { continue }
            names[id] = (row["thread_name"] as? String).flatMap(SessionTitle.clean)
        }
        indexes[home] = (stamp, names)
        return names
    }

    private static func stateVersion(_ name: String) -> Int? {
        guard name.hasPrefix("state_"), name.hasSuffix(".sqlite") else { return nil }
        return Int(name.dropFirst("state_".count).dropLast(".sqlite".count))
    }

    private func stored(_ threads: [String: Thread], _ stateFiles: [Int32: String], now: Date) -> [String: Stored] {
        var result: [String: Stored] = [:]
        for (home, group) in Dictionary(grouping: threads.values, by: \.home) {
            let path = group.lazy.compactMap { stateFiles[$0.process.pid] }.first
                ?? Files.names(in: home).compactMap { name in Self.stateVersion(name).map { ($0, name) } }.max { $0.0 < $1.0 }.map { "\(home)/\($0.1)" }
            guard let path, let stamp = SQLiteStamp(path) else { continue }
            let ids = Set(group.map(\.id))
            // 运行期间数据库不断变化，而其中的名称与设置很少改变，因此隔一段时间才重新读取。
            if let known = databases[home], known.threads == ids, known.stamp == stamp || now.timeIntervalSince(known.read) < 10 {
                result.merge(known.rows) { $1 }
            } else if let rows = SQLiteReader(path).flatMap({ Self.read($0, ids) }) {
                databases[home] = Database(stamp: stamp, read: now, threads: ids, rows: rows)
                result.merge(rows) { $1 }
            } else {
                result.merge(databases[home]?.rows ?? [:]) { $1 }
            }
        }
        return result
    }

    private static func read(_ reader: SQLiteReader, _ ids: Set<String>) -> [String: Stored]? {
        let present = reader.columns(of: "threads")
        guard present.contains("id") else { return nil }
        // 各版本的列不同，缺少的以空值代替。
        let columns = ["name", "title", "preview", "first_user_message", "model", "reasoning_effort"].map { present.contains($0) ? $0 : "NULL" }
        let marks = ids.map { _ in "?" }.joined(separator: ",")
        guard let rows = reader.rows("SELECT id, \(columns.joined(separator: ", ")) FROM threads WHERE id IN (\(marks))", ids.map { .text($0) }) else { return nil }
        var result: [String: Stored] = [:]
        for row in rows {
            guard let id = row[0].string else { continue }
            result[id] = Stored(name: row[1].string.flatMap(SessionTitle.clean),
                                title: row[2...4].lazy.compactMap { $0.string.flatMap(SessionTitle.clean) }.first,
                                use: ModelUse(model: row[5].string, effort: row[6].string))
        }
        return result
    }
}

/// 跟踪一份 rollout 记录：开头的会话信息，以及末尾最近一轮的状态、模型与 effort。
/// 记录可达数百 MB，因此只读开头与末尾，之后只读新增部分。
final class CodexRollout {
    struct Meta {
        var parent: String?
        var folder: String?
        var created: Date?
        /// 由其他会话或程序内部启动，没有自己的界面。
        var isSubagent = false
        var agentTitle: String?
        /// 内部任务的种类，没有名称时据以显示
        var agentKind: String?
        var agentType: String?
    }

    let path: String
    private(set) var meta: Meta?
    private(set) var use = ModelUse()
    private(set) var firstMessage: String?
    private(set) var modified: Date?

    private struct Turn {
        var id: String?
        var started: Date?
        var ended: Date?
    }

    private struct Call {
        var name: String
        var date: Date?
        var escalated: Bool
    }

    /// 最近若干轮；最后一项未结束时，会话正在回复。
    private var turns: [Turn] = []
    /// 记录中含有明确的开始与结束事件。早期版本没有，只能由内容推断。
    private var isExplicit = false
    private var pending: [String: Call] = [:]
    /// 执行超过数秒的脚本先返回编号，之后以 wait 继续等待；键为该编号。
    private var suspended: [String: Call] = [:]
    /// 早期版本会把审批请求写入记录。
    private var requested: (type: String, date: Date?)?
    private var approvalPolicy = ""
    private var reviewsAutomatically = false
    private var lastDate: Date?
    private var offset: UInt64 = 0
    private var inode: UInt64?
    private var headAttempted: UInt64 = 0

    private static let windows: [UInt64] = [256 << 10, 2 << 20, 16 << 20]
    private static let forwardLimit: UInt64 = 8 << 20

    init(_ path: String) { self.path = path }

    /// rollout-2026-07-18T15-27-58-<会话>.jsonl；回退过的会话在其后另有 _<记录编号>。
    static func thread(in name: String) -> String? {
        guard name.hasPrefix("rollout-"), name.hasSuffix(".jsonl") else { return nil }
        let rest = name.dropFirst("rollout-".count).dropLast(".jsonl".count).dropFirst(20)
        let id = String(rest.prefix { $0 != "_" })
        return UUID(uuidString: id) == nil ? nil : id
    }

    func update() {
        guard let stamp = FileStamp(path) else { return }
        modified = stamp.modified
        if inode != stamp.inode || stamp.size < offset {
            inode = stamp.inode
            (offset, meta, use, firstMessage, headAttempted) = (0, nil, ModelUse(), nil, 0)
            reset()
        }
        if meta == nil || firstMessage == nil && meta?.isSubagent == false { readHead(stamp.size) }
        guard stamp.size > offset else { return }
        if offset == 0 || stamp.size - offset > Self.forwardLimit {
            readTail(stamp.size)
        } else if let data = Files.read(path, from: offset, to: stamp.size) {
            let (lines, consumed) = data.completeLines()
            lines.forEach(take)
            offset += UInt64(consumed)
        }
    }

    private func reset() {
        (turns, isExplicit, pending, suspended, requested, lastDate) = ([], false, [:], [:], nil, nil)
    }

    // MARK: 开头

    /// 第一行是会话信息，其中含有完整的系统提示，可达数百 KB；首条消息在其后不远处。
    private func readHead(_ size: UInt64) {
        let limit: UInt64 = 1 << 20
        guard headAttempted < limit, size > headAttempted else { return }
        for window in [64 << 10, limit] {
            guard let data = Files.read(path, from: 0, to: min(size, window)) else { return }
            headAttempted = min(size, window)
            let lines = data.completeLines().lines
            if meta == nil, let first = lines.first { meta = Self.meta(first) }
            firstMessage = lines.lazy.filter { $0.prefix(400).holds("\"user_message\"") || $0.prefix(400).holds("\"UserMessage\"") }
                .compactMap { Files.json($0)?["payload"] as? [String: Any] }
                .compactMap(Self.message).compactMap(SessionTitle.clean).first
            if meta != nil, firstMessage != nil || size <= window { return }
        }
    }

    private static func message(_ payload: [String: Any]) -> String? {
        if let text = payload["message"] as? String { return text }
        let content = (payload["item"] as? [String: Any])?["content"] as? [[String: Any]]
        return content?.lazy.compactMap { $0["text"] as? String }.first
    }

    private static func meta(_ line: Data) -> Meta? {
        guard let row = Files.json(line), row["type"] as? String == "session_meta", let payload = row["payload"] as? [String: Any] else { return nil }
        var meta = Meta(parent: payload["parent_thread_id"] as? String, folder: payload["cwd"] as? String,
                        created: (payload["timestamp"] as? String).flatMap { Date(iso: $0) })
        guard let source = payload["source"] as? [String: Any] else { return meta }
        meta.isSubagent = true
        if let kind = source["internal"] as? String {
            meta.agentKind = kind
        } else if let kind = source["subagent"] as? String {
            meta.agentKind = kind
        } else if let detail = source["subagent"] as? [String: Any] {
            if let kind = detail["other"] as? String { meta.agentKind = kind }
            if let spawn = detail["thread_spawn"] as? [String: Any] {
                func field(_ name: String) -> String? {
                    ((payload[name] ?? spawn[name]) as? String).flatMap { $0.isEmpty ? nil : $0 }
                }
                meta.parent = meta.parent ?? spawn["parent_thread_id"] as? String
                meta.agentType = field("agent_role") ?? field("agent_type")
                // 新版本以任务名为路径（/root/任务名），早期版本只有随机分配的昵称。
                meta.agentTitle = field("agent_path").map { ($0 as NSString).lastPathComponent } ?? field("agent_nickname") ?? meta.agentType
            }
        }
        return meta
    }

    static func title(_ kind: String) -> String {
        switch kind {
        case "review": return L("代码审查")
        case "compact": return L("压缩上下文")
        case "guardian": return L("审批复核")
        case "memory_consolidation": return L("整理记忆")
        default: return kind
        }
    }

    // MARK: 末尾

    private func readTail(_ size: UInt64) {
        for window in Self.windows {
            let start = size > window ? size - window : 0
            guard let data = Files.read(path, from: start, to: size) else { return }
            var (lines, consumed) = data.completeLines()
            // 从中间读起时，第一行多半不完整。
            if start > 0, !lines.isEmpty { lines.removeFirst() }
            reset()
            lines.forEach(take)
            offset = start + UInt64(consumed)
            if start == 0 || (isExplicit && use.model != nil) { return }
        }
    }

    private static let calls: Set<String> = ["function_call", "custom_tool_call", "local_shell_call", "tool_search_call", "web_search_call"]
    private static let approvals: Set<String> = ["exec_approval_request", "apply_patch_approval_request", "request_permissions", "request_user_input", "elicitation_request"]

    private func take(_ line: Data) {
        // 类型都在行首附近；正文可达数 MB，确认需要后才解析。
        let head = line.prefix(400)
        let date = Self.field("\"timestamp\":\"", in: head).flatMap { Date(iso: $0) }
        lastDate = date ?? lastDate
        if head.holds("\"type\":\"response_item\"") {
            takeItem(line, head, date)
        } else if head.holds("\"type\":\"event_msg\"") {
            takeEvent(line, head, date)
        } else if head.holds("\"type\":\"turn_context\""), let payload = Files.json(line)?["payload"] as? [String: Any] {
            if let model = payload["model"] as? String { use = ModelUse(model: model, effort: payload["effort"] as? String) }
            approvalPolicy = payload["approval_policy"] as? String ?? ""
            reviewsAutomatically = payload["approvals_reviewer"].map { $0 as? String != "user" } ?? false
        }
    }

    private func takeEvent(_ line: Data, _ head: Data, _ date: Date?) {
        guard let type = Self.payloadType(head) else { return }
        switch type {
        case "task_started", "turn_started":
            let payload = Files.json(line)?["payload"] as? [String: Any]
            if !isExplicit { turns = [] }
            isExplicit = true
            begin(payload?["turn_id"] as? String, date ?? Date(milliseconds: (payload?["started_at"] as? NSNumber).map { NSNumber(value: $0.doubleValue * 1000) }))
        case "task_complete", "turn_complete", "turn_aborted":
            let id = (Files.json(line)?["payload"] as? [String: Any])?["turn_id"] as? String
            if type != "turn_aborted" { isExplicit = true }
            // 被新一轮取代的旧一轮，其结束记录可能晚于新一轮的开始。
            if let id, let current = turns.last?.id, id != current { return }
            end(date)
        case "thread_settings_applied":
            guard let payload = Files.json(line)?["payload"] as? [String: Any], let settings = payload["thread_settings"] as? [String: Any],
                  let model = settings["model"] as? String else { return }
            // 复制自其他会话的设置带有原会话的编号。
            if let owner = payload["thread_id"] as? String, let own = Self.thread(in: (path as NSString).lastPathComponent), owner != own { return }
            use = ModelUse(model: model, effort: settings["reasoning_effort"] as? String)
        case "user_message":
            requested = nil
            if !isExplicit { begin(nil, date) }
        case "agent_message":
            if !isExplicit { end(date) }
        case _ where Self.approvals.contains(type):
            requested = (type, date)
        case "token_count": break
        default: requested = nil
        }
    }

    private func takeItem(_ line: Data, _ head: Data, _ date: Date?) {
        guard let type = Self.payloadType(head) else { return }
        requested = nil
        if type == "message" {
            if !isExplicit, head.holds("\"role\":\"assistant\"") { end(date) }
            return
        }
        if type == "compaction" { return }
        resume()
        if type.hasSuffix("_output") {
            guard let id = Self.field("\"call_id\":\"", in: head), let call = pending.removeValue(forKey: id), call.escalated else { return }
            if let cell = Self.field("running with cell ID ", in: head)?.prefix(while: \.isNumber) { suspended[String(cell)] = call }
        } else if Self.calls.contains(type), let payload = Files.json(line)?["payload"] as? [String: Any], let id = payload["call_id"] as? String {
            let name = payload["name"] as? String ?? type
            let input = payload["arguments"] as? String ?? payload["input"] as? String ?? ""
            if name == "wait", let cell = Files.json(Data(input.utf8))?["cell_id"] as? String, let call = suspended[cell] {
                pending[id] = call
            } else {
                pending[id] = Call(name: name, date: date, escalated: Self.asksEscalation(input, payload["action"] as? [String: Any]))
            }
        }
    }

    /// 请求在沙盒之外执行。早期版本以布尔值表示，新版本写作 require_escalated，也可能出现在脚本正文中。
    private static func asksEscalation(_ input: String, _ action: [String: Any]?) -> Bool {
        input.contains("require_escalated") || action?["with_escalated_permissions"] as? Bool == true
            || input.range(of: "\"with_escalated_permissions\"\\s*:\\s*true", options: .regularExpression) != nil
    }

    /// 早期版本的回复以助手消息结束；其后又出现调用、结果或思考，说明仍在继续。
    private func resume() {
        guard !isExplicit else { return }
        if turns.isEmpty { begin(nil, nil) } else { turns[turns.count - 1].ended = nil }
    }

    private func begin(_ id: String?, _ date: Date?) {
        // 助手消息之后又有新的提问，才是新的一轮；进行中追加的提问仍属于本轮。
        if !isExplicit, let last = turns.last, last.ended == nil { return }
        turns.append(Turn(id: id, started: date))
        if turns.count > 64 { turns.removeFirst() }
        (pending, suspended, requested) = ([:], [:], nil)
    }

    private func end(_ date: Date?) {
        if turns.isEmpty { turns = [Turn()] }
        turns[turns.count - 1].ended = date ?? lastDate ?? modified
        (pending, suspended, requested) = ([:], [:], nil)
    }

    private static func payloadType(_ head: Data) -> String? {
        field("\"payload\":{\"type\":\"", in: head)
    }

    /// 取出标记之后、下一个引号或逗号之前的内容。
    private static func field(_ marker: StaticString, in head: Data) -> String? {
        head.withUnsafeBytes { bytes in
            guard let base = bytes.baseAddress,
                  let hit = memmem(base, bytes.count, marker.utf8Start, marker.utf8CodeUnitCount) else { return nil }
            let from = UnsafeRawPointer(hit) - base + marker.utf8CodeUnitCount
            guard let end = bytes[from...].firstIndex(where: { $0 == 0x22 || $0 == 0x2C || $0 == 0x7D }) else { return nil }
            return String(decoding: bytes[from..<end], as: UTF8.self)
        }
    }

    // MARK: 状态

    struct Activity {
        var state: SessionState
        var since: Date?
        var waitingFor: String?
    }

    /// 进程异常退出后，记录停留在当时的状态，因此只采信本进程启动之后开始的一轮。
    func activity(since processStart: Date, now: Date, commandStarted: (Date) -> Bool) -> Activity {
        let start = processStart.addingTimeInterval(-1)
        let last = turns.last
        guard let last, last.ended == nil, (last.started ?? lastDate ?? .distantPast) >= start else {
            return Activity(state: .idle, since: last?.ended ?? lastDate ?? meta?.created ?? modified)
        }
        if let requested { return Activity(state: .waiting, since: requested.date, waitingFor: requested.type) }
        for call in pending.values.sorted(by: { ($0.date ?? .distantPast) > ($1.date ?? .distantPast) }) where awaitsApproval(call, now, commandStarted) {
            return Activity(state: .waiting, since: call.date, waitingFor: call.name == "request_user_input" ? call.name : "approval")
        }
        return Activity(state: .busy, since: last.started)
    }

    /// 现行版本不记录审批请求，由尚无结果的调用推断：需要用户批准、已过片刻，而命令仍未启动。
    private func awaitsApproval(_ call: Call, _ now: Date, _ commandStarted: (Date) -> Bool) -> Bool {
        if call.name == "request_user_input" { return true }
        guard let date = call.date, now.timeIntervalSince(date) > 2, approvalPolicy != "never", !reviewsAutomatically else { return false }
        switch call.name {
        case "request_permissions": return true
        // 应用补丁即刻完成，久无结果只能是在等待批准。
        case "apply_patch": return now.timeIntervalSince(date) > 5
        case "exec", "exec_command", "shell", "shell_command", "local_shell_call", "container.exec":
            let asks = call.escalated || (call.name != "exec" && ["untrusted", "unless-trusted"].contains(approvalPolicy))
            return asks && !commandStarted(date.addingTimeInterval(-0.5))
        default: return false
        }
    }

    /// 指定时刻正在进行的一轮的开始时间。
    func turn(at date: Date) -> Date? {
        turns.last { turn in
            guard let started = turn.started else { return false }
            return date >= started.addingTimeInterval(-1) && date <= (turn.ended ?? .distantFuture)
        }?.started
    }
}
