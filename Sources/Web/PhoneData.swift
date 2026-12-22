import Foundation

/// 手机页面所需的数据：会话、性能与用量，均与面板所显示的一致。只读。
@MainActor
final class PhoneData {
    private let settings: SettingsStore
    private let store: UsageStore
    private let monitor: PerformanceModel
    private(set) var snapshot = Snapshot()
    private lazy var model = UsageModel(store: store, compact: true, detached: true)
    private var pending: Task<[String: Any], Never>?
    private var today: (at: Date, revision: Int, text: String)?

    init(settings: SettingsStore, store: UsageStore, monitor: PerformanceModel) {
        (self.settings, self.store, self.monitor) = (settings, store, monitor)
    }

    func receive(_ snapshot: Snapshot) { self.snapshot = snapshot }

    // MARK: 会话

    func sessions() -> [String: Any] {
        let options = settings.value.sessions, now = Date()
        func use(_ use: ModelUse) -> [String: Any] { ["model": use.modelName, "effort": use.effortName] }
        func tally(_ agents: [AgentInfo]) -> [[String: Any]] { UseCount.tally(agents).map { use($0.use).merging(["count": $0.count]) { a, _ in a } } }
        func agent(_ agent: AgentInfo) -> [String: Any] {
            var item = use(agent.use)
            item["title"] = agent.title
            item["depth"] = agent.depth
            item["since"] = agent.startedAt?.timeIntervalSince1970
            item["phase"] = agent.phase
            if options.quietMinutes > 0, let last = agent.lastActivity, now.timeIntervalSince(last) > Double(options.quietMinutes) * 60 { item["quiet"] = Elapsed.text(from: last, to: now) }
            return item
        }
        let shown = snapshot.sessions.filter { options.showIdle || $0.state.isActive }
        return [
            "agents": snapshot.agents.count, "workflows": snapshot.workflowCount, "running": snapshot.runningSessions, "open": snapshot.sessions.count,
            "waiting": snapshot.sessions.filter { $0.state == .waiting }.map(\.name),
            "uses": tally(snapshot.agents),
            "sessions": shown.map { session -> [String: Any] in
                var item = use(session.use)
                item["id"] = session.id
                item["name"] = session.name
                item["tool"] = session.tool == .antigravity ? "agy" : session.tool.rawValue
                item["toolName"] = session.tool.name
                item["state"] = state(session.state)
                item["label"] = session.state == .waiting ? "等待处理" : session.state == .background ? "后台" : session.state.label
                item["since"] = session.stateSince?.timeIntervalSince1970
                item["ultracode"] = session.ultracode
                item["commands"] = session.commands
                if session.state == .waiting { item["reason"] = session.waitingReason }
                item["workflows"] = session.workflows.map { flow in
                    ["id": flow.id, "name": flow.name, "running": flow.running.count, "finished": flow.finished, "failed": flow.failed, "limited": flow.limited,
                     "since": flow.startedAt?.timeIntervalSince1970 as Any? ?? NSNull(), "uses": tally(flow.running), "agents": flow.running.map(agent)] as [String: Any]
                }
                item["agents"] = session.agents.map(agent)
                item["cloud"] = options.showCloud ? session.cloud.map { ["title": $0.title, "link": $0.link?.absoluteString ?? ""] } : []
                return item
            },
        ]
    }

    private func state(_ state: SessionState) -> String {
        switch state {
        case .busy, .other: return "busy"
        case .background: return "background"
        case .waiting: return "waiting"
        case .idle: return "idle"
        }
    }

    // MARK: 性能

