import Foundation
@testable import SessionHelper

// 在临时目录中搭出各种记录，核对扫描结果。用法：./build.sh --test

// 供更新测试使用的假应用
if CommandLine.arguments[0].hasSuffix(".app/Contents/MacOS/SessionHelper") { await runFakeApp(CommandLine.arguments[0]) }
// 发布时以实际的清单与安装包核对：tests --released [网页的输出文件夹]；没有给出文件夹的从公开的地址取得
if let flag = CommandLine.arguments.firstIndex(of: "--released") { await checkReleased(CommandLine.arguments.dropFirst(flag + 1).first) }
// 供进程归属测试使用的下级进程
if CommandLine.arguments.contains("--sleep") { sleep(20); exit(0) }
if let flag = CommandLine.arguments.firstIndex(of: "--spin") {
    // 二十秒内一直占用处理器；给出文件时不断写入
    let file = CommandLine.arguments.dropFirst(flag + 1).first.flatMap { fopen($0, "w") }, end = Date(timeIntervalSinceNow: 20)
    var next = Date()
    while Date() < end {
        guard let file, Date() >= next else { continue }
        fputs(String(repeating: "x", count: 65536), file)
        fflush(file)
        next += 0.1
    }
    exit(0)
}
if let flag = CommandLine.arguments.firstIndex(of: "--host") {
    // 模拟自身又启动会话的脚本：启动一个下级进程，把其进程号写入文件
    let inner = Process()
    inner.executableURL = URL(fileURLWithPath: CommandLine.arguments[0])
    inner.arguments = ["--sleep"]
    try! inner.run()
    try! String(inner.processIdentifier).write(toFile: CommandLine.arguments[flag + 1], atomically: true, encoding: .utf8)
    sleep(20)
    exit(0)
}
if let flag = CommandLine.arguments.firstIndex(of: "--spawn") {
    // 模拟终端应用：在新的进程会话中启动任务，任务的外壳随即退出；把任务的进程号写入文件
    spawnDetached("'\(CommandLine.arguments[0])' --sleep >/dev/null 2>&1 & echo $! > '\(CommandLine.arguments[flag + 1])'")
    sleep(20)
    exit(0)
}
if CommandLine.arguments.contains("--listen") {
    if CommandLine.arguments.contains("--late") { sleep(2) }
    let handle = socket(AF_INET, SOCK_STREAM, 0)
    var address = sockaddr_in()
    address.sin_family = sa_family_t(AF_INET)
    address.sin_addr.s_addr = inet_addr("127.0.0.1")
    _ = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(handle, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) } }
    listen(handle, 1)
    sleep(20)
    exit(0)
}
if CommandLine.arguments.contains("--leak") { leakForever(stubborn: CommandLine.arguments.contains("--stubborn")) }

let root = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())"
let claude = root + "/claude", desktop = root + "/desktop"
let project = claude + "/projects/-demo"
let fm = FileManager.default
var failures = 0

func check(_ condition: Bool, _ what: String, line: Int = #line) {
    if condition { print("通过  \(what)") } else { failures += 1; print("失败  \(what)（第 \(line) 行）") }
}

func write(_ path: String, _ text: String) {
    try! fm.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
    try! text.write(toFile: path, atomically: false, encoding: .utf8)
}

func append(_ path: String, _ text: String) {
    let h = FileHandle(forWritingAtPath: path)!
    h.seekToEndOfFile(); h.write(Data(text.utf8)); try! h.close()
}

/// 设置创建与修改时间（相对现在的秒数）。
func date(_ path: String, created: Double, modified: Double) {
    let now = Date()
    try! fm.setAttributes([.creationDate: now.addingTimeInterval(created), .modificationDate: now.addingTimeInterval(modified)], ofItemAtPath: path)
}

func text(_ object: [String: Any]) -> String {
    String(data: try! JSONSerialization.data(withJSONObject: object, options: [.withoutEscapingSlashes]), encoding: .utf8)! + "\n"
}

func reply(_ model: String, _ effort: String?, stop: String? = "tool_use", content: String = "ok") -> String {
    var row: [String: Any] = ["type": "assistant", "message": ["model": model, "role": "assistant", "stop_reason": stop ?? NSNull(),
                                                                "content": [["type": "text", "text": content]]] as [String: Any]]
    if let effort { row["effort"] = effort }
    return text(row)
}

func request(_ model: String, _ effort: String) -> String {
    text(["type": "api-request", "params": ["model": model, "output_config": ["effort": effort]] as [String: Any]])
}

func user(_ content: String) -> String {
    text(["type": "user", "message": ["role": "user", "content": [["type": "text", "text": content]]] as [String: Any]])
}

