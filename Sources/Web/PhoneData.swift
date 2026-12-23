import Foundation

/// 手机页面所需的数据：会话、性能与用量，均与面板所显示的一致。
@MainActor
final class PhoneData {
    private let settings: SettingsStore
    private let store: UsageStore
    private let monitor: PerformanceModel
    private(set) var snapshot = Snapshot()
    private lazy var model = UsageModel(store: store, compact: true, detached: true)
    private var pending: Task<[String: Any], Never>?
    /// 最近一次读取用量的时刻与当时数据的版本
    private var fresh: (at: Date, revision: Int)?
    private var today: (at: Date, revision: Int, text: String)?

    init(settings: SettingsStore, store: UsageStore, monitor: PerformanceModel) {
        (self.settings, self.store, self.monitor) = (settings, store, monitor)
    }

    var form: PhoneForm { PhoneForm(settings: settings, usage: store) }

    func receive(_ snapshot: Snapshot) { self.snapshot = snapshot }

    // MARK: 图标与颜色

    /// 图标的名称与样式：picture 自带底色与外形，mono 为随明暗反色的单色图标，其余为彩色线条图标
    private func tool(_ app: String) -> [String: Any] {
        let key = ToolIcons.key(app), icons = settings.value.appearance.icons
        return ["tool": key, "look": ToolIcons.look(key, icons)]
    }

    private func palette() -> (Int) -> [String] {
        let theme = settings.value.appearance.current, light = theme.light.series(dark: false), dark = theme.dark.series(dark: true)
        return { [light[$0 % light.count], dark[$0 % dark.count]] }
    }

    /// 各模型的颜色按首次出现的次序分配，运行期间不变
    private var order: [String: Int] = [:]
    private func place(_ model: String) -> Int {
        if let known = order[model] { return known }
        order[model] = order.count
        return order.count - 1
    }

    // MARK: 会话

