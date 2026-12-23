import Foundation

/// 读取 Claude Code 写在本机的记录，得出当前各会话及其子代理、workflow 的状态。全程只读。
///
/// 数据来源（~/.claude）：
///   sessions/<pid>.json                                        存活的会话进程：名称、忙闲状态（只反映回复是否在进行）
///   projects/<项目>/<会话>.jsonl                                对话记录
///   projects/<项目>/<会话>/subagents/agent-*.{meta.json,jsonl}   Agent 工具启动的子代理
///   projects/<项目>/<会话>/subagents/workflows/<运行>/           workflow 的 journal 与各代理记录
///   projects/<项目>/<会话>/workflows/<运行>.json                 workflow 结束时才写入
/// 桌面版另在 Application Support/Claude/claude-code-sessions 中记录会话当前的模型与 effort；云端会话的名称与状态见 DesktopCache。
/// 后台命令不写入以上记录，由会话进程的子进程得出。
final class ClaudeSource: SessionSource {
    private let claude: String
    private let desktop: String
    private let cache: DesktopCache

    private var projectFolders: [String: String] = [:]
    private var desktopRecords: [String: String] = [:]
    private var jsonCache: [String: (FileStamp, [String: Any])] = [:]
    private var services: [Int32: (at: TimeInterval, value: Bool)] = [:]
    private var listings: [String: (modified: Date, names: [String], done: Set<String>)] = [:]
    private var tails: [String: TranscriptTail] = [:]
    private var journals: [String: Journal] = [:]
    private var workflowNames: [String: String] = [:]
    private var nameAttempts: [String: Int] = [:]
    /// 子进程是否为会话执行的命令；键含启动时间，进程号重新使用时不会混淆。
    private var commandProcesses: [String: Bool] = [:]
    /// 本轮用到的缓存键；未用到的在扫描结束时清除。
    private var touched: Set<String> = []

    init(claude: String, desktop: String) {
        self.claude = claude
        self.desktop = desktop
        cache = DesktopCache(folder: (desktop as NSString).deletingLastPathComponent)
    }

    /// folder 为空时使用 CLAUDE_CONFIG_DIR 或 ~/.claude。
    convenience init(folder: String? = nil) {
        let env = ProcessInfo.processInfo.environment
        let home = NSHomeDirectory()
        self.init(claude: folder ?? env["SESSIONHELPER_CLAUDE_DIR"] ?? env["CLAUDE_CONFIG_DIR"] ?? home + "/.claude",
                  desktop: env["SESSIONHELPER_DESKTOP_DIR"] ?? home + "/Library/Application Support/Claude/claude-code-sessions")
    }

    func sessions(now: Date) -> [SessionInfo] {
        touched = []
        let folder = claude + "/sessions"
        var sessions: [String: SessionInfo] = [:]
        for name in Files.names(in: folder) where name.hasSuffix(".json") {
            guard let record = cachedJSON(folder + "/" + name), let info = session(record, now: now) else { continue }
            // 同一会话偶尔会短暂留下两份记录，保留状态较新的一份。
            if let other = sessions[info.id], (other.stateSince ?? .distantPast) > (info.stateSince ?? .distantPast) { continue }
            sessions[info.id] = info
        }
        jsonCache = jsonCache.filter { touched.contains($0.key) }
        tails = tails.filter { touched.contains($0.key) }
        journals = journals.filter { touched.contains($0.key) }
        commandProcesses = commandProcesses.filter { touched.contains($0.key) }
        listings = listings.filter { touched.contains($0.key) }
        if services.count > 100 { services = [:] }
        return Array(sessions.values)
    }

    // MARK: 会话

