import SwiftUI

// 以 macOS 版的源码读取同一份数据库，写出用量页与手机接口的内容，供 src-tauri/tests/usage.rs 核对。由 generate.py 编译并运行。
//   generate open <数据库>                         只建立数据库
//   generate report <数据库> <查询.json> <结果.json>
// 与 scripts/fixtures.swift 中的 report 相同，另含自定义范围、只有每日合计的部分与没有名称的会话。

@main
@MainActor
enum Generate {
    static func main() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let arguments = CommandLine.arguments, client = UsageClient(backend: try CoreBackend(database: arguments[2]))
        guard arguments[1] == "report" else { exit(0) }
        let queries = try JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: arguments[3]))) as! [[String: Any]]
        var results: [[String: Any]] = [], models: [String: UsageModel] = [:], phones: [String: PhoneData] = [:]
        for given in queries {
            let currency = DisplayCurrency(rawValue: given["currency"] as! String)!, language = given["language"] as! String, query = given["query"] as! [String: Any]
            Language.application = language == "en" ? .english : .chinese
            let key = currency.rawValue
            if models[key] == nil {
                var settings = UsageSettings()
                (settings.currency, settings.exchangeRates) = (currency, ["CNY": 7.1234, "JPY": 151.25])
                let store = UsageStore(client: client, settings: settings)
                models[key] = UsageModel(store: store, detached: true)
                phones[key] = PhoneData(settings: SettingsStore(defaults: nil), store: store, monitor: AppModel(demo: { Snapshot() }, expandAll: false, language: .chinese).performance)
            }
            Language.application = language == "en" ? .english : .chinese
            let model = models[key]!, range = range(query["range"] as! [String: Any]), app = query["app"] as? String, session = query["session"] as? String, metric = UsageMetric(rawValue: query["metric"] as! String)!
            (model.range, model.app, model.metric) = (range, app, metric)
            await model.refresh()
            model.selection = session
            await model.refresh()
            var result = given
            result["report"] = await report(model, client, model.store.settings.money, query)
            if app == nil, session == nil { result["phone"] = await phones[key]!.usage(range: range, metric: metric.rawValue) }
            results.append(result)
        }
        try JSONSerialization.data(withJSONObject: results, options: [.sortedKeys, .withoutEscapingSlashes]).write(to: URL(fileURLWithPath: arguments[4]))
        exit(0)
    }

    static func range(_ value: [String: Any]) -> UsageRange {
        guard value["kind"] as! String == "custom" else { return UsageRange(key: value["kind"] as! String)! }
        func date(_ key: String) -> Date? { (value[key] as? Double).map { Date(timeIntervalSince1970: $0 / 1000) } }
        return .custom(start: date("from")!, end: date("to") ?? Date(), liveEnd: date("to") == nil)
    }

    static func some(_ value: Any?) -> Any { value ?? NSNull() }
    static func amounts(_ tokens: Int, _ cost: Double, _ requests: Int, _ cached: Int, _ cacheable: Int, _ all: Int, _ t: UsageTiming?) -> [String: Any] {
        let timing: [String: Any] = ["speed": some(t?.speed), "firstToken": some(t?.firstTokenMs.map { Double($0) / 1000 }), "duration": some(t?.durationMs.map { Double($0) / 1000 }), "estimated": t?.estimated ?? false, "samples": t?.durationSamples ?? 0]
        return ["tokens": tokens, "cost": cost, "requests": requests, "hitRate": cacheable > 0 ? Double(cached) / Double(cacheable) : NSNull(), "share": all > 0 ? Double(tokens) / Double(all) : 0, "timing": timing]
    }

    static func report(_ m: UsageModel, _ client: UsageClient, _ money: MoneyFormat, _ query: [String: Any]) async -> [String: Any] {
        let metric = m.metric, (start, end) = m.range.resolve(), all = m.detailTotals!, scale = metric == .cost ? money.rate : 1
        let units = [L("按小时"): "hour", L("按天"): "day", L("按周"): "week", L("按月"): "month"]
        let ticks = UsageAxis.ticks(metric, values: m.bars.map { metric.isAdditive ? $0.total * scale : $0.ratio(metric) })
        let sums = m.groups.indices.map { layer in m.bars.reduce(0) { $0 + $1.values[layer] } }, sum = max(sums.reduce(0, +), .leastNonzeroMagnitude)
        func session(_ s: SessionStats) -> [String: Any] {
            ["id": s.sessionId, "app": s.appType, "name": m.name(of: s), "named": m.names[s.sessionId] != nil, "openable": m.names[s.sessionId]?.link != nil, "firstAt": s.firstAt * 1000, "lastAt": s.lastAt * 1000,
             "figures": amounts(s.totalTokens, s.totalCost.value, s.requestCount, s.cacheReadTokens, s.cacheableInputTokens, m.totals!.tokens, m.timing("session", s.sessionId))]
        }
        let tools = Dictionary(grouping: m.combinations, by: \.app).map { app, items -> [String: Any] in
            func add(_ path: KeyPath<UsageModel.Combination, Int>) -> Int { items.reduce(0) { $0 + $1[keyPath: path] } }
            return ["app": app, "name": UsageApp.name(of: app), "figures": amounts(add(\.tokens), items.reduce(0) { $0 + $1.cost }, add(\.requests), add(\.cached), add(\.cacheable), all.tokens, m.timing("app", app))]
        }.sorted { ($0["app"] as! String) < ($1["app"] as! String) }
        // 与 UsageTable.earlier 相同
        func rest(_ total: Int, _ path: KeyPath<SessionStats, Int>) -> Int { max(0, total - m.sessions.reduce(0) { $0 + $1[keyPath: path] }) }
        let totals = m.totals!, older = rest(totals.requests, \.requestCount)
        let logs = try! await client.logs(LogFilters(appType: m.app, startDate: start, endDate: end, sessionId: m.selection), page: 0, pageSize: 1)
        var given = query
        given["session"] = some(m.selection)
        return [
            "revision": 1, "query": given, "start": start * 1000, "end": end * 1000,
            "totals": amounts(all.tokens, all.cost, all.requests, all.cached, all.cacheable, all.tokens, m.timing("total")), "parts": ["fresh": all.fresh, "output": all.output, "written": all.written, "cached": all.cached],
            "comparison": m.selection == nil && metric.isAdditive ? some(comparison(m)) : NSNull(), "unit": some(units[m.unit]), "additive": metric.isAdditive,
            "groups": m.groups.enumerated().map { ["name": ModelName.display($1), "color": $0, "share": sums[$0] / sum] as [String: Any] },
            "bars": m.bars.map { ["at": Int($0.id)! * 1000, "label": $0.label, "title": $0.title, "values": metric.isAdditive ? $0.values.map { $0 * scale } : [], "ratio": metric.isAdditive ? NSNull() : some($0.ratio(metric))] as [String: Any] },
            "ticks": ticks.map { ["value": $0, "label": UsageAxis.label($0, metric, money)] as [String: Any] },
            "models": m.modelGroups.map { g in
                ["app": g.app, "model": g.model, "name": ModelName.display(g.model), "color": m.color(of: g.model), "unpriced": g.unpriced, "figures": amounts(g.tokens, g.cost, g.requests, g.cached, g.cacheable, all.tokens, m.timing("model", g.app, g.model)),
                 "efforts": g.efforts.map { e in ["effort": some(e.effort), "unpriced": e.unpriced, "figures": amounts(e.tokens, e.cost, e.requests, e.cached, e.cacheable, all.tokens, m.timing("effort", e.app, e.model, e.effort ?? ""))] as [String: Any] }] as [String: Any]
            },
            "tools": tools, "sessions": m.sessions.map(session), "apps": m.apps.map { ["app": $0, "name": UsageApp.name(of: $0)] }, "logged": logs.total,
            "older": older > 0 ? amounts(rest(totals.tokens, \.totalTokens), max(0, totals.cost - m.sessions.reduce(0) { $0 + $1.totalCost.value }), older, rest(totals.cached, \.cacheReadTokens), rest(totals.cacheable, \.cacheableInputTokens), totals.tokens, nil) : NSNull(),
            "unpriced": Array(Set(m.combinations.filter(\.unpriced).map { ModelName.display($0.model) })).sorted(), "selected": some(m.sessions.first { $0.sessionId == m.selection }.map(session)),
        ]
    }

    /// 与 UsageWindowView.comparison 相同
    static func comparison(_ m: UsageModel) -> String? {
        let metric = m.metric.additive
        guard let before = m.previous?.value(metric), let now = m.totals?.value(metric), before > 0 else { return nil }
        let change = (now - before) / before * 100
        let than = m.range == .today ? L("昨天此时") : m.range == .week ? L("上一个 7 天") : m.range == .month ? L("上一个 30 天") : L("上一时段")
        if change >= 200 { return L("为\(than)的 \(MoneyFormat.trimmed(now / before, digits: 1)) 倍") }
        if abs(change) < 1 { return L("与\(than)相当") }
        let percent = MoneyFormat.grouped(String(format: "%.0f", abs(change)))
        return change > 0 ? L("比\(than)多 \(percent)%") : L("比\(than)少 \(percent)%")
    }
}