func session(_ id: String, pid: Int32 = getpid(), started: Double = 0, status: String = "busy", host: String? = nil, file: String? = nil) {
    var record: [String: Any] = ["sessionId": id, "pid": Int(pid), "name": id, "status": status,
                                 "startedAt": (Date().timeIntervalSince1970 + started) * 1000,
                                 "statusUpdatedAt": Date().timeIntervalSince1970 * 1000]
    if let host { record["hostSessionId"] = host }
    write("\(claude)/sessions/\(file ?? id).json", text(record))
    if !fm.fileExists(atPath: "\(project)/\(id).jsonl") { write("\(project)/\(id).jsonl", reply("claude-opus-5-6", "high")) }
}

func subagent(_ session: String, _ id: String, meta: [String: Any], log: String, created: Double = 0, modified: Double = 0) {
    let base = "\(project)/\(session)/subagents/agent-\(id)"
    write(base + ".meta.json", text(meta))
    write(base + ".jsonl", log)
    date(base + ".jsonl", created: created, modified: modified)
}

func run(_ session: String, _ id: String, journal: [[String: Any]], script: String? = nil) -> String {
    let folder = "\(project)/\(session)/subagents/workflows/\(id)"
    write(folder + "/journal.jsonl", journal.map(text).joined())
    if let script { write("\(project)/\(session)/workflows/scripts/\(script)-\(id).js", "") }
    return folder
}

func started(_ agent: String, _ key: String, _ label: String = "") -> [String: Any] {
    ["type": "started", "agentId": agent, "key": key, "label": label, "phase": "P"]
}

defer { try? fm.removeItem(atPath: root) }
let scanner = Scanner(sources: [ClaudeSource(claude: claude, desktop: desktop)])
func find(_ id: String, now: Date = Date()) -> SessionInfo? { scanner.scan(now: now).sessions.first { $0.id == id } }

func child(_ script: String) -> Process {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/bin/zsh")
    p.arguments = ["-c", script]
    try! p.run()
    return p
}

// 以真实进程核对的部分较慢，在另一进程中与其余部分同时运行
if CommandLine.arguments.contains("--processes") {
    testPerformance()
    testIntervention()
    await updateInstallTests()
    print(failures == 0 ? "全部通过" : "\(failures) 项失败")
    try? fm.removeItem(atPath: root)
    exit(failures == 0 ? 0 : 1)
}

// 会话
session("s1", host: "local_s1")
write("\(desktop)/a/b/local_s1.json", text(["model": "claude-haiku-5-5", "effort": "low", "sessionSettings": ["ultracode": true]]))
check(find("s1")?.use == ModelUse(model: "claude-haiku-5-5", effort: "low"), "桌面版会话采用当前设置")
check(find("s1")?.ultracode == true, "识别 Ultracode")
session("cli")
check(find("cli")?.use == ModelUse(model: "claude-opus-5-6", effort: "high"), "终端会话取自对话记录")
append("\(project)/cli.jsonl", reply("<synthetic>", nil) + reply("claude-sonnet-5-6", "medium"))
check(find("cli")?.use == ModelUse(model: "claude-sonnet-5-6", effort: "medium"), "新增回复后更新，忽略合成回复")
let split = reply("claude-opus-5-6", "max")
append("\(project)/cli.jsonl", String(split.dropLast(20)))
check(find("cli")?.use.effort == "medium", "未写完的一行暂不处理")
append("\(project)/cli.jsonl", String(split.suffix(20)))
check(find("cli")?.use.effort == "max", "该行写完后生效")
append("\(project)/cli.jsonl", user(String(repeating: "图", count: 1_500_000)) + user("\"type\":\"assistant\",\"effort\":\"low\""))
check(Scanner(sources: [ClaudeSource(claude: claude, desktop: desktop)]).scan().sessions.first { $0.id == "cli" }?.use.effort == "max", "末尾有超长行时仍能找到最近的回复，且不受引文干扰")
session("dead", pid: 99_999_999)
check(find("dead") == nil, "进程已退出的会话不显示")
session("reused", started: -3600)
check(find("reused") == nil, "进程号被重新使用的记录不显示")
write("\(claude)/sessions/broken.json", "{\"pid\":")
check(find("s1") != nil, "损坏的记录不影响其他会话")