    private func session(_ record: [String: Any], now: Date) -> SessionInfo? {
        guard let id = record["sessionId"] as? String,
              let pid = (record["pid"] as? NSNumber)?.int32Value,
              let processStart = Processes.startTime(of: pid) else { return nil }
        // 进程号可能已被其他程序重新使用：那样的进程启动时间晚于记录。
        if let recorded = Date(milliseconds: record["startedAt"]), processStart > recorded.addingTimeInterval(5) { return nil }

        let project = projectFolder(of: id)
        let desktopRecord = (record["hostSessionId"] as? String).flatMap(desktopRecord)
        var use = ModelUse(model: desktopRecord?["model"] as? String, effort: desktopRecord?["effort"] as? String)
        if use.model == nil || use.effort == nil, let project {
            let path = "\(project)/\(id).jsonl"
            if let stamp = FileStamp(path) {
                let actual = tail(path, stamp).use
                use = ModelUse(model: use.model ?? actual.model, effort: use.effort ?? actual.effort)
            }
        }

        var workflows: [WorkflowInfo] = []
        var agents: [AgentInfo] = []
        if let project {
            let base = "\(project)/\(id)"
            workflows = self.workflows(base: base, transcript: "\(project)/\(id).jsonl", since: processStart, now: now)
            agents = subagents(base: base, since: processStart, now: now)
        }

        let state: SessionState
        var commands = 0, services = 0
        switch record["status"] as? String {
        case "busy": state = .busy
        case "waiting": state = .waiting
        case "idle", nil:
            // 代理执行的命令同样是会话进程的子进程，无法与会话自己的后台命令区分，因此有代理运行时不计。
            let running = workflows.isEmpty && agents.isEmpty ? runningCommands(of: pid) : []
            (commands, services) = (running.count, running.filter(isService).count)
            state = workflows.isEmpty && agents.isEmpty && commands == 0 ? .idle : .background
        case let raw?: state = .other(raw)
        }
        let settings = desktopRecord?["sessionSettings"] as? [String: Any]
        let title = (record["name"] as? String) ?? (desktopRecord?["title"] as? String)
        let folderName = (record["cwd"] as? String).map { ($0 as NSString).lastPathComponent }
        return SessionInfo(
            id: id, tool: .claude, pid: pid,
            name: title.flatMap { $0.isEmpty ? nil : $0 } ?? folderName ?? Recorded.L("未命名会话"),
            state: state,
            stateSince: Date(milliseconds: record["statusUpdatedAt"]) ?? Date(milliseconds: record["startedAt"]),
            use: use,
            ultracode: settings?["ultracode"] as? Bool ?? false,
            commands: commands, services: services,
            waitingFor: record["waitingFor"] as? String,
            link: (record["hostSessionId"] as? String).flatMap { URL(string: "claude://claude.ai/epitaxy/\($0)") },
            cloud: cloudTasks(desktopRecord, now: now),
            workflows: workflows, agents: agents)
    }

    /// 记录中是派出时的标题；现在的名称与状态以桌面应用的缓存为准。已归档的不再列出。
    private func cloudTasks(_ record: [String: Any]?, now: Date) -> [CloudTask] {
        guard let tasks = record?["cloudSpawnedTasks"] as? [[String: Any]], !tasks.isEmpty else { return [] }
        let current = cache.entries(now: now)
        // 缓存只含最近更新的数十个会话。较早派出而已不在其中的，早已结束；最近派出的可能尚未写入，仍然列出
        let seen = tasks.lastIndex { ($0["sessionId"] as? String).map { current[$0]?.state != nil || current[$0]?.archived == true } ?? false } ?? 0
        return tasks.enumerated().compactMap { index, task in
            if index < seen, let id = task["sessionId"] as? String, current[id] == nil { return nil }
            guard let id = task["sessionId"] as? String, id.hasPrefix("session_"), id.allSatisfy({ $0.isLetter || $0.isNumber || $0 == "_" }), current[id]?.archived != true else { return nil }
            return CloudTask(id: id, title: current[id]?.title ?? task["title"] as? String ?? Recorded.L("云端会话"), state: current[id]?.state)
        }
    }

