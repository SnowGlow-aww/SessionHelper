import Foundation

/// 读取 Antigravity（命令行 agy、桌面版与 IDE）写在本机的记录，得出当前打开的对话及其子代理的状态。全程只读。
///
/// 数据来源（默认为 ~/.gemini 下的 antigravity-cli、antigravity、antigravity-ide，也可由启动参数指定到别处）：
///   presence/<对话>.lock             对话打开期间由所属进程持有；据此确定哪些对话打开着，以及数据文件夹的位置
///   conversations/<对话>.db          步骤、每次生成与每轮执行的记录
///   conversation_summaries.db       标题、忙闲状态、上下级关系；比步骤记录晚约一秒
/// 字段编号与状态码取自程序内嵌的 protobuf 定义，部分参照 cc-switch（MIT）的 session_usage_agy。
final class AntigravitySource: SessionSource {
    private let folder: String?
    private let processes: () -> [RunningProcess]
    private var conversations: [String: AntigravityConversation] = [:]
    private var summaries: [String: SummaryCache] = [:]
    /// 模型编号对应的名称。编号由服务端分配，本机只能从已有记录中得知。
    private var modelNames: [Int: String] = [:]
    private var modelAttempts: [Int: Date] = [:]
    private var launchEfforts: [RunningProcess: String?] = [:]

    /// folder 为 nil 时不限位置；否则只采用其中的对话。
    init(folder: String? = nil, processes: @escaping () -> [RunningProcess] = AntigravitySource.running) {
        self.folder = folder.map(OpenFiles.resolved)
        self.processes = processes
    }

    static func running() -> [RunningProcess] {
        OpenFiles.processes { $0 == "agy" || $0.hasPrefix("language_server") || $0.lowercased().hasPrefix("antigravity") }
    }

    func sessions(now: Date) -> [SessionInfo] {
        let running = processes()
        guard !running.isEmpty else {
            (conversations, summaries, launchEfforts) = ([:], [:], [:])
            return []
        }
        var roots: [String: [String: RunningProcess]] = [:]
        for process in running {
            for (root, id) in Self.opened(by: process) where folder.map({ OpenFiles.contains($0, root) }) ?? true { roots[root, default: [:]][id] = process }
        }
        var used: Set<String> = []
        let sessions = roots.flatMap { root, opened in self.sessions(root, opened, used: &used, now: now) }
        conversations = conversations.filter { used.contains($0.key) }
        summaries = summaries.filter { roots[$0.key] != nil }
        launchEfforts = launchEfforts.filter { running.contains($0.key) }
        return sessions
    }

    /// 进程打开着的对话。没有 presence 文件夹的旧版本，以打开着的对话数据库为准。
    private static func opened(by process: RunningProcess) -> [(root: String, id: String)] {
        var locks: [(root: String, id: String)] = [], databases: [(root: String, id: String)] = []
        for path in OpenFiles.writable(by: process.pid) {
            if let found = split(path, folder: "/presence/", suffix: ".lock") { locks.append(found) }
            if let found = split(path, folder: "/conversations/", suffix: ".db") { databases.append(found) }
        }
        return locks + databases.filter { database in
            !locks.contains { $0.root == database.root } && FileStamp(database.root + "/presence") == nil
        }
    }

    private static func split(_ path: String, folder: String, suffix: String) -> (root: String, id: String)? {
        guard path.hasSuffix(suffix), let at = path.range(of: folder, options: .backwards) else { return nil }
        let id = String(path[at.upperBound...].dropLast(suffix.count))
        return UUID(uuidString: id) == nil ? nil : (String(path[..<at.lowerBound]), id)
    }

    // MARK: 对话