// 子代理
session("agents", status: "idle")
check(find("agents")?.state == .idle, "没有代理时为空闲")
subagent("agents", "run", meta: ["description": "运行", "model": "opus", "effort": "low"], log: reply("claude-opus-5-6", "xhigh"))
subagent("agents", "new", meta: ["description": "刚启动", "model": "haiku", "effort": "medium"], log: user("任务"))
subagent("agents", "req", meta: ["description": "已请求", "model": "haiku"], log: user("任务") + request("claude-haiku-5-5", "xhigh"))
subagent("agents", "fin", meta: ["description": "完成", "finished": true], log: reply("claude-opus-5-6", "high"))
subagent("agents", "stop", meta: ["description": "停止", "stoppedByUser": true], log: reply("claude-opus-5-6", "high"))
subagent("agents", "int", meta: ["description": "中断"], log: reply("claude-opus-5-6", "high") + user("[Request interrupted by user]"))
subagent("agents", "old", meta: ["description": "上个进程"], log: reply("claude-opus-5-6", "high"), created: -7200, modified: -3600)
subagent("agents", "end", meta: ["description": "无标记结束"], log: reply("claude-opus-5-6", "high", stop: "end_turn"))
subagent("agents", "parent", meta: ["description": "等待下级"], log: reply("claude-opus-5-6", "high", stop: "end_turn"), created: -1)
subagent("agents", "child", meta: ["description": "下级", "parentAgentId": "parent"], log: reply("claude-opus-5-6", "high"))
let later = find("agents", now: Date().addingTimeInterval(60))!
let byID = Dictionary(uniqueKeysWithValues: later.agents.map { ($0.id, $0) })
check(Set(byID.keys) == ["run", "new", "req", "parent", "child"], "只保留仍在运行的子代理：\(byID.keys.sorted())")
check(byID["run"]?.use == ModelUse(model: "claude-opus-5-6", effort: "xhigh"), "以实际请求为准，而非启动参数")
check(byID["new"]?.use == ModelUse(model: "haiku", effort: "medium"), "尚未请求时采用启动参数")
check(byID["req"]?.use == ModelUse(model: "claude-haiku-5-5", effort: "xhigh"), "首个回复之前即可取得请求参数")
check(later.agents.firstIndex { $0.id == "child" } == later.agents.firstIndex { $0.id == "parent" }.map { $0 + 1 } && byID["child"]?.depth == 1, "下级代理紧随上级")
check(later.state == .background, "会话空闲但有代理时为后台运行")
check(find("agents")?.agents.contains { $0.id == "end" } == true, "刚结束一轮时不立即移除")

// 后台命令：会话进程的子进程中，只有载入环境快照的才是命令
session("shell", status: "idle")
let other = child("sleep 30; true")
usleep(200_000)
check(find("shell")?.state == .idle, "其他子进程不算后台命令")
let command = child("source /tmp/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true; sleep 30; true")
usleep(200_000)
check(find("shell")?.state == .background && find("shell")?.commands == 1, "回复结束后仍有后台命令的会话算运行中")
command.terminate(); command.waitUntilExit()
check(find("shell")?.state == .idle, "后台命令结束后恢复空闲")
other.terminate()

let failure = text(["type": "assistant", "isApiErrorMessage": true, "message": ["model": "<synthetic>", "role": "assistant", "content": [Any]()] as [String: Any]])
session("limits")
subagent("limits", "limited", meta: ["description": "达到上限"], log: reply("claude-opus-5-6", "high") + failure)
subagent("limits", "recovered", meta: ["description": "已恢复"], log: reply("claude-opus-5-6", "high") + failure + user("继续"))
check(find("limits")?.agents.map(\.id) == ["recovered"], "因请求出错停下的代理不计，恢复后重新计入")
session("switch")
append("\(project)/switch.jsonl", reply("claude-haiku-4-5", nil))
check(find("switch")?.use == ModelUse(model: "claude-haiku-4-5", effort: nil), "换用不记录 effort 的模型后不沿用旧值")

// workflow
session("flows")
let live = run("flows", "wf_live", journal: [["type": "launched"], started("a", "k1", "甲"), started("b", "k2", "乙"), started("c", "k3"), started("d", "k4"),
                                              ["type": "result", "agentId": "a", "key": "k1"], ["type": "failed", "agentId": "d", "key": "k4"]], script: "demo")
write(live + "/agent-b.jsonl", reply("claude-haiku-5-5", "xhigh"))
func flow(_ id: String) -> WorkflowInfo? { find("flows")?.workflows.first { $0.id == id } }
check(flow("wf_live")?.running.map(\.id) == ["b", "c"], "运行中的 workflow 代理")
check(flow("wf_live")?.name == "demo", "名称取自脚本文件")
check(flow("wf_live")?.finished == 1 && flow("wf_live")?.failed == 1, "完成与失败计数")
check(flow("wf_live")?.agents.map(\.outcome) == [.done, nil, nil, .failed] && flow("wf_live")?.agents.first?.title == "甲", "已结束的代理仍然列出，按启动的次序")
check(flow("wf_live")?.running.first?.title == "乙" && flow("wf_live")?.running.first?.use.effort == "xhigh", "标签与 effort")
append(live + "/journal.jsonl", text(["type": "result", "agentId": "b", "key": "k2"]))
check(flow("wf_live")?.running.map(\.id) == ["c"], "journal 新增内容后更新")
if let done = flow("wf_live")?.agents.first(where: { $0.id == "b" }) {
    check(done.outcome == .done && done.use.effort == "xhigh" && done.endedAt == FileStamp(live + "/agent-b.jsonl")?.modified, "完成的代理保留模型与 effort，结束时间取自其记录")
} else { check(false, "完成的代理仍在其中") }