    /// 会话执行的命令都会先载入 shell-snapshots 中的环境快照，据此与 MCP 服务等其他子进程区分。
    private func runningCommands(of pid: Int32) -> [Int32] {
        Processes.children(of: pid).filter { child in
            guard let started = Processes.startTime(of: child) else { return false }
            let key = "command:\(child):\(started.timeIntervalSince1970)"
            touched.insert(key)
            if let known = commandProcesses[key] { return known }
            let found = ProcessSampler.isCommand(child)
            commandProcesses[key] = found
            return found
        }
    }

    /// 命令或其下级进程正在监听端口。查询较慢，每条命令每 20 秒至多一次。
    private func isService(_ command: Int32) -> Bool {
        let now = ProcessInfo.processInfo.systemUptime
        if let known = services[command], now - known.at < 20 { return known.value }
        var queue = [command], index = 0
        while index < queue.count, queue.count < 200 {
            queue += Processes.children(of: queue[index])
            index += 1
        }
        let value = queue.contains(where: ProcessSampler.listens)
        services[command] = (now, value)
        return value
    }

    private func projectFolder(of session: String) -> String? {
        if let known = projectFolders[session], FileStamp("\(known)/\(session).jsonl") != nil { return known }
        let root = claude + "/projects"
        let found = Files.names(in: root).map { "\(root)/\($0)" }.first { FileStamp("\($0)/\(session).jsonl") != nil }
        projectFolders[session] = found
        return found
    }

    private func desktopRecord(_ host: String) -> [String: Any]? {
        if let known = desktopRecords[host], let record = cachedJSON(known) { return record }
        for account in Files.names(in: desktop) {
            for organisation in Files.names(in: "\(desktop)/\(account)") {
                let path = "\(desktop)/\(account)/\(organisation)/\(host).json"
                if let record = cachedJSON(path) {
                    desktopRecords[host] = path
                    return record
                }
            }
        }
        return nil
    }

    // MARK: 子代理

    private func subagents(base: String, since processStart: Date, now: Date) -> [AgentInfo] {
        let folder = base + "/subagents"
        var found: [AgentInfo] = []
        var ended: Set<String> = []
        for name in listing(folder) where name.hasPrefix("agent-") && name.hasSuffix(".meta.json") && listings[folder]?.done.contains(name) != true {
            let id = String(name.dropFirst("agent-".count).dropLast(".meta.json".count))
            let metaPath = "\(folder)/\(name)", logPath = "\(folder)/agent-\(id).jsonl"
            let log = FileStamp(logPath)
            // 会话进程启动之前就停止写入的代理，已随上一个进程结束。
            guard let latest = log?.modified ?? FileStamp(metaPath)?.modified, latest >= processStart,
                  let meta = cachedJSON(metaPath) else { continue }
            if meta["finished"] as? Bool == true || meta["stoppedByUser"] as? Bool == true {
                listings[folder]?.done.insert(name)
                continue
            }
            let tail = log.map { self.tail(logPath, $0) }
            if tail?.interrupted == true || tail?.failed == true { continue }
            // 个别版本不写 finished 标记：回复已正常结束且不再写入，即视为完成。
            if tail?.ended == true, now.timeIntervalSince(latest) > 20 { ended.insert(id) }
            var info = agent(id: id, meta: meta, tail: tail, log: log)
            info.parentID = meta["parentAgentId"] as? String
            info.startedAt = [log?.created, Date(milliseconds: meta["revivedAt"])].compactMap { $0 }.max()
            found.append(info)
        }
        // 自身已回复完毕、但仍在等待下级代理的，继续保留。
        var kept = found.filter { !ended.contains($0.id) }
        while let parent = found.first(where: { f in
            ended.contains(f.id) && !kept.contains { $0.id == f.id } && kept.contains { $0.parentID == f.id }
        }) { kept.append(parent) }
        return nested(kept)
    }