    private func sessions(_ root: String, _ opened: [String: RunningProcess], used: inout Set<String>, now: Date) -> [SessionInfo] {
        let summaries = summary(root, Set(opened.keys))
        // 子代理与上级同属一个进程；其上级也打开着时，归入上级显示。
        var children: [String: [String]] = [:]
        for (id, summary) in summaries { if let parent = summary.parent { children[parent, default: []].append(id) } }

        func conversation(_ id: String) -> AntigravityConversation? {
            let path = "\(root)/conversations/\(id).db"
            used.insert(path)
            let found = conversations[path] ?? AntigravityConversation(path)
            conversations[path] = found
            return found.update() ? found : nil
        }

        var sessions: [SessionInfo] = []
        for (id, process) in opened {
            guard let main = conversation(id), !main.isHidden else { continue }
            let summary = summaries[id]
            let parent = summary?.parent ?? main.parent
            if let parent, opened[parent] != nil { continue }

            var agents: [AgentInfo] = []
            let own = main.activity(summary, since: process.started)
            var state = own.state, waitingFor = own.waitingFor
            var visited: Set<String> = [id]
            func collect(_ parent: String, depth: Int) {
                let found = (children[parent] ?? []).filter { visited.insert($0).inserted }
                    .compactMap { child in conversation(child).map { (child, $0) } }
                    .sorted { ($0.1.created ?? .distantFuture, $0.0) < ($1.1.created ?? .distantFuture, $1.0) }
                for (child, record) in found {
                    let at = agents.count
                    collect(child, depth: depth + 1)
                    let activity = record.activity(summaries[child], since: process.started)
                    if activity.state == .waiting { waitingFor = waitingFor ?? activity.waitingFor }
                    // 自身已回复完毕、但仍在等待下级代理的，继续保留。
                    guard activity.state != .idle || agents.count > at else { continue }
                    let type = record.agentType ?? summaries[child]?.agent
                    agents.insert(AgentInfo(id: child, title: record.agentRole ?? type ?? L("代理 \(child.prefix(8))"), type: type,
                                            use: use(of: record, root: root, process: process),
                                            startedAt: record.created, lastActivity: record.modified,
                                            parentID: depth == 0 ? nil : parent, depth: depth), at: at)
                }
            }
            collect(id, depth: 0)

            if waitingFor != nil { state = .waiting }
            if state == .idle, !agents.isEmpty { state = .background }
            sessions.append(SessionInfo(id: id, tool: .antigravity, pid: process.pid,
                                        name: summary?.name ?? main.folder ?? Recorded.L("未命名会话"),
                                        state: state, stateSince: own.since,
                                        use: use(of: main, root: root, process: process),
                                        commands: state == .background ? own.commands : 0, waitingFor: waitingFor,
                                        workflows: [], agents: agents))
        }
        return sessions
    }

    // MARK: 模型

    private func use(of conversation: AntigravityConversation, root: String, process: RunningProcess) -> ModelUse {
        if let (number, name) = conversation.namedModel { modelNames[number] = name }
        let name = conversation.modelNumber.map { modelName($0, root: root, except: conversation.path) } ?? conversation.namedModel?.name
        var use = Self.split(name)
        if use.model != nil, use.effort == nil { use.effort = launchEffort(process) }
        return use
    }

    /// 首次生成完成之前，对话中只有模型编号；从最近的其他对话中查找其名称。
    private func modelName(_ number: Int, root: String, except path: String) -> String? {
        if let known = modelNames[number] { return known }
        if let last = modelAttempts[number], Date().timeIntervalSince(last) < 60 { return nil }
        modelAttempts[number] = Date()
        let folder = root + "/conversations"
        let recent = Files.names(in: folder).filter { $0.hasSuffix(".db") }
            .compactMap { name in FileStamp("\(folder)/\(name)").map { ("\(folder)/\(name)", $0.modified) } }
            .filter { $0.0 != path }
            .sorted { $0.1 > $1.1 }
        for (path, _) in recent.prefix(24) {
            if let (found, name) = SQLiteReader(path).flatMap(AntigravityConversation.executedModel) { modelNames[found] = modelNames[found] ?? name }
            if let name = modelNames[number] { return name }
        }
        return nil
    }