    func performance() -> [String: Any] {
        monitor.watchRemotely()
        let latest = monitor.latest, rows = PerformanceModel.sort(latest.rows, by: .cpu), measured = latest.measured, cores = ProcessInfo.processInfo.activeProcessorCount
        func figures(_ cpu: Double, _ memory: UInt64, _ gpu: Double) -> [String: Any] {
            ["cpu": measured ? PerformanceFormat.percent(cpu) : "—", "memory": PerformanceFormat.memory(memory), "gpu": measured ? PerformanceFormat.percent(gpu) : "—"]
        }
        func sum(_ value: (GroupUsage) -> Double) -> Double { rows.reduce(0) { $0 + value($1.usage) } }
        return [
            "total": figures(sum(\.cpu), rows.reduce(0) { $0 + $1.usage.memory }, sum(\.gpu)),
            "full": "满载为 \(cores * 100)%", "free": "系统可用 \(latest.system.freePercent)%",
            "rows": rows.map { row in
                figures(row.usage.cpu, row.usage.memory, row.usage.gpu).merging([
                    "id": row.id, "name": row.name, "tool": row.tool == .antigravity ? "agy" : row.tool.rawValue,
                    "processes": row.usage.processes.prefix(12).map { figures($0.cpu, $0.memory, $0.gpu).merging(["name": $0.name, "pid": $0.pid, "paused": $0.paused]) { a, _ in a } },
                ] as [String: Any]) { a, _ in a }
            },
            "paused": monitor.paused.map { ["name": $0.process, "session": $0.session, "memory": PerformanceFormat.memory($0.memory), "at": $0.date.timeIntervalSince1970, "reason": $0.reason] as [String: Any] },
            "history": monitor.interventions.prefix(20).map { ["title": PerformanceFormat.title($0), "at": $0.date.timeIntervalSince1970, "reason": $0.reason] as [String: Any] },
        ]
    }

    // MARK: 用量

    private static let ranges: [String: UsageRange] = ["today": .today, "week": .week, "month": .month, "all": .all]

    /// 逐个处理：同一时刻只有一组筛选条件。手机已不再等待的，轮到时直接略过。
    func usage(range: String, metric: String) async -> [String: Any] {
        let before = pending
        let task = Task { [weak self] () -> [String: Any] in
            _ = await before?.value
            guard !Task.isCancelled else { return [:] }
            return await self?.read(Self.ranges[range] ?? .today, UsageMetric(rawValue: metric) ?? .tokens) ?? [:]
        }
        pending = task
        return await withTaskCancellationHandler { await task.value } onCancel: { task.cancel() }
    }

    private func read(_ range: UsageRange, _ metric: UsageMetric) async -> [String: Any] {
        if model.range != range { model.range = range }
        if model.metric != metric { model.metric = metric }
        await model.refresh()
        // 读取失败时，模型中仍是上一次的内容，不可当作此次的结果
        if let problem = model.problem { return ["problem": problem] }
        guard let totals = model.detailTotals else { return ["problem": store.problem ?? "暂无用量数据"] }
        let money = store.settings.money, facts = UsageFacts(totals: totals, timing: model.timing("total"), money: money)
        func hex(_ dark: Bool) -> [String] { let theme = settings.value.appearance.current; return (dark ? theme.dark : theme.light).series(dark: dark) }
        let (light, dark) = (hex(false), hex(true))
        func color(_ index: Int) -> [String] { [light[index % light.count], dark[index % dark.count]] }
        let ticks = UsageAxis.ticks(metric, values: model.bars.map { metric.isAdditive ? $0.total * (metric == .cost ? money.rate : 1) : $0.ratio(metric) })
        func speed(_ timing: UsageTiming?) -> String { UsageMetric.speed.value(timing).flatMap { UsageFormat.speed($0) }.map { (timing?.estimated == true ? "≈" : "") + $0 } ?? "—" }
        func first(_ timing: UsageTiming?) -> String { UsageFormat.firstToken(timing?.firstTokenMs.map(Double.init)).map { (timing?.estimated == true ? "≈" : "") + $0 } ?? "—" }
        return [
            "empty": totals.requests == 0, "unit": model.unit,
            "tiles": [
                ["title": "Tokens", "value": facts.value(.tokens), "detail": "输出 \(facts.tokens(totals.output))"], ["title": "费用", "value": facts.value(.cost), "detail": "每次 \(facts.average)"],
                ["title": "请求", "value": facts.value(.requests), "detail": "每次 \(facts.value(.duration))"], ["title": "缓存命中率", "value": facts.value(.hitRate), "detail": "命中 \(facts.tokens(totals.cached))"],
                ["title": "TPS", "value": facts.value(.speed), "detail": "输出速度"], ["title": "TTFT", "value": facts.value(.firstToken), "detail": "首字延迟"],
            ],
            "ticks": ticks.map { ["value": $0, "label": UsageAxis.label($0, metric, money)] },
            "layered": metric.isAdditive,
            "groups": model.groups.enumerated().map { ["name": ModelName.display($0.element), "color": color($0.offset)] as [String: Any] },
            "bars": model.bars.map { bar -> [String: Any] in
                let scale = metric == .cost ? money.rate : 1
                return ["label": bar.label, "title": bar.title, "total": metric.describe(bar, money), "values": metric.isAdditive ? bar.values.map { $0 * scale } : [bar.ratio(metric) ?? 0],
                        "texts": metric.isAdditive ? bar.values.map { metric.short($0, money) } : []]
            },
            "models": model.modelGroups.map { group -> [String: Any] in
                ["id": group.id, "name": ModelName.display(group.model), "tool": group.app, "color": color(model.color(of: group.model)), "tokens": UsageFormat.tokens(group.tokens), "cost": group.unpriced ? "未定价" : money.full(group.cost, digits: 2),
                 "requests": UsageFormat.integer(group.requests), "speed": speed(model.timing("model", group.app, group.model)), "first": first(model.timing("model", group.app, group.model)),
                 "efforts": group.efforts.map { item in
                     ["name": item.effort ?? "未记录 effort", "tokens": UsageFormat.tokens(item.tokens), "cost": item.unpriced ? "未定价" : money.full(item.cost, digits: 2), "requests": UsageFormat.integer(item.requests),
                      "speed": speed(model.timing("effort", item.app, item.model, item.effort ?? "")), "first": first(model.timing("effort", item.app, item.model, item.effort ?? ""))]
                 }]
            },
        ]
    }