    /// 按启动时间排序，下级代理紧随其上级。
    private func nested(_ agents: [AgentInfo]) -> [AgentInfo] {
        let ids = Set(agents.map(\.id))
        let sorted = agents.sorted(by: Self.byStart)
        var result: [AgentInfo] = []
        func add(_ agent: AgentInfo, depth: Int) {
            guard !result.contains(where: { $0.id == agent.id }) else { return }
            var agent = agent
            agent.depth = depth
            result.append(agent)
            for child in sorted where child.parentID == agent.id { add(child, depth: depth + 1) }
        }
        for agent in sorted where agent.parentID.map({ !ids.contains($0) }) ?? true { add(agent, depth: 0) }
        return result
    }

    private static func byStart(_ a: AgentInfo, _ b: AgentInfo) -> Bool {
        let (x, y) = (a.startedAt ?? .distantFuture, b.startedAt ?? .distantFuture)
        return x == y ? a.id < b.id : x < y
    }

    private func agent(id: String, meta: [String: Any]?, tail: TranscriptTail?, log: FileStamp?) -> AgentInfo {
        // 实际请求中的值优先；尚未发出请求时，用启动时指定的值。
        let use = ModelUse(model: tail?.use.model ?? (meta?["model"] as? String).flatMap { $0 == "inherit" ? nil : $0 },
                           effort: tail?.use.effort ?? meta?["effort"] as? String)
        let type = meta?["agentType"] as? String
        let title = (meta?["description"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        return AgentInfo(id: id, title: title ?? type ?? L("代理 \(id.prefix(8))"), type: type,
                         phase: meta?["workflowPhase"] as? String, use: use,
                         startedAt: log?.created, lastActivity: log?.modified)
    }

    // MARK: workflow

    private func workflows(base: String, transcript: String, since processStart: Date, now: Date) -> [WorkflowInfo] {
        let root = base + "/subagents/workflows"
        return listing(root).compactMap { run -> WorkflowInfo? in
            let folder = "\(root)/\(run)"
            guard run.hasPrefix("wf_"), let stamp = FileStamp(folder + "/journal.jsonl"), stamp.modified >= processStart else { return nil }
            // 结果文件在运行结束时写入。之后 journal 又有新内容，说明这次运行已续跑。
            let result = FileStamp("\(base)/workflows/\(run).json")
            if let result, stamp.modified <= result.modified.addingTimeInterval(5) { return nil }

            let journal = journals[folder] ?? Journal()
            journals[folder] = journal
            touched.insert(folder)
            journal.update(folder + "/journal.jsonl", stamp)

            // 续跑前遗留的代理没有结束记录，按创建时间排除。
            let earliest = max(processStart, result?.modified ?? .distantPast)
            var logs: [String: FileStamp] = [:]
            for start in journal.starts {
                if let log = FileStamp("\(folder)/agent-\(start.agentID).jsonl"), log.created >= earliest { logs[start.agentID] = log }
            }
            var agents: [AgentInfo] = [], listed: Set<String> = []
            for start in journal.starts where listed.insert(start.agentID).inserted {
                let path = "\(folder)/agent-\(start.agentID)"
                func info(_ log: FileStamp?, _ tail: TranscriptTail?, _ outcome: AgentInfo.Outcome?) -> AgentInfo {
                    var info = agent(id: start.agentID, meta: cachedJSON(path + ".meta.json"), tail: tail, log: log)
                    if let label = start.label, !label.isEmpty { info.title = label }
                    info.phase = start.phase ?? info.phase
                    info.outcome = outcome
                    info.endedAt = outcome == nil ? nil : log?.modified
                    return info
                }
                if let known = journal.settled[start.agentID] {
                    agents.append(known)
                    continue
                }
                if journal.finished.contains(start.agentID) {
                    let log = FileStamp(path + ".jsonl"), done = info(log, log.map { tail(path + ".jsonl", $0) }, .done)
                    journal.settled[start.agentID] = done
                    agents.append(done)
                    continue
                }
                let failed = journal.failed.contains(start.agentID)
                // 没有记录文件的：首次运行中为刚启动；续跑的运行中、或没有标签的，是上次停止时尚在排队、并未启动的代理。
                if !failed, logs[start.agentID] == nil, result != nil || start.label == nil || FileStamp(path + ".jsonl") != nil { continue }
                let log = logs[start.agentID]
                // 同一步骤已重新启动代理，且本代理在那之前就不再写入：已被取代。
                if let log, journal.starts.contains(where: { other in
                    guard other.key == start.key, other.agentID != start.agentID, let later = logs[other.agentID] else { return false }
                    return later.created > log.created && later.created >= log.modified
                }) { continue }
                let tail = log.map { self.tail(path + ".jsonl", $0) }
                if !failed, tail?.interrupted == true { continue }
                agents.append(info(log, tail, failed ? .failed : tail?.failed == true ? .limited : nil))
            }
            let begun = result == nil ? FileStamp(folder)?.created : logs.values.map(\.created).min()
            return WorkflowInfo(id: run, name: workflowName(run, base: base, transcript: transcript), agents: agents, startedAt: begun)
        }
        .sorted { ($0.startedAt ?? .distantPast, $0.id) < ($1.startedAt ?? .distantPast, $1.id) }
    }

    /// 脚本通常另存为 workflows/scripts/<名称>-<运行>.js；以 scriptPath 启动的没有副本，名称取自对话记录中的启动结果。
    private func workflowName(_ run: String, base: String, transcript: String) -> String {
        if let known = workflowNames[run] { return known }
        let suffix = "-\(run).js"
        var name = Files.names(in: base + "/workflows/scripts").first { $0.hasSuffix(suffix) }.map { String($0.dropLast(suffix.count)) }
        if name == nil { name = Files.json("\(base)/workflows/\(run).json")?["workflowName"] as? String }
        // 刚启动时启动结果可能尚未写入，因此允许重试数次。
        if name == nil, nameAttempts[run, default: 0] < 5 {
            nameAttempts[run, default: 0] += 1
            name = launchedName(run, transcript: transcript)
        }
        if let name { workflowNames[run] = name }
        return name ?? run
    }

    private func launchedName(_ run: String, transcript: String) -> String? {
        guard let stamp = FileStamp(transcript) else { return nil }
        let marker = Data("\"runId\":\"\(run)\"".utf8)
        let chunk: UInt64 = 16 << 20
        var end = stamp.size
        for _ in 0..<8 where end > 0 {
            let start = end > chunk ? end - chunk : 0
            guard let data = Files.read(transcript, from: start, to: end) else { return nil }
            for line in data.split(separator: 0x0A).reversed() where line.range(of: marker) != nil {
                if let result = Files.json(line)?["toolUseResult"] as? [String: Any], let name = result["workflowName"] as? String { return name }
            }
            // 相邻两段重叠 1 MB，避免目标行恰好被切断。
            end = start == 0 ? 0 : start + (1 << 20)
        }
        return nil
    }

    // MARK: 缓存

    /// 文件夹中的名称，没有增减时沿用上次的结果。长会话的代理文件有数百个，每次扫描都列出较慢。
    /// done 为已标明结束的代理，其信息整体替换写入，届时文件夹的修改时间随之改变。
    private func listing(_ folder: String) -> [String] {
        guard let modified = FileStamp(folder)?.modified else { return [] }
        touched.insert(folder)
        if let known = listings[folder], known.modified == modified { return known.names }
        let names = Files.names(in: folder)
        // 刚刚改动过的，同一时刻可能还有后续改动，下次重新列出。
        listings[folder] = (Date().timeIntervalSince(modified) > 1 ? modified : .distantPast, names, [])
        return names
    }

    private func cachedJSON(_ path: String) -> [String: Any]? {
        guard let stamp = FileStamp(path) else { return nil }
        touched.insert(path)
        if let (known, value) = jsonCache[path], known == stamp { return value }
        guard let value = Files.json(path) else { return jsonCache[path]?.1 }
        jsonCache[path] = (stamp, value)
        return value
    }

    private func tail(_ path: String, _ stamp: FileStamp) -> TranscriptTail {
        touched.insert(path)
        let tail = tails[path] ?? TranscriptTail()
        tails[path] = tail
        tail.update(path, stamp)
        return tail
    }
}