    private func launchEffort(_ process: RunningProcess) -> String? {
        if let known = launchEfforts[process] { return known }
        let arguments = Processes.arguments(of: process.pid) ?? []
        var effort: String?
        for (index, argument) in arguments.enumerated() {
            if argument == "--effort" || argument == "-effort", index + 1 < arguments.count { effort = arguments[index + 1] }
            if argument.hasPrefix("--effort=") { effort = String(argument.dropFirst("--effort=".count)) }
        }
        effort = effort?.lowercased()
        launchEfforts[process] = .some(effort)
        return effort
    }

    /// gemini-4-neon-high → gemini-4-neon 与 high。
    static func split(_ name: String?) -> ModelUse {
        guard let name, let dash = name.lastIndex(of: "-") else { return ModelUse(model: name) }
        let effort = String(name[name.index(after: dash)...])
        guard ["none", "minimal", "low", "medium", "high", "xhigh", "max"].contains(effort) else { return ModelUse(model: name) }
        return ModelUse(model: String(name[..<dash]), effort: effort)
    }

    // MARK: 摘要

    struct Summary {
        var name: String?
        var parent: String?
        var agent: String?
        var running: Bool
        /// 本轮已结束，但仍有后台任务或子代理。
        var unsettled: Bool
        var steps: Int
        var modified: Date?
        var backgroundTasks: Int
    }

    private struct SummaryCache {
        var stamp: SQLiteStamp
        var opened: Set<String>
        var rows: [String: Summary]
    }

    /// 打开着的对话，以及全部仍在运行的子代理。
    private func summary(_ root: String, _ opened: Set<String>) -> [String: Summary] {
        let path = root + "/conversation_summaries.db"
        guard let stamp = SQLiteStamp(path) else { return [:] }
        if let known = summaries[root], known.stamp == stamp, known.opened == opened { return known.rows }
        guard let reader = SQLiteReader(path), let rows = Self.readSummaries(reader, opened) else { return summaries[root]?.rows ?? [:] }
        summaries[root] = SummaryCache(stamp: stamp, opened: opened, rows: rows)
        return rows
    }

    private static func readSummaries(_ reader: SQLiteReader, _ opened: Set<String>) -> [String: Summary]? {
        let present = reader.columns(of: "conversation_summaries")
        guard present.contains("conversation_id") else { return nil }
        // 旧版本缺少部分列。
        func column(_ name: String, _ missing: String) -> String { present.contains(name) ? name : missing }
        let nested = present.isSuperset(of: ["parent_conversation_id", "status", "not_fully_idle", "killed"])
        let marks = opened.map { _ in "?" }.joined(separator: ",")
        let sql = """
            SELECT conversation_id, \(column("title", "''")), \(column("preview", "''")), \(column("workspace_uris", "''")), \
            \(column("status", "''")), \(column("not_fully_idle", "0")), \(column("step_count", "0")), \(column("last_modified_time", "''")), \
            \(column("agent_name", "''")), \(column("parent_conversation_id", "''")), \(column("raw_summary", "NULL")) \
            FROM conversation_summaries WHERE conversation_id IN (\(marks))
            """ + (nested ? " OR (parent_conversation_id <> '' AND killed = 0 AND (status <> 'CASCADE_RUN_STATUS_IDLE' OR not_fully_idle <> 0))" : "")
        guard let rows = reader.rows(sql, opened.map { .text($0) }) else { return nil }
        var result: [String: Summary] = [:]
        for row in rows {
            guard let id = row[0].string else { continue }
            let folder = row[3].string.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String] }?.first.flatMap(folderName)
            let status = row[4].string ?? ""
            result[id] = Summary(
                name: row[1].string.flatMap(SessionTitle.clean) ?? row[2].string.flatMap(SessionTitle.clean) ?? folder,
                parent: row[9].string, agent: row[8].string,
                running: ["CASCADE_RUN_STATUS_RUNNING", "CASCADE_RUN_STATUS_CANCELING", "CASCADE_RUN_STATUS_BUSY"].contains(status),
                unsettled: row[5].int ?? 0 != 0, steps: row[6].int ?? 0, modified: row[7].string.flatMap { Date(iso: $0) },
                backgroundTasks: row[10].data.flatMap { Protobuf($0).integer(29) } ?? 0)
        }
        return result
    }

    fileprivate static func folderName(_ uri: String) -> String? {
        let path = uri.hasPrefix("file:") ? URL(string: uri)?.path : uri
        return path.map { ($0 as NSString).lastPathComponent }.flatMap { $0.isEmpty || $0 == "/" ? nil : $0 }
    }
}