    // MARK: 外观

    /// 主题改变后随之改变
    var themeMark: String { String(theme().body.reduce(UInt64(5381)) { $0 &* 33 ^ UInt64($1) }, radix: 36) }

    /// 当前主题的颜色与明暗，与 Mac 上一致。
    func theme() -> WebResponse {
        let appearance = settings.value.appearance, theme = appearance.current
        func rules(_ p: Palette, dark: Bool) -> String {
            [("ground", p.ground), ("surface", p.surface), ("text", p.text), ("secondary", p.secondary), ("tertiary", p.tertiary), ("line", p.line), ("selection", p.selection), ("accent", p.accent),
             ("accent-text", p.accentText), ("running", p.running), ("background", p.background), ("waiting", p.waiting), ("idle", p.idle)].map { name, hex in
                // 主题可自由填写，写入样式表之前一律重新生成
                let c = Colors.components(hex) ?? (0.5, 0.5, 0.5, 1)
                return "--\(name):\(Colors.hex((c.r, c.g, c.b), alpha: c.a));"
            }.joined()
                + "--dark:\(dark ? 1 : 0);color-scheme:\(dark ? "dark" : "light");"
        }
        let light = rules(theme.light, dark: false), dark = rules(theme.dark, dark: true)
        let text: String
        switch appearance.mode {
        case .light: text = ":root{\(light)}"
        case .dark: text = ":root{\(dark)}"
        case .system: text = ":root{\(light)}@media(prefers-color-scheme:dark){:root{\(dark)}}"
        }
        return .init(type: "text/css", headers: ["Cache-Control": "no-cache"], body: Data((text + ":root{--corner:\(min(max(theme.corner, 0), 28))px}").utf8))
    }

    func icon(_ name: String) -> WebResponse {
        let key = String(name.dropLast(4)), headers = ["Cache-Control": "max-age=86400", "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'"]
        if key == "zcode", let image = Data(base64Encoded: ToolIcons.zcode) { return .init(type: "image/png", headers: headers, body: image) }
        guard name.hasSuffix(".svg"), let svg = ToolIcons.svg[ToolIcons.key(key)] else { return .problem(404, "") }
        return .init(type: "image/svg+xml", headers: headers, body: Data(svg.utf8))
    }
}
