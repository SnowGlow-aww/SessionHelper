import Foundation
@testable import SessionHelper

func testAlerts() {
    let start = Date(timeIntervalSince1970: 1_000_000)
    let tracker = AlertTracker()
    func step(_ state: SessionState?, _ at: TimeInterval, since: TimeInterval = 0, settings: AppSettings = AppSettings(), commands: Int = 0, services: Int = 0, deliver: Bool = true, tracker other: AlertTracker? = nil) -> AlertTracker.Update {
        let sessions = state.map { [SessionInfo(id: "a", tool: .claude, pid: 1, name: "a", state: $0, stateSince: start.addingTimeInterval(since), use: ModelUse(), commands: commands, services: services, workflows: [], agents: [])] } ?? []
        return (other ?? tracker).update(Snapshot(sessions: sessions), settings: settings, now: start.addingTimeInterval(at)) { _ in deliver }
    }
    func finished(_ update: AlertTracker.Update) -> Bool { update.alerts.contains { if case .finished = $0.kind { return true } else { return false } } }

    _ = step(.busy, 0)
    check(step(.waiting, 101, since: 100) == .init(), "刚开始等待时不立即提醒")
    check(step(.waiting, 103, since: 100).alerts.map(\.kind) == [.needsAction], "等待持续片刻后提醒")
    check(step(.waiting, 105, since: 100) == .init(), "同一次等待只提醒一次")
    check(step(.busy, 106, since: 106).resolved == ["a"], "处理后撤回提醒")
    check(step(.waiting, 120, since: 117).alerts.count == 1, "再次等待时重新提醒")
    _ = step(.busy, 121, since: 121)
    check(step(.idle, 200, since: 200) == .init(), "刚空闲时不视为结束")
    check(step(.busy, 204, since: 204) == .init() && step(.idle, 300, since: 300) == .init(), "随即开始新一轮则不提醒")
    let done = step(.idle, 309, since: 300)
    check(done.alerts.map(\.kind) == [.finished(300)], "全部结束后提醒，并给出总时长")
    check(step(.idle, 400, since: 300) == .init(), "结束只提醒一次")
    _ = step(.busy, 500, since: 500); _ = step(.idle, 520, since: 520)
    check(!finished(step(.idle, 530, since: 520)), "运行时长不足时不提醒")
    _ = step(.busy, 600, since: 600); _ = step(.background, 700, since: 650, commands: 1); _ = step(.idle, 710, since: 710)
    check(finished(step(.idle, 719, since: 710)), "后台任务结束后才算运行结束")
    _ = step(.waiting, 800, since: 790)
    check(step(nil, 801) == .init() && step(.waiting, 803, since: 790) == .init(), "记录暂时缺失时，既不撤回也不重复提醒")
    check(step(nil, 804) == .init() && step(nil, 813).resolved == ["a"], "会话关闭后撤回提醒")
    var off = AppSettings(); off.alerts.question = false; off.alerts.permission = false; off.alerts.finished = false
    _ = step(.busy, 900, settings: off)
    check(step(.waiting, 910, since: 900, settings: off).alerts.isEmpty, "关闭后不提醒")
    _ = step(nil, 980, settings: off); _ = step(nil, 989, settings: off)
    var again = AppSettings(); again.alerts.repeatMinutes = 1
    check(step(.waiting, 1000, since: 990, settings: again).alerts.count == 1 && step(.waiting, 1030, since: 990, settings: again).alerts.isEmpty
          && step(.waiting, 1061, since: 990, settings: again).alerts.count == 1, "仍未处理时按设定间隔再次提醒")
    _ = step(nil, 1070, settings: again); _ = step(nil, 1085, settings: again)
    var muted = AppSettings(); muted.alerts.muted = ["A"]
    check(step(.waiting, 1100, since: 1090, settings: muted).alerts.isEmpty, "已静音的会话不提醒")

    var t = AlertTracker()
    _ = step(.waiting, 0, tracker: t)
    check(step(.waiting, 5, tracker: t).alerts.count == 1 && step(.waiting, 12, since: 11, tracker: t) == .init() && step(.waiting, 14, since: 11, tracker: t).alerts.count == 1, "处理后随即再次等待，两次扫描之间没有间隔时，同样再次提醒")
    t = AlertTracker()
    _ = step(.waiting, 0, tracker: t)
    check(step(.waiting, 5, deliver: false, tracker: t) == .init() && step(.waiting, 900, tracker: t).alerts.count == 1, "暂时不能送达的，待可以送达而仍在等待时再提醒")
    t = AlertTracker()
    _ = step(.busy, 0, tracker: t); _ = step(.busy, 600, tracker: t)
    check(step(nil, 602, tracker: t) == .init() && step(nil, 611, tracker: t).alerts.map(\.kind) == [.exited(602)] && step(nil, 700, tracker: t) == .init(), "运行结束后随即退出的会话同样提醒")
    t = AlertTracker()
    _ = step(.busy, 0, tracker: t)
    var hidden = AppSettings(); hidden.sessions.hidden = ["a"]
    check(step(nil, 600, settings: hidden, tracker: t) == .init() && step(nil, 620, settings: hidden, tracker: t) == .init(), "因更改显示范围而消失的会话不算退出")
    t = AlertTracker()
    _ = step(.busy, 0, tracker: t); _ = step(.background, 600, commands: 1, services: 1, tracker: t)
    check(finished(step(.background, 609, commands: 1, services: 1, tracker: t)), "只剩正在监听端口的服务时视为结束")
    t = AlertTracker()
    var eager = AppSettings(); eager.alerts.finishedIgnoresCommands = true
    _ = step(.busy, 0, settings: eager, tracker: t); _ = step(.background, 600, settings: eager, commands: 1, tracker: t)
    check(finished(step(.background, 609, settings: eager, commands: 1, tracker: t)), "可设为不等待后台命令")

    // workflow 与代理
    func ended(_ count: Int, _ outcome: AgentInfo.Outcome) -> [AgentInfo] { (0..<count).map { AgentInfo(id: "\(outcome)\($0)", title: "", use: ModelUse(), outcome: outcome) } }
    let flows = AlertTracker()
    var all = AppSettings(); all.alerts.workflowFinished = true; all.alerts.quiet = true
    func scene(_ at: TimeInterval, running: Int, limited: Int = 0, gone: Bool = false, quiet: TimeInterval = 0) -> [SessionAlert.Kind] {
        let now = start.addingTimeInterval(at)
        let agents = (0..<running).map { AgentInfo(id: "g\($0)", title: "代理\($0)", use: ModelUse(), lastActivity: now.addingTimeInterval(-quiet)) }
        let flow = WorkflowInfo(id: "w", name: "审查", agents: agents + ended(3, .done) + ended(limited, .limited))
        let session = SessionInfo(id: "b", tool: .claude, pid: 1, name: "b", state: .busy, stateSince: start, use: ModelUse(), workflows: gone ? [] : [flow], agents: [])
        return flows.update(Snapshot(sessions: [session]), settings: all, now: now).alerts.map(\.kind)
    }
    check(scene(0, running: 2).isEmpty, "运行中的 workflow 不提醒")
    check(scene(10, running: 0, limited: 2) == [.limited(2)] && scene(20, running: 0, limited: 2).isEmpty, "代理受限时提醒一次")
    check(scene(30, running: 1, quiet: 700) == [.quiet("代理0")] && scene(40, running: 1, quiet: 710).isEmpty, "代理长时间没有输出时提醒一次")
    check(scene(50, running: 0, gone: true) == [.workflowFinished("审查", 4)], "workflow 结束时提醒")

    // 多个 workflow 先后受限
    let several = AlertTracker()
    func limited(_ at: TimeInterval, _ counts: [Int]) -> [SessionAlert.Kind] {
        let list = counts.enumerated().map { WorkflowInfo(id: "w\($0.offset)", name: "w", agents: ended($0.element, .limited)) }
        let session = SessionInfo(id: "c", tool: .claude, pid: 1, name: "c", state: .busy, stateSince: start, use: ModelUse(), workflows: list, agents: [])
        return several.update(Snapshot(sessions: [session]), settings: all, now: start.addingTimeInterval(at)).alerts.map(\.kind)
    }
    check(limited(0, [1, 0]) == [.limited(1)] && limited(10, [2, 0]).isEmpty && limited(20, [2, 3]) == [.limited(3)], "另一个 workflow 受限时再次提醒")
}