/// 一段对话的数据库。只在文件变化时重新读取，并保留读到的事实；忙闲状态另需结合进程启动时间判断。
final class AntigravityConversation {
    let path: String
    private(set) var modelNumber: Int?
    private(set) var namedModel: (number: Int, name: String)?
    private(set) var created: Date?
    private(set) var parent: String?
    private(set) var agentType: String?
    private(set) var agentRole: String?
    private(set) var folder: String?
    private(set) var isHidden = false
    private(set) var modified: Date?

    private struct Step {
        var index: Int
        var type: Int
        var status: Int
        var created: Date?
        var ended: Date?
        var taskMoved: Bool
    }

    private var stamp: SQLiteStamp?
    private var described = false
    /// 最近一轮执行所涵盖的最后一步；从未完成过一轮时为 -1。
    private var covered = -1
    private var last: Step?
    /// 最近一轮执行记录之后的第一步，即当前这一轮的开头。
    private var firstUncovered: Step?
    private var lastRequest: Step?
    private var unfinished: [Step] = []

    init(_ path: String) { self.path = path }

    // CortexStepType 与 CortexStepStatus 中用到的值。
    private static let userInput = 14, plannerResponse = 15, errorMessage = 17, question = 138
    /// CortexTrajectoryType：在旁边另开的提问，不算独立的对话。
    private static let sideQuestion = 22
    private static let pending = 1, runningStatus = 2, generating = 8, waitingStatus = 9, queued = 11

    /// 数据库已删除时返回 false；暂时无法读取时保留上次结果。
    func update() -> Bool {
        guard let stamp = SQLiteStamp(path) else { return false }
        guard stamp != self.stamp else { return true }
        modified = stamp.modified
        if let reader = SQLiteReader(path), reader.snapshot({ read(reader) }) != nil { self.stamp = stamp }
        return true
    }

    private func read(_ reader: SQLiteReader) -> Void? {
        if !described { describe(reader) }
        guard let last = steps(reader, "ORDER BY idx DESC LIMIT 1") else { return nil }
        self.last = last.first
        unfinished = steps(reader, "WHERE status IN (\(Self.pending),\(Self.runningStatus),\(Self.generating),\(Self.waitingStatus),\(Self.queued)) ORDER BY idx DESC LIMIT 64") ?? []

        let execution = reader.rows("SELECT data FROM executor_metadata ORDER BY idx DESC LIMIT 1")?.first?[0].data.map(Protobuf.init)
        // 编号为 0 时 protobuf 省略该字段。
        covered = execution.map { $0.integer(3) ?? 0 } ?? -1
        if let model = Self.model(execution?.message(10, 1)) { namedModel = model }
        firstUncovered = steps(reader, "WHERE idx > \(covered) ORDER BY idx LIMIT 1")?.first
        readModel(reader)
        return ()
    }