    func sessions() -> [String: Any] {
        let options = settings.value.sessions, now = Date()
        let color = palette()
        func use(_ use: ModelUse) -> [String: Any] { ["model": use.modelName, "effort": use.effortName, "color": color(place(use.modelName))] }
        func tally(_ agents: [AgentInfo]) -> [[String: Any]] { UseCount.tally(agents).map { use($0.use).merging(["count": $0.count]) { a, _ in a } } }
        func agent(_ agent: AgentInfo) -> [String: Any] {
            var item = use(agent.use)
            item["id"] = agent.id
            item["title"] = agent.title
            item["depth"] = agent.depth
            item["since"] = agent.startedAt?.timeIntervalSince1970
            item["phase"] = agent.phase
            if let outcome = agent.outcome {
                item["outcome"] = outcome.rawValue
                item["took"] = Elapsed.text(from: agent.startedAt, to: agent.endedAt ?? now)
            }
            if agent.outcome == nil, options.quietMinutes > 0, let last = agent.lastActivity, now.timeIntervalSince(last) > Double(options.quietMinutes) * 60 { item["quiet"] = Elapsed.text(from: last, to: now) }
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
                item.merge(tool(session.tool.rawValue)) { $1 }
                item["toolName"] = session.tool.name
                item["state"] = state(session.state)
                item["label"] = session.state == .waiting ? L("等待处理") : session.state == .background ? L("后台") : session.state.label
                item["since"] = session.stateSince?.timeIntervalSince1970
                item["ultracode"] = session.ultracode
                item["commands"] = session.commands
                if session.state == .waiting { item["reason"] = session.waitingBrief }
                item["workflows"] = session.workflows.map { flow in
                    ["id": flow.id, "name": flow.name, "running": flow.running.count, "finished": flow.finished, "failed": flow.failed, "limited": flow.limited,
                     "since": flow.startedAt?.timeIntervalSince1970 as Any? ?? NSNull(), "uses": tally(flow.running), "agents": flow.agents.map(agent)] as [String: Any]
                }
                item["agents"] = session.agents.map(agent)
                item["cloud"] = options.showCloud ? session.cloud.map { ["title": $0.title, "link": $0.link?.absoluteString ?? "", "state": $0.state.map(state) as Any? ?? NSNull(), "label": $0.state?.label ?? ""] } : []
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
        Language.asApplication { monitor.watchRemotely() }
        let latest = monitor.latest, rows = PerformanceModel.sort(latest.rows, by: .cpu), measured = latest.measured, cores = ProcessInfo.processInfo.activeProcessorCount
        func figures(_ cpu: Double, _ memory: UInt64, _ gpu: Double) -> [String: Any] {
            ["cpu": measured ? PerformanceFormat.percent(cpu) : "—", "memory": PerformanceFormat.memory(memory), "gpu": measured ? PerformanceFormat.percent(gpu) : "—"]
        }
        func share(_ cpu: Double, _ memory: UInt64, _ gpu: Double) -> [String: Any] {
            func part(_ value: Double) -> Double { (min(max(value, 0), 1) * 1000).rounded() / 1000 }
            return ["cpu": measured ? part(cpu / Double(cores * 100)) : 0, "memory": part(Double(memory) / Double(max(1, latest.system.memory))), "gpu": measured ? part(gpu / 100) : 0]
        }
        func sum(_ value: (GroupUsage) -> Double) -> Double { rows.reduce(0) { $0 + value($1.usage) } }
        return [
            "total": figures(sum(\.cpu), rows.reduce(0) { $0 + $1.usage.memory }, sum(\.gpu)),
            // 占本机全部能力的比例，0–1
            "share": share(sum(\.cpu), rows.reduce(0) { $0 + $1.usage.memory }, sum(\.gpu)),
            "cores": cores, "installed": PerformanceFormat.memory(latest.system.memory), "swap": PerformanceFormat.memory(latest.system.swapUsed),
            "pressure": ["level": latest.system.pressure == .normal ? "normal" : latest.system.pressure == .warning ? "warning" : "critical", "title": latest.system.pressure.title, "percent": latest.system.pressurePercent, "text": latest.system.pressureText] as [String: Any],
            "rows": rows.map { row in
                figures(row.usage.cpu, row.usage.memory, row.usage.gpu).merging(tool(row.tool.rawValue)) { $1 }.merging([
                    "id": row.id, "name": row.name, "share": share(row.usage.cpu, row.usage.memory, row.usage.gpu),
                    "processes": row.usage.processes.prefix(12).map { figures($0.cpu, $0.memory, $0.gpu).merging(["name": $0.name, "pid": $0.pid, "paused": $0.paused]) { a, _ in a } },
                ] as [String: Any]) { a, _ in a }
            },
            "paused": monitor.paused.map { ["name": $0.process, "session": $0.session, "memory": PerformanceFormat.memory($0.memory), "at": $0.date.timeIntervalSince1970, "reason": $0.reason] as [String: Any] },
            "history": monitor.interventions.prefix(20).map { ["title": PerformanceFormat.title($0), "at": $0.date.timeIntervalSince1970, "reason": $0.reason] as [String: Any] },
        ]
    }

    // MARK: 用量

    /// 与 Mac 上可选的范围一致。自定义时另有 from 与 to（秒）；没有 to 则直到现在。无法识别的返回 nil。
    nonisolated static func range(_ query: [String: String], now: Date = Date()) -> UsageRange? {
        let presets: [String: UsageRange] = ["today": .today, "day": .day, "week": .week, "twoWeeks": .twoWeeks, "month": .month, "all": .all]
        guard query["range"] == "custom" else { return presets[query["range"] ?? "today"] }
        func moment(_ key: String) -> Date? { query[key].flatMap(Double.init).flatMap { (0...now.timeIntervalSince1970 + 366 * 86400).contains($0) ? Date(timeIntervalSince1970: $0.rounded()) : nil } }
        guard let start = moment("from") else { return nil }
        guard query["to"] != nil else { return start < now ? .custom(start: start, end: now, liveEnd: true) : nil }
        guard let end = moment("to"), start < end else { return nil }
        return .custom(start: start, end: end, liveEnd: false)
    }

    /// 逐个处理：同一时刻只有一组筛选条件。手机已不再等待的，轮到时直接略过。
    func usage(range: UsageRange, metric: String) async -> [String: Any] {
        let before = pending
        let task = Task { [weak self] () -> [String: Any] in
            _ = await before?.value
            guard !Task.isCancelled else { return [:] }
            return await self?.read(range, UsageMetric(rawValue: metric) ?? .tokens) ?? [:]
        }
        pending = task
        return await withTaskCancellationHandler { await task.value } onCancel: { task.cancel() }
    }

    private func read(_ range: UsageRange, _ metric: UsageMetric) async -> [String: Any] {
        // 只更换指标时，数据不久前才读过，重新整理即可，不必再查询数据库
        let known = model.range == range && model.problem == nil && fresh.map { $0.revision == store.revision && Date().timeIntervalSince($0.at) < 15 } == true
        if model.range != range { model.range = range }
        if model.metric != metric { model.metric = metric }
        if !known {
            let revision = store.revision
            await model.refresh()
            fresh = model.problem == nil ? (Date(), revision) : nil
        }
        // 读取失败时，模型中仍是上一次的内容，不可当作此次的结果
        if let problem = model.problem { return ["problem": problem] }
        guard let totals = model.detailTotals else { return ["problem": store.problem ?? L("暂无用量数据")] }
        let money = store.settings.money, facts = UsageFacts(totals: totals, timing: model.timing("total"), money: money)
        let color = palette()
        let ticks = UsageAxis.ticks(metric, values: model.bars.map { metric.isAdditive ? $0.total * (metric == .cost ? money.rate : 1) : $0.ratio(metric) })
        func speed(_ timing: UsageTiming?) -> String { UsageMetric.speed.value(timing).flatMap { UsageFormat.speed($0) }.map { (timing?.estimated == true ? "≈" : "") + $0 } ?? "—" }
        func hit(_ cached: Int, _ cacheable: Int) -> String { cacheable > 0 ? UsageFormat.percent(Double(cached) / Double(cacheable)) : "—" }
        func first(_ timing: UsageTiming?) -> String { UsageFormat.firstToken(timing?.firstTokenMs.map(Double.init)).map { (timing?.estimated == true ? "≈" : "") + $0 } ?? "—" }
        return [
            "empty": totals.requests == 0, "unit": model.unit,
            "tiles": [
                ["title": "Tokens", "value": facts.value(.tokens), "detail": L("输出 \(facts.tokens(totals.output))")], ["title": L("费用"), "value": facts.value(.cost), "detail": L("每次 \(facts.average)")],
                ["title": L("请求"), "value": facts.value(.requests), "detail": L("每次 \(facts.value(.duration))")], ["title": L("缓存命中率"), "value": facts.value(.hitRate), "detail": L("命中 \(facts.tokens(totals.cached))")],
                ["title": "TPS", "value": facts.value(.speed), "detail": L("输出速度")], ["title": "TTFT", "value": facts.value(.firstToken), "detail": L("首字延迟")],
            ],
            // 走势图下的明细：Token 的构成与每次请求的平均
            "parts": [[L("新增输入"), facts.tokens(totals.fresh)], [L("输出"), facts.tokens(totals.output)], [L("缓存写入"), facts.tokens(totals.written)], [L("缓存命中"), facts.tokens(totals.cached)], [L("单次费用"), facts.average], [L("单次耗时"), facts.value(.duration)]],
            "ticks": ticks.map { ["value": $0, "label": UsageAxis.label($0, metric, money)] },
            "layered": metric.isAdditive,
            "groups": model.groups.enumerated().map { ["name": ModelName.display($0.element), "color": color($0.offset)] as [String: Any] },
            "bars": model.bars.map { bar -> [String: Any] in
                let scale = metric == .cost ? money.rate : 1
                return ["label": bar.label, "title": bar.title, "total": metric.describe(bar, money), "values": metric.isAdditive ? bar.values.map { $0 * scale } : [bar.ratio(metric) ?? 0],
                        "texts": metric.isAdditive ? bar.values.map { metric.short($0, money) } : []]
            },
            "models": model.modelGroups.map { group -> [String: Any] in
                tool(group.app).merging(["id": group.id, "name": ModelName.display(group.model), "color": color(model.color(of: group.model)), "tokens": UsageFormat.tokens(group.tokens), "cost": group.unpriced ? L("未定价") : money.full(group.cost, digits: 2),
                 "share": UsageFormat.percent(Double(group.tokens) / Double(max(1, totals.tokens))), "hitRate": hit(group.cached, group.cacheable), "requests": UsageFormat.integer(group.requests), "speed": speed(model.timing("model", group.app, group.model)), "first": first(model.timing("model", group.app, group.model)),
                 "efforts": group.efforts.map { item in
                     ["name": item.effort ?? L("未记录 effort"), "known": item.effort != nil, "tokens": UsageFormat.tokens(item.tokens), "cost": item.unpriced ? L("未定价") : money.full(item.cost, digits: 2), "requests": UsageFormat.integer(item.requests),
                      "share": UsageFormat.percent(Double(item.tokens) / Double(max(1, totals.tokens))), "hitRate": hit(item.cached, item.cacheable), "speed": speed(model.timing("effort", item.app, item.model, item.effort ?? "")), "first": first(model.timing("effort", item.app, item.model, item.effort ?? ""))]
                 }]) { $1 }
            },
        ]
    }

    // MARK: 外观

    /// 主题或图标改变后随之改变
    var themeMark: String {
        let icons = ToolIcons.desktop.keys.sorted().map { ToolIcons.picture($0, settings.value.appearance.icons)?.mark ?? "-" }.joined(separator: ".")
        return String((theme().body + Data(icons.utf8)).reduce(UInt64(5381)) { $0 &* 33 ^ UInt64($1) }, radix: 36)
    }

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

    /// 地址中另有版本，图标改变后随主题一同更新。
    func icon(_ name: String) -> WebResponse {
        let headers = ["Cache-Control": "max-age=86400", "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'"]
        if let picture = ToolIcons.picture(name, settings.value.appearance.icons) { return .init(type: "image/png", headers: headers, body: picture.png) }
        if name == "zcode", let image = Data(base64Encoded: ToolIcons.zcode) { return .init(type: "image/png", headers: headers, body: image) }
        guard let svg = ToolIcons.svg[ToolIcons.key(name)] else { return .problem(404, "") }
        return .init(type: "image/svg+xml", headers: headers, body: Data(svg.utf8))
    }
}
