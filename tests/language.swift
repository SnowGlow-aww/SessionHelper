import Foundation
@testable import SessionHelper

/// 切换语言：译文的填入、单复数，以及以中文原文保存的记录。
func testLanguage() {
    func english<T>(_ body: () -> T) -> T { Language.$override.withValue(.english, operation: body) }
    let t = Date()
    check(english { [L("\(1) 个 workflow"), L("\(2) 个 workflow"), Elapsed.text(from: t.addingTimeInterval(-4800), to: t)] } == ["1 workflow", "2 workflows", "1h 20m"], "英文的单复数与时长")

    // 每条保存的原文都能找回译文，数字与工具名称代入
    let missing = English.recorded.keys.filter { key in
        let saved = Phrase(key: key, values: key.contains("个会话") ? ["Codex", "3"] : ["15"]).text(in: .chinese), text = english { Recorded.text(saved) }
        return text.contains("{") || text.unicodeScalars.contains { (0x3400...0x9fff).contains($0.value) }
    }
    check(missing.isEmpty, "保存的原文都有译文：\(missing)")
    let reason = Recorded.L("系统内存告急，该进程占用最多") + "；" + Recorded.L("\(60) 秒后结束，可选择继续运行")
    let item = Intervention(date: t, kind: .pause, session: Recorded.L("Codex（3 个会话）"), process: "node", pids: [1, 2], starts: [1, 2], memory: 3, reason: reason, automatic: true)
    check(english { [item.reason, PerformanceFormat.title(item)] } == ["System memory is critical and this process uses the most; it ends in 60 seconds unless you resume it", "Paused node (2 processes) · Codex (3 sessions)"]
          && item.reason == reason && PerformanceFormat.title(item) == "已暂停 node（2 个进程） · Codex（3 个会话）", "干预记录随语言显示")
    let saved = english { try! JSONEncoder().encode(item) }, fields = try! JSONSerialization.jsonObject(with: saved) as! [String: Any]
    check(fields["reason"] as? String == reason && (try? JSONDecoder().decode(Intervention.self, from: saved)) == item, "记录始终以中文原文保存，格式不变")
    check(english { [Recorded.text("修复；重构"), Recorded.text("整理 3 份文档"), Recorded.text("SessionHelper 退出")] } == ["修复；重构", "整理 3 份文档", "Sessions Helper quit"], "其他文字原样显示；更名之前的记录同样能译")

    let unnamed = SessionInfo(id: "x", tool: .codex, pid: 1, name: Recorded.L("未命名会话"), state: .idle, use: ModelUse(), workflows: [], agents: [])
    check(english { unnamed.name == "Untitled session" && AppSettings.matches(unnamed.$name, ["未命名"]) }, "没有名称的会话：显示随语言改变，匹配不变")
}