    private func steps(_ reader: SQLiteReader, _ rest: String) -> [Step]? {
        reader.rows("SELECT idx, step_type, status, metadata, task_details FROM steps \(rest)")?.map { row in
            let metadata = row[3].data.map(Protobuf.init)
            let created = metadata?.date(1)
            return Step(index: row[0].int ?? 0, type: row[1].int ?? 0, status: row[2].int ?? 0,
                        created: created, ended: metadata?.date(8) ?? created,
                        taskMoved: row[4].data.map { Protobuf($0).message(8) != nil } ?? false)
        }
    }

    /// 对话创建后不再变化的内容。
    private func describe(_ reader: SQLiteReader) {
        guard let row = reader.rows("SELECT data FROM trajectory_metadata_blob LIMIT 1")?.first, let data = row[0].data else { return }
        let record = Protobuf(data)
        created = record.date(2)
        parent = record.string(5)
        agentType = record.string(8, 1)
        agentRole = record.string(8, 2)
        folder = (record.string(7) ?? record.string(1, 1)).flatMap(AntigravitySource.folderName)
        let type = reader.rows("SELECT trajectory_type FROM trajectory_meta LIMIT 1")?.first?[0].int
        isHidden = type == Self.sideQuestion || record.integer(12, 3) == 1
        modelNumber = record.integer(8, 7) ?? record.integer(10, 11, 1, 1)
        described = true
    }

    /// 以最近一次生成使用的模型为准；用户其后又发出新的请求时，改用该请求指定的模型。
    private func readModel(_ reader: SQLiteReader) {
        let answer = reader.rows("SELECT idx, metadata FROM steps WHERE step_type = \(Self.plannerResponse) ORDER BY idx DESC LIMIT 1")?.first
        lastRequest = steps(reader, "WHERE step_type = \(Self.userInput) ORDER BY idx DESC LIMIT 1")?.first
        if let request = lastRequest?.index, request > answer?[0].int ?? -1,
           let payload = reader.rows("SELECT step_payload FROM steps WHERE idx = ?", [.integer(Int64(request))])?.first?[0].data,
           let number = Protobuf(payload).integer(19, 12, 1, 1) {
            modelNumber = number
        } else if let number = answer?[1].data.flatMap({ Protobuf($0).integer(11) }) {
            modelNumber = number
        }
        if let named = namedModel, modelNumber == nil || named.number == modelNumber { return }
        if let model = Self.generatedModel(reader) { namedModel = model }
    }

    private static func model(_ planner: Protobuf?) -> (number: Int, name: String)? {
        guard let planner, let name = planner.string(28), let number = planner.integer(1) ?? planner.integer(15, 1) else { return nil }
        return (number, name)
    }

    static func executedModel(_ reader: SQLiteReader) -> (number: Int, name: String)? {
        reader.rows("SELECT data FROM executor_metadata ORDER BY idx DESC LIMIT 1")?.first?[0].data
            .flatMap { model(Protobuf($0).message(10, 1)) }
    }

    /// 生成记录含有全部上下文，可达上百 MB，因此逐个字段跳读，只载入其中的配置。
    private static func generatedModel(_ reader: SQLiteReader) -> (number: Int, name: String)? {
        guard let row = reader.rows("SELECT max(idx) FROM gen_metadata")?.first?[0].int else { return nil }
        return reader.blob("gen_metadata", "data", row: row) { size, read in
            var at = 0
            for _ in 0..<64 where at < size {
                guard let head = read(at..<min(at + 20, size)) else { return nil }
                var index = head.startIndex
                guard let key = Protobuf.varint(head, &index), let value = Protobuf.varint(head, &index) else { return nil }
                at += index - head.startIndex
                guard key & 7 == 2 else {
                    if key & 7 == 0 { continue }
                    return nil
                }
                guard value <= UInt64(size - at) else { return nil }
                if key >> 3 == 3 { return read(at..<(at + Int(value))).flatMap { model(Protobuf($0)) } }
                at += Int(value)
            }
            return nil
        }
    }

    // MARK: 状态

    struct Activity {
        var state: SessionState
        var since: Date?
        var commands = 0
        var waitingFor: String?
    }

