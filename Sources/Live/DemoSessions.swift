import Foundation

/// 虚构的会话，用于界面截图与测试；名称取当前语言。
enum DemoSessions {
    static func snapshot(now: Date = Date()) -> Snapshot {
        func use(_ model: String, _ effort: String) -> ModelUse { ModelUse(model: model, effort: effort) }
        func ago(_ minutes: Double) -> Date { now.addingTimeInterval(-minutes * 60) }
        func agent(_ title: String, _ phase: String?, _ u: ModelUse, _ minutes: Double, quiet: Double = 0, parent: String? = nil, depth: Int = 0) -> AgentInfo {
            AgentInfo(id: title, title: title, type: "general-purpose", phase: phase, use: u, startedAt: ago(minutes), lastActivity: ago(quiet), parentID: parent, depth: depth)
        }
        /// 已完成的代理；length 为用时
        func done(_ title: String, _ phase: String, _ u: ModelUse, _ minutes: Double, _ length: Double) -> AgentInfo {
            var info = agent(title, phase, u, minutes, quiet: minutes - length)
            (info.outcome, info.endedAt) = (.done, ago(minutes - length))
            return info
        }
        let opus = use("claude-opus-5-6", "xhigh"), haiku = use("claude-haiku-5-5", "high"), neon = use("gemini-4-neon", "high"), codex = use("gpt-5-codex", "high")
        return Snapshot(sessions: [
            SessionInfo(id: "1", tool: .claude, pid: 4101, name: L("重构登录流程"), state: .busy, stateSince: ago(48), use: opus, ultracode: true, workflows: [
                WorkflowInfo(id: "w1", name: "auth-review", agents: [
                    done(L("审查：令牌签发"), L("审查"), opus, 21, 9), done(L("审查：登录表单"), L("审查"), opus, 21, 7), done(L("审查：错误处理"), L("审查"), opus, 21, 9),
                    agent(L("审查：会话续期"), L("审查"), opus, 12), agent(L("审查：权限边界"), L("审查"), opus, 12),
                    done(L("核实：跳转地址"), L("核实"), haiku, 12, 3), done(L("核实：密码长度"), L("核实"), haiku, 10, 4), done(L("核实：重复提交"), L("核实"), haiku, 9, 5),
                    agent(L("核实：令牌过期"), L("核实"), haiku, 3), agent(L("核实：并发登录"), L("核实"), haiku, 2),
                ], startedAt: ago(21)),
            ], agents: []),
            SessionInfo(id: "2", tool: .claude, pid: 4102, name: L("文档站改版"), state: .background, stateSince: ago(9), use: use("claude-sonnet-5-6", "medium"), ultracode: false, commands: 1, workflows: [], agents: [
                agent(L("整理旧版链接"), nil, haiku, 14), agent(L("核对重定向表"), nil, haiku, 6, parent: L("整理旧版链接"), depth: 1), agent(L("检查示例代码"), nil, opus, 26, quiet: 13),
            ]),
            SessionInfo(id: "3", tool: .codex, pid: 4103, name: L("修复分页边界"), state: .waiting, stateSince: ago(2), use: codex, waitingFor: "permission", workflows: [], agents: []),
            SessionInfo(id: "4", tool: .antigravity, pid: 4104, name: L("图表配色方案"), state: .busy, stateSince: ago(4), use: neon, ultracode: false, workflows: [], agents: [agent(L("收集对比度数据"), nil, neon, 3)]),
            SessionInfo(id: "5", tool: .claude, pid: 4105, name: L("依赖升级"), state: .idle, stateSince: ago(75), use: use("claude-opus-5-6", "high"), ultracode: false, cloud: [
                CloudTask(id: "session_demo1", title: L("依赖升级 Cloud 01"), state: .busy), CloudTask(id: "session_demo2", title: L("依赖升级 Cloud 02"), state: .idle),
            ], workflows: [], agents: []),
        ])
    }
}
