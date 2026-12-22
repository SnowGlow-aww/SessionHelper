import Foundation

/// 虚构的占用数据，用于界面截图与测试。
@MainActor
enum DemoPerformance {
    static func model(_ settings: SettingsStore) -> PerformanceModel {
        func process(_ pid: Int32, _ name: String, _ cpu: Double, _ mb: UInt64, _ gpu: Double = 0, command: Bool = true, paused: Bool = false) -> ProcessUsage {
            ProcessUsage(pid: pid, name: name, cpu: cpu, memory: mb << 20, gpu: gpu, started: UInt64(pid), isCommand: command, paused: paused)
        }
        func row(_ pid: Int32, _ name: String, _ tool: Tool, _ processes: [ProcessUsage]) -> PerformanceModel.Row {
            .init(id: pid, name: name, tool: tool, usage: GroupUsage(cpu: processes.reduce(0) { $0 + $1.cpu }, memory: processes.reduce(0) { $0 + $1.memory },
                                                                     gpu: processes.reduce(0) { $0 + $1.gpu }, processes: processes))
        }
        let model = PerformanceModel(settings: settings, rows: [
            row(4101, L("重构登录流程"), .claude, [process(4210, "swift-frontend", 412, 1_840), process(4211, "swift-build", 23, 310), process(4101, "claude", 6, 420, command: false), process(4120, "node", 0.2, 68, command: false)]),
            row(4102, L("文档站改版"), .claude, [process(4305, "node", 0, 5_900, paused: true), process(4102, "claude", 2, 390, command: false)]),
            row(4103, L("修复分页边界"), .codex, [process(4103, "codex", 1, 260, command: false)]),
            row(4104, L("图表配色方案"), .antigravity, [process(4410, "python3.13", 88, 2_300, 46), process(4104, "agy", 4, 310, command: false)]),
        ], interventions: [
            Intervention(date: Date(timeIntervalSinceNow: -240), kind: .pause, session: L("文档站改版"), process: "node", pids: [4305], starts: [4305], memory: 5_900 << 20,
                         reason: Recorded.L("系统内存吃紧，且该进程的内存持续增长"), automatic: true),
        ], paused: [
            .init(date: Date(timeIntervalSinceNow: -240), keys: [ProcessKey(pid: 4305, started: 4305)], session: L("文档站改版"), process: "node", memory: 5_900 << 20,
                  reason: Recorded.L("系统内存吃紧，且该进程的内存持续增长"), automatic: true, remindedAt: Date()),
        ])
        model.expanded = [4102]
        return model
    }
}