    /// 步骤记录即时写入，但进程异常退出后会停留在当时的状态，因此只采信本进程启动之后的步骤。
    func activity(_ summary: AntigravitySource.Summary?, since processStart: Date) -> Activity {
        let start = processStart.addingTimeInterval(-1)
        func isCurrent(_ step: Step) -> Bool { step.created.map { $0 >= start } ?? false }
        // 摘要已写到最后一步，且显示本轮已结束。
        let settled = summary.map { !$0.running && $0.steps == (last?.index ?? -1) + 1 } ?? false
        let live = unfinished.filter(isCurrent)
        let idleSince = last?.ended ?? created ?? modified

        if let step = live.last(where: { $0.status == Self.waitingStatus }) {
            return Activity(state: .waiting, since: step.created, waitingFor: step.type == Self.question ? "question" : "permission")
        }
        if let last, last.index > covered, isCurrent(last) {
            // 以错误结束的一轮，执行记录不含最后的错误步骤。
            if !settled, last.type != Self.errorMessage || last.index != covered + 1 {
                return Activity(state: .busy, since: [firstUncovered, lastRequest, last].compactMap { $0 }.first(where: isCurrent)?.created)
            }
        }
        // 后台任务的种类很多，步骤中未必都有记录，因此同时参照摘要。
        let unsettled = settled && summary?.unsettled == true && summary?.modified.map { $0 >= start } ?? false
        let commands = max(live.filter { $0.index <= covered || $0.taskMoved }.count, unsettled ? summary?.backgroundTasks ?? 0 : 0)
        return Activity(state: commands > 0 || unsettled ? .background : .idle, since: idleSince, commands: commands)
    }
}

/// 会话名称取自标题或首条消息；后者可能很长，也可能带有程序附加的标记。
enum SessionTitle {
    static func clean(_ raw: String) -> String? {
        var text = raw[...]
        if let open = text.range(of: "<USER_REQUEST>") {
            text = text[open.upperBound...]
            if let close = text.range(of: "</USER_REQUEST>") { text = text[..<close.lowerBound] }
        }
        let line = text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.first { !$0.isEmpty }
        guard let line else { return nil }
        return line.count > 80 ? line.prefix(80) + "…" : line
    }
}

extension Date {
    /// 2026-12-22T12:36:01.295Z 或 2026-12-22 12:36:01.295357+00:00。记录中的时间一律为 UTC 或带有时差。
    init?(iso text: String) {
        let bytes = Array(text.utf8)
        func number(_ range: Range<Int>) -> Int32? {
            guard range.upperBound <= bytes.count else { return nil }
            var value: Int32 = 0
            for byte in bytes[range] {
                guard (48...57).contains(byte) else { return nil }
                value = value * 10 + Int32(byte - 48)
            }
            return value
        }
        guard let year = number(0..<4), year > 1970, let month = number(5..<7), let day = number(8..<10),
              let hour = number(11..<13), let minute = number(14..<16), let second = number(17..<19) else { return nil }
        var parts = tm()
        (parts.tm_year, parts.tm_mon, parts.tm_mday) = (year - 1900, month - 1, day)
        (parts.tm_hour, parts.tm_min, parts.tm_sec) = (hour, minute, second)
        var time = Double(timegm(&parts))
        var at = 19
        if at < bytes.count, bytes[at] == 46 {
            var scale = 0.1
            at += 1
            while at < bytes.count, (48...57).contains(bytes[at]) {
                time += Double(bytes[at] - 48) * scale
                scale /= 10
                at += 1
            }
        }
        if at < bytes.count, bytes[at] == 43 || bytes[at] == 45, let hours = number((at + 1)..<(at + 3)) {
            let minutes = number((at + 4)..<(at + 6)) ?? 0
            time -= Double(hours * 3600 + minutes * 60) * (bytes[at] == 43 ? 1 : -1)
        }
        self.init(timeIntervalSince1970: time)
    }
}
