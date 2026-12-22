import Foundation
@testable import SessionHelper

/// 在临时目录中搭出 Antigravity 的对话数据库，由子进程持有相应文件，核对扫描结果。
func testAntigravity() {
    let home = root + "/gemini/antigravity-cli"
    let source = AntigravitySource(processes: heldProcesses)
    func find(_ id: String) -> SessionInfo? { source.sessions(now: Date()).first { $0.id == id } }
    func conversation(_ n: Int) -> String { String(format: "00000000-0000-4000-8000-%012d", n) }
    func path(_ n: Int, _ root: String? = nil) -> String { "\(root ?? home)/conversations/\(conversation(n)).db" }
    func lock(_ n: Int) -> String { "\(home)/presence/\(conversation(n)).lock" }

    // protobuf 编码；字段编号与程序内嵌的定义一致。
    func varint(_ value: Int) -> [UInt8] { value < 128 ? [UInt8(value)] : [UInt8(value & 127 | 128)] + varint(value >> 7) }
    func field(_ number: Int, _ value: Int) -> [UInt8] { varint(number << 3) + varint(value) }
    func field(_ number: Int, _ value: [UInt8]) -> [UInt8] { varint(number << 3 | 2) + varint(value.count) + value }
    func field(_ number: Int, _ value: String) -> [UInt8] { field(number, Array(value.utf8)) }
    func hex(_ bytes: [UInt8]) -> String { "x'" + bytes.map { String(format: "%02x", $0) }.joined() + "'" }
    func time(_ offset: Double) -> [UInt8] { field(1, Int(Date().timeIntervalSince1970 + offset)) }
    func planner(_ number: Int, _ name: String) -> [UInt8] { field(1, number) + field(28, name) }

    let schema = """
        CREATE TABLE trajectory_meta (trajectory_id text, cascade_id text, trajectory_type integer, source integer, PRIMARY KEY (trajectory_id));
        CREATE TABLE steps (idx integer, step_type integer, status integer, has_subtrajectory numeric, metadata blob, error_details blob, permissions blob, task_details blob, render_info blob, step_payload blob, step_format integer, PRIMARY KEY (idx));
        CREATE TABLE gen_metadata (idx integer, data blob, size integer, PRIMARY KEY (idx));
        CREATE TABLE executor_metadata (idx integer, data blob, PRIMARY KEY (idx));
        CREATE TABLE trajectory_metadata_blob (id text, data blob, PRIMARY KEY (id));
        """
    func create(_ n: Int, parent: Int? = nil, role: String? = nil, type: Int = 4, at root: String? = nil) {
        var record = field(2, time(-1)) + field(7, "file:///demo/workspace")
        if let parent { record += field(5, conversation(parent)) + field(8, field(1, "self") + field(2, role ?? "") + field(7, 1532)) }
        database(path(n, root), schema + "INSERT INTO trajectory_meta VALUES ('t', 'c', \(type), 17); INSERT INTO trajectory_metadata_blob VALUES ('main', \(hex(record)));")
    }
    /// kind：14 提问，15 回复，17 错误，132 工具，138 提问用户；status：2 执行中，3 完成，6 已取消，8 生成中，9 等待用户。
    /// 时间默认略晚于现在：数据库往往先于持有它的进程建立，而早于进程启动的步骤不予采信。
    func step(_ index: Int, _ kind: Int, _ status: Int, model: Int? = nil, _ offset: Double = 60, moved: Bool = false, requested: Int? = nil) -> String {
        let metadata = field(1, time(offset)) + field(8, time(offset)) + (model.map { field(11, $0) } ?? [])
        let task = moved ? hex(field(1, "task") + field(8, time(offset))) : "NULL"
        let payload = requested.map { hex(field(19, field(12, field(1, field(1, $0))))) } ?? "NULL"
        return "INSERT OR REPLACE INTO steps VALUES (\(index), \(kind), \(status), 0, \(hex(metadata)), NULL, NULL, \(task), NULL, \(payload), 0);"
    }
    func execution(_ index: Int, last: Int, reason: Int = 4, _ config: [UInt8] = []) -> String {
        "INSERT INTO executor_metadata VALUES (\(index), \(hex(field(1, reason) + field(3, last) + (config.isEmpty ? [] : field(10, field(1, config))))));"
    }
    func change(_ n: Int, _ sql: String) { database(path(n), sql) }

    let summaries = home + "/conversation_summaries.db"
    database(summaries, "CREATE TABLE conversation_summaries (conversation_id text, title text, preview text, step_count integer, last_modified_time datetime, workspace_uris text, status text, agent_name text, parent_conversation_id text, nesting_depth integer, not_fully_idle numeric, killed numeric, raw_summary blob, PRIMARY KEY (conversation_id));")
    func summary(_ n: Int, title: String = "", preview: String = "", steps: Int = 0, status: String = "IDLE", parent: Int? = nil, unsettled: Int = 0, killed: Int = 0) {
        let stamp = ISO8601DateFormatter().string(from: Date().addingTimeInterval(60))
        database(summaries, "INSERT OR REPLACE INTO conversation_summaries VALUES ('\(conversation(n))', '\(title)', '\(preview)', \(steps), '\(stamp)', '[\"file:///demo/space\"]', 'CASCADE_RUN_STATUS_\(status)', '\(parent == nil ? "" : "self")', '\(parent.map(conversation) ?? "")', \(parent == nil ? 0 : 1), \(unsettled), \(killed), NULL);")
    }
    for n in 1...9 { write(lock(n), "") }

    // 一轮的开始与结束
    create(1)
    var holder = hold([lock(1)])
    check(find(conversation(1))?.state == .idle && find(conversation(1))?.name == "workspace", "Antigravity：新对话为空闲，名称取自文件夹")
    change(1, step(0, 14, 3, requested: 1532))
    check(find(conversation(1))?.state == .busy, "Antigravity：提问之后运行中")
    check(find(conversation(1))?.use == ModelUse(), "Antigravity：尚不知道编号对应的模型")
    change(1, step(1, 15, 8, model: 1532))
    // 生成记录中，全部上下文排在配置之前。
    let context = field(1, field(1, String(repeating: "x", count: 200_000)))
    change(1, "INSERT INTO gen_metadata VALUES (0, \(hex(context + field(3, planner(1532, "gemini-4-neon-high")))), 0);")
    check(find(conversation(1))?.use == ModelUse(model: "gemini-4-neon", effort: "high"), "Antigravity：模型与 effort 取自生成记录")
    change(1, step(1, 15, 3, model: 1532) + step(2, 132, 9))
    check(find(conversation(1))?.state == .waiting && find(conversation(1))?.waitingReason == "请求授权", "Antigravity：等待批准")
    change(1, step(2, 138, 9))
    check(find(conversation(1))?.waitingReason == "有提问等待回答", "Antigravity：向用户提问")
    change(1, step(2, 132, 3) + step(3, 15, 3, model: 1532) + execution(0, last: 3))
    check(find(conversation(1))?.state == .idle, "Antigravity：一轮结束后为空闲")
    change(1, step(4, 14, 3) + step(5, 132, 6) + execution(1, last: 5, reason: 2))
    check(find(conversation(1))?.state == .idle, "Antigravity：由用户中止")
    change(1, step(6, 14, 3) + step(7, 15, 3) + step(8, 17, 3) + execution(2, last: 7, reason: 1))
    check(find(conversation(1))?.state == .idle, "Antigravity：以错误结束")
    change(1, step(9, 14, 3, requested: 1533) + execution(3, last: 8, planner(1532, "gemini-4-neon-high")))
    summary(1, steps: 9)
    check(find(conversation(1))?.state == .busy, "Antigravity：摘要尚未更新时以步骤为准")
    summary(1, title: "图表配色", preview: "<USER_REQUEST>\n正文\n</USER_REQUEST>", steps: 10)
    check(find(conversation(1))?.state == .idle && find(conversation(1))?.name == "图表配色", "Antigravity：摘要已涵盖全部步骤且为空闲")
    summary(1, preview: "<USER_REQUEST>\n正文\n</USER_REQUEST>", steps: 10)
    check(find(conversation(1))?.name == "正文", "Antigravity：没有标题时取首条消息")
    release(holder)
    check(source.sessions(now: Date()).isEmpty, "Antigravity：进程退出后对话不再显示")

    // 首次生成之前，从其他对话得知编号对应的名称
    create(2)
    change(2, step(0, 14, 3, requested: 1532))
    holder = hold([lock(2)])
    let other = AntigravitySource(processes: heldProcesses)
    check(other.sessions(now: Date()).first?.use == ModelUse(model: "gemini-4-neon", effort: "high"), "Antigravity：编号对应的模型取自其他对话")
    check(AntigravitySource.split("claude-opus-5-5-xhigh") == ModelUse(model: "claude-opus-5-5", effort: "xhigh") && AntigravitySource.split("gemini-pro-orchestrator").effort == nil, "Antigravity：从模型名称中分出 effort")

    // 后台命令
    change(2, step(1, 15, 3) + step(2, 132, 2, moved: true) + step(3, 15, 3) + execution(0, last: 3))
    check(find(conversation(2))?.state == .background && find(conversation(2))?.commands == 1, "Antigravity：回复结束后仍有后台命令")
    change(2, step(2, 132, 3))
    check(find(conversation(2))?.state == .idle, "Antigravity：后台命令结束")
    summary(2, steps: 4, unsettled: 1)
    check(find(conversation(2))?.state == .background, "Antigravity：摘要表明仍有后台任务")
    summary(2, steps: 3, unsettled: 1)
    check(find(conversation(2))?.state == .idle, "Antigravity：摘要落后于步骤时不采用")
    release(holder)

    // 异常退出后再次打开
    create(3)
    change(3, step(0, 14, 3, -3600) + step(1, 132, 2, -3600) + step(2, 132, 9, -3600))
    summary(3, steps: 3, status: "RUNNING", unsettled: 1)
    holder = hold([lock(3)])
    check(find(conversation(3))?.state == .idle, "Antigravity：上个进程遗留的步骤不算运行中")
    change(3, step(3, 14, 3))
    check(find(conversation(3))?.state == .busy, "Antigravity：其后的新一轮照常识别")
    release(holder)

    // 子代理
    create(4)
    change(4, step(0, 14, 3) + step(1, 15, 3) + execution(0, last: 1, planner(1532, "gemini-4-neon-high")))
    create(20, parent: 4, role: "核对链接")
    change(20, step(0, 101, 3) + step(1, 15, 8, model: 1532))
    create(21, parent: 20, role: "下级")
    change(21, step(0, 101, 3) + step(1, 15, 3, model: 1532) + execution(0, last: 1))
    create(22, parent: 4, role: "已终止")
    change(22, step(0, 101, 3) + step(1, 15, 8))
    summary(4, steps: 2, unsettled: 1)
    summary(20, status: "RUNNING", parent: 4, unsettled: 1)
    summary(21, status: "RUNNING", parent: 20, unsettled: 1)
    summary(22, status: "RUNNING", parent: 4, unsettled: 1, killed: 1)
    holder = hold([lock(4), path(20)])
    let main = find(conversation(4))
    check(main?.state == .background && main?.agents.map(\.title) == ["核对链接"], "Antigravity：只列出运行中的子代理，上级为后台运行")
    check(main?.agents.first?.use == ModelUse(model: "gemini-4-neon", effort: "high") && main?.agents.first?.type == "self", "Antigravity：子代理的模型与类型")
    change(21, step(2, 101, 3))
    check(find(conversation(4))?.agents.map(\.depth) == [0, 1], "Antigravity：下级代理紧随上级")
    change(20, step(1, 15, 3) + execution(0, last: 1))
    check(find(conversation(4))?.agents.map(\.id) == [conversation(20), conversation(21)], "Antigravity：等待下级的子代理继续保留")
    change(21, step(2, 132, 9))
    check(find(conversation(4))?.state == .waiting, "Antigravity：子代理等待批准时上级也算等待")
    release(holder)

    // 对方正在写入
    create(5)
    change(5, "PRAGMA journal_mode = WAL;" + step(0, 14, 3))
    let writer = Process(), input = Pipe()
    writer.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
    writer.arguments = [path(5)]
    (writer.standardInput, writer.standardOutput) = (input, FileHandle.nullDevice)
    try! writer.run()
    func send(_ sql: String) { input.fileHandleForWriting.write(Data((sql + "\n").utf8)); usleep(150_000) }
    send(step(1, 15, 8))
    holder = hold([lock(5)])
    check(find(conversation(5))?.state == .busy, "Antigravity：读取尚未并入的日志")
    let folder = (path(5) as NSString).deletingLastPathComponent
    func contents() -> [String: Data] { Dictionary(uniqueKeysWithValues: Files.names(in: folder).filter { $0.contains(conversation(5)) }.map { ($0, fm.contents(atPath: "\(folder)/\($0)") ?? Data()) }) }
    let before = contents()
    for _ in 0..<3 { _ = SQLiteReader(path(5))?.rows("SELECT count(*) FROM steps") }
    check(before.count == 3 && contents() == before, "Antigravity：读取不改动数据库及其日志")
    send("BEGIN IMMEDIATE;" + step(1, 15, 3) + execution(0, last: 1))
    check(find(conversation(5))?.state == .busy, "Antigravity：未提交的内容不生效，也不受其阻塞")
    send("COMMIT;")
    check(find(conversation(5))?.state == .idle, "Antigravity：提交后更新")
    send(step(2, 14, 3))
    writer.terminate()
    writer.waitUntilExit()
    let log = path(5) + "-wal", size = FileStamp(log)?.size
    check(AntigravitySource(processes: heldProcesses).sessions(now: Date()).first?.state == .busy && size ?? 0 > 0 && FileStamp(log)?.size == size, "Antigravity：异常退出后遗留的日志照常读取，且原样保留")

    // 正常关闭后只剩数据库文件
    _ = change(5, "PRAGMA wal_checkpoint(TRUNCATE);")
    for suffix in ["-wal", "-shm"] { try? fm.removeItem(atPath: path(5) + suffix) }
    check(SQLiteReader(path(5))?.rows("SELECT count(*) FROM steps")?.first?.first?.int ?? 0 > 0 && contents().count == 1, "Antigravity：读取已关闭的数据库，不在其文件夹中留下文件")

    // 数据库损坏或被删除
    for suffix in ["-wal", "-shm"] { try? fm.removeItem(atPath: path(5) + suffix) }
    try? fm.removeItem(atPath: path(5))
    check(find(conversation(5)) == nil, "Antigravity：数据库已删除的对话不显示")
    write(path(5), "尚未写完的数据库")
    check(find(conversation(5))?.state == .idle, "Antigravity：无法读取的数据库不影响扫描")
    release(holder)

    // 旁边另开的提问，以及没有 presence 文件夹的旧版本
    create(6, type: 22)
    let ide = root + "/gemini/antigravity-ide"
    create(7, at: ide)
    holder = hold([lock(6), path(7, ide)])
    check(source.sessions(now: Date()).map(\.id) == [conversation(7)], "Antigravity：不显示附带的提问；旧版本以打开着的数据库为准")
    release(holder)
    holder = hold([lock(1)], mode: "<")
    check(source.sessions(now: Date()).isEmpty, "Antigravity：仅监视变化的进程不代表对话打开着")
    release(holder)
}