_ = run("flows", "wf_done", journal: [started("x", "k")])
write("\(project)/flows/workflows/wf_done.json", text(["status": "killed"]))
check(flow("wf_done") == nil, "已结束的 workflow 不显示")

let crashed = run("flows", "wf_crash", journal: [started("x", "k")])
date(crashed + "/journal.jsonl", created: -7200, modified: -3600)
check(flow("wf_crash") == nil, "上个进程遗留的 workflow 不显示")

let resumed = run("flows", "wf_again", journal: [started("old", "k1"), started("gone", "k2"), started("new", "k1")])
for (name, created, modified) in [("old", -900.0, -600.0), ("gone", -900, -600), ("new", 0, 0)] {
    write("\(resumed)/agent-\(name).jsonl", reply("claude-opus-5-6", "xhigh"))
    date("\(resumed)/agent-\(name).jsonl", created: created, modified: modified)
}
write("\(project)/flows/workflows/wf_again.json", text(["status": "killed", "workflowName": "续跑"]))
date("\(project)/flows/workflows/wf_again.json", created: -600, modified: -600)
check(flow("wf_again")?.running.map(\.id) == ["new"], "续跑后排除上次遗留的代理")
check(flow("wf_again")?.name == "续跑", "没有脚本副本时取自上次结果")

let twins = run("flows", "wf_twins", journal: [started("t1", "same"), started("t2", "same"), started("t3", "retry"), started("t4", "retry")])
for name in ["t1", "t2", "t3"] { write("\(twins)/agent-\(name).jsonl", reply("claude-opus-5-6", "xhigh")) }
usleep(50_000)
// t2 启动时 t1 仍在写入，二者并行；t4 在 t3 停止之后才创建，是重试。
append(twins + "/agent-t1.jsonl", reply("claude-opus-5-6", "xhigh"))
write(twins + "/agent-t4.jsonl", reply("claude-opus-5-6", "xhigh"))
check(flow("wf_twins")?.running.map(\.id) == ["t1", "t2", "t4"], "相同步骤并行时都计入，重试后只计新的")

let retried = run("flows", "wf_retry", journal: [started("r1", "k"), started("r2", "k"), ["type": "result", "agentId": "r2", "key": "k"], started("r3", "z")])
write("\(retried)/agent-r1.jsonl", reply("claude-opus-5-6", "xhigh"))
usleep(50_000)
write("\(retried)/agent-r2.jsonl", reply("claude-opus-5-6", "xhigh"))
write("\(retried)/agent-r3.jsonl", reply("claude-opus-5-6", "xhigh") + failure)
check(flow("wf_retry")?.running.isEmpty == true && flow("wf_retry")?.limited == 1, "重试完成后不再计入先前的代理，受限的代理单列")
append(resumed + "/journal.jsonl", text(["type": "started", "agentId": "queued", "key": "q"]))
check(flow("wf_again")?.running.map(\.id) == ["new"], "续跑时不计上次尚未启动的代理")

append("\(project)/flows.jsonl", text(["type": "user", "toolUseResult": ["runId": "wf_path", "workflowName": "按路径启动"]]))
_ = run("flows", "wf_path", journal: [started("x", "k")])
check(flow("wf_path")?.name == "按路径启动", "以 scriptPath 启动时名称取自启动结果")

// 名称与时长
check(ModelName.display("claude-opus-5-6") == "Opus 5.6", "模型名称")
check(ModelName.display("claude-sonnet-4-20250514") == "Sonnet 4", "带日期的模型名称")
check(ModelName.display("claude-opus-5-6[1m]") == "Opus 5.6 1M", "长上下文后缀")
check(ModelName.display("opus") == "Opus" && ModelName.display("glm-5") == "glm-5" && ModelName.display(nil) == "—", "别名、其他模型与空值")
let t = Date()
check(Elapsed.text(from: t.addingTimeInterval(-3720), to: t) == "1 时 2 分" && Elapsed.text(from: t.addingTimeInterval(9), to: t) == "0 秒", "时长")

testCodex()
testAntigravity()
testDesktopCache()
testIcons()
testSettings()
testSelectMenu()
testHiddenSessions()
await phoneTests()
phoneFormTests()
phoneRangeTests()
await pushTests()
await pageTests()
await panelTests()
await updateFeedTests()
testUsageBuckets()
testThemes()
testBackup()
testAlerts()
testWatchdog()
testPauseList()
testLanguage()

print(failures == 0 ? "全部通过" : "\(failures) 项失败")
try? fm.removeItem(atPath: root)
exit(failures == 0 ? 0 : 1)
