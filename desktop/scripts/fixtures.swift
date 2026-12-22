import CoreImage.CIFilterBuiltins
import SwiftUI

// 以 macOS 版的源码写出 desktop/fixtures/ 中的数据，使两边所见相同、便于核对。改动原版的规则或演示内容后重新运行：
//   python3 desktop/scripts/fixtures.py <核心库 libusage_core.a 所在的文件夹>
// 内容均为虚构；电脑的配置也是假设的，不取自本机。

private let cores = 10, installed: UInt64 = 32 << 30, swap: UInt64 = 3 << 29
private let clock = Date()
private func ms(_ date: Date?) -> Any { date.map { Int(($0.timeIntervalSince1970 * 1000).rounded()) } ?? NSNull() }
private func some(_ value: Any?) -> Any { value ?? NSNull() }
private func text(_ kind: String) -> [String: Any] { ["kind": kind] }

@main
@MainActor
enum Fixtures {
    static func main() async {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let out = CommandLine.arguments[1]
        func write(_ name: String, _ value: Any, pretty: Bool = true) {
            let options: JSONSerialization.WritingOptions = pretty ? [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes, .fragmentsAllowed] : [.sortedKeys, .withoutEscapingSlashes, .fragmentsAllowed]
            try! JSONSerialization.data(withJSONObject: value, options: options).write(to: URL(fileURLWithPath: out + "/" + name))
        }
        settings(out)
        write("format.json", formats())
        write("themes.json", themes())
        await phone(out, write)
        let zh = await demo(.chinese), en = await demo(.english)
        for (name, value) in zh { write("demo/\(name).json", value, pretty: !["reports", "requests"].contains(name)) }
        var map: [String: String] = [:]
        for name in zh.keys { pair(zh[name]!, en[name]!, name, &map) }
        write("demo/en.json", map)
        let zone = TimeZone.current.secondsFromGMT(for: clock) * 1000
        write("demo/clock.json", ["now": ms(clock), "offset": zone, "fields": ["at", "startedAt", "lastActivity", "stateSince", "endsAt", "start", "end", "firstAt", "lastAt", "lastSync", "fetchedAt", "expires", "added", "lastUsed", "last"]] as [String: Any])
        exit(0)
    }

    /// 两种语言的结构相同，逐处比较即得译文
    static func pair(_ a: Any, _ b: Any, _ at: String, _ map: inout [String: String]) {
        if let a = a as? [String: Any], let b = b as? [String: Any] { for key in a.keys { pair(a[key]!, b[key] ?? NSNull(), at + "." + key, &map) } }
        else if let a = a as? [Any], let b = b as? [Any] { for (i, pair) in zip(a, b).enumerated() { self.pair(pair.0, pair.1, "\(at)[\(i)]", &map) } }
        else if let a = a as? String, let b = b as? String, a != b {
            if let known = map[a], known != b { print("同一原文有两种译法：\(a) → \(known) / \(b)（\(at)）") } else { map[a] = b }
        }
    }

    // MARK: 设置

    static func settings(_ out: String) {
        func write(_ name: String, _ store: SettingsStore, _ usage: UsageSettings) { try! store.export(usage: usage).write(to: URL(fileURLWithPath: "\(out)/settings/\(name).json")) }
        write("defaults", SettingsStore(defaults: nil), UsageSettings())
        var s = AppSettings(), u = UsageSettings()
        (s.appearance.language, s.appearance.mode, s.appearance.tint, s.appearance.accent) = (.english, .dark, 30, "#3a86ff")
        var theme = Theme.builtIn[3]
        (theme.id, theme.name, theme.corner, theme.light.ground) = ("4F6B1C6E-5D0B-4B5C-9A0E-2C1D3E4F5A6B", "海边", 12, "#e8f1f5")
        (s.appearance.themes, s.appearance.theme) = ([theme], theme.id)
        let icon = NSImage(size: NSSize(width: 32, height: 32), flipped: false) { NSColor(srgbRed: 0.2, green: 0.5, blue: 0.9, alpha: 1).setFill(); NSBezierPath(ovalIn: $0).fill(); return true }
        s.appearance.icons = ["claude": ToolIcons.builtIn, "codex": ToolIcons.trimmed(icon, side: 32)!.png.base64EncodedString()]
        s.menuBar = .init(items: [.waiting, .cpu, .memory, .todayCost], style: .valueOnly, hideZero: false, symbols: ["cpu": "bolt"])
        (s.panel.pages, s.panel.openingPage, s.panel.width, s.panel.fonts, s.panel.refreshSeconds) = ([.usage, .sessions], .usage, 640, AppSettings.TextSize.large.fonts, 5)
        (s.sessions.order, s.sessions.showIdle, s.sessions.hidden) = (.recent, false, ["草稿", "scratch"])
        (s.alerts.waitingSound, s.alerts.finishedSound, s.alerts.quietHours, s.alerts.quietFrom, s.alerts.muted) = ("Glass", "", true, 1350, ["每日"])
        (s.tools.antigravity, s.tools.claudeFolder) = (false, "/Users/someone/.claude-work")
        AppSettings.Preset.full.apply(to: &s.watch)
        (s.watch.totalLimitGB, s.watch.protectedProcesses, s.watch.protectedSessions) = (24, ["postgres"], ["发布"])
        (s.backups.schedule, s.backups.keep, s.backups.history) = (.daily, 30, false)
        (s.phone.enabled, s.phone.port, s.phone.notify) = (true, 9443, .away)
        (u.currency, u.rateSource, u.exchangeRates, u.autoExchangeRates) = (.CNY, .auto, ["CNY": 7, "JPY": 151.25], ["CNY": 6.8421, "EUR": 0.8675])
        (u.rateFetchedAt, u.rateProvider, u.retainDays, u.todayItems, u.trendChart) = (Date(timeIntervalSinceReferenceDate: 819_000_000.5), "open.er-api.com", 90, [.cost, .hitRate], .area)
        write("macos", SettingsStore(defaults: nil, value: s), u)
    }

    // MARK: 写法

    static func formats() -> [String: Any] {
        func both(_ args: [Any], _ work: () -> String) -> [String: Any] { ["args": args, "zh-Hans": Language.$override.withValue(.chinese, operation: work), "en": Language.$override.withValue(.english, operation: work)] }
        func money(_ currency: DisplayCurrency, _ rate: Double) -> MoneyFormat { MoneyFormat(currency: currency, rate: rate) }
        let currencies: [(DisplayCurrency, Double)] = [(.USD, 1), (.CNY, 6.8), (.JPY, 158), (.KRW, 1325.5), (.EUR, 0.87)]
        let amounts = [0, 0.00001234, 0.004, 0.005, 0.0125, 0.125, 0.375, 0.5, 1, 1.005, 2.5, 12.345, 99.995, 100, 1234.5, 98765.4321, 1_234_567.891]
        let counts = [0, 7, 999, 1000, 9999, 10_000, 10_049, 10_050, 48_249, 99_950, 189_499, 999_499, 999_500, 999_949, 999_950, 1_000_000, 18_249_999, 999_950_000, 1_500_000_000, 123_456_789_012]
        let reals = [0, 0.04, 0.05, 0.25, 0.35, 0.5, 0.75, 0.95, 1, 1.25, 1.449, 2.5, 9.949, 9.95, 9.96, 10, 10.5, 11.5, 42.4, 59.49, 59.5, 60, 61.7, 125, 3599.9, 7260]
        return [
            "full": currencies.flatMap { c, r in amounts.flatMap { a in [0, 2, 3, 4, 6].map { d in both([a, d, c.rawValue, r]) { money(c, r).full(a, digits: d) } } } },
            "compact": currencies.flatMap { c, r in amounts.map { a in both([a, c.rawValue, r]) { money(c, r).compact(a) } } },
            "short": currencies.flatMap { c, r in amounts.map { a in both([a, c.rawValue, r]) { money(c, r).short(a) } } },
            "tokens": counts.map { n in both([n]) { UsageFormat.tokens(n) } }, "integer": counts.map { n in both([n]) { UsageFormat.integer(n) } },
            "rate": [0, 0.0005, 0.12345, 0.5, 0.87249, 0.8725, 0.99949, 0.9995, 0.99951, 1, 1.2].map { x in both([x]) { UsageFormat.percent(x) } },
            "speed": reals.map { x in both([x]) { UsageFormat.speed(x)! } }, "seconds": reals.map { x in both([x]) { UsageFormat.seconds(x) } }, "firstToken": reals.map { x in both([x]) { UsageFormat.firstToken(x * 1000)! } },
            "percent": [0, 0.2, 0.49, 0.5, 1.4, 1.5, 2.5, 99.6, 412].map { x in both([x]) { PerformanceFormat.percent(x) } },
            "memory": [0, 524_287, 524_288, 68 << 20, 999 << 20, 1_048_051_712, 1_048_576_000, 1840 << 20, 5900 << 20, 64 << 30].map { (n: UInt64) in both([n]) { PerformanceFormat.memory(n) } },
            "elapsed": [-5, 0, 59, 60, 119, 3599, 3600, 3660, 4800, 86_399, 86_400, 200_000].map { s in both([s * 1000]) { Elapsed.text(from: Date(timeIntervalSince1970: 0), to: Date(timeIntervalSince1970: Double(s))) } },
            "ago": [0, 59, 60, 3599, 3600, 86_399, 86_400, 500_000].map { s in both([s * 1000]) { UsageFormat.ago(Date(timeIntervalSince1970: 0), now: Date(timeIntervalSince1970: Double(s))) } },
            "month": (1...12).map { m in both([m]) { let date = Calendar.current.date(from: DateComponents(year: 2026, month: m, day: 1))!; return String(UsageDates.day(Int(date.timeIntervalSince1970)).split(separator: " ")[0]) } },
            "modelName": ["", "claude-opus-5-6", "claude-opus-5-6[1m]", "claude-opus-4-1-20250805", "opus", "haiku", "claude-3-5-sonnet-20241022", "gpt-5-codex", "gpt-5", "gpt-5.1-codex-max", "gemini-4-neon", "codex-mini-latest", "deepseek-v3.2", "glm-4.6", "未知", "claude-"].map { n in both([n]) { ModelName.display(n) } },
        ]
    }

    static func palette(_ p: Palette) -> [String: Any] { Dictionary(uniqueKeysWithValues: Palette.Slot.allCases.map { ($0.rawValue, p[keyPath: $0.path] as Any) }) }
    static func theme(_ t: Theme) -> [String: Any] { ["id": t.id, "name": t.name, "corner": t.corner, "light": palette(t.light), "dark": palette(t.dark)] }

    static func themes() -> [[String: Any]] {
        Theme.builtIn.flatMap { t in [nil, "#3a86ff", "#ffbe0b", "#808080", "#0b0b0b", "#f0f0ff"].map { accent -> [String: Any] in
            var a = AppSettings.Appearance()
            (a.theme, a.accent) = (t.id, accent)
            let c = a.current
            return ["theme": theme(t), "accent": some(accent), "light": palette(c.light), "dark": palette(c.dark), "series": ["light": c.light.series(dark: false), "dark": c.dark.series(dark: true)]]
        } }
    }

    // MARK: 手机的接口

    static func phone(_ out: String, _ write: (String, Any, Bool) -> Void) async {
        for language in [Language.Choice.chinese, .english] {
            let app = AppModel(demo: { DemoSessions.snapshot(now: clock) }, expandAll: false, language: language), tag = language == .chinese ? "" : ".en"
            app.settings.value.phone.enabled = true
            let data = PhoneData(settings: app.settings, store: app.usage, monitor: app.performance)
            data.receive(DemoSessions.snapshot(now: clock))
            write("phone/sessions\(tag).json", data.sessions(), true)
            write("phone/settings\(tag).json", assumed(data.form.json()), true)
            var load = data.performance()
            load["cores"] = cores; load["installed"] = PerformanceFormat.memory(installed); load["swap"] = PerformanceFormat.memory(swap)
            load["pressure"] = ["level": "normal", "title": L("正常"), "percent": 38, "text": L("内存压力 \(38)%")] as [String: Any]
            func share(_ cpu: Double, _ memory: UInt64, _ gpu: Double) -> [String: Double] {
                func part(_ value: Double) -> Double { (min(max(value, 0), 1) * 1000).rounded() / 1000 }
                return ["cpu": part(cpu / Double(cores * 100)), "memory": part(Double(memory) / Double(installed)), "gpu": part(gpu / 100)]
            }
            let rows = PerformanceModel.sort(app.performance.rows, by: .cpu)
            load["share"] = share(rows.reduce(0) { $0 + $1.usage.cpu }, rows.reduce(0) { $0 + $1.usage.memory }, rows.reduce(0) { $0 + $1.usage.gpu })
            load["rows"] = zip(load["rows"] as! [[String: Any]], rows).map { $0.merging(["share": share($1.usage.cpu, $1.usage.memory, $1.usage.gpu)]) { $1 } }
            write("phone/performance\(tag).json", load, true)
            for (range, metric) in [("today", "tokens"), ("week", "tokens"), ("week", "cost"), ("week", "speed"), ("month", "hitRate"), ("all", "requests")] {
                write("phone/usage-\(range)-\(metric)\(tag).json", await data.usage(range: PhoneData.range(["range": range])!, metric: metric), true)
            }
            if language == .chinese {
                write("phone/me.json", ["signedIn": true, "hasDevices": true], true)
                try! data.theme().body.write(to: URL(fileURLWithPath: out + "/phone/theme.css"))
            }
        }
        Language.application = .chinese
    }

    /// 说明中写有本机内存，换为假设的
    static func assumed(_ value: Any) -> Any {
        if let map = value as? [String: Any] { return map.mapValues(assumed) }
        if let list = value as? [Any] { return list.map(assumed) }
        guard let text = value as? String else { return value }
        let own = ProcessInfo.processInfo.physicalMemory >> 30
        return text == L("本机内存为 \(own) GB。合计超过上限时，按上面两节的设置处理残留进程与持续增长的进程。") ? L("本机内存为 \(installed >> 30) GB。合计超过上限时，按上面两节的设置处理残留进程与持续增长的进程。") : text
    }

    // MARK: 桌面版的状态

    static var order: [String: Int] = [:]
    static func use(_ u: ModelUse) -> [String: Any] {
        if order[u.modelName] == nil { order[u.modelName] = order.count }
        return ["model": some(u.model), "effort": some(u.effort), "modelName": u.modelName, "effortName": u.effortName, "color": order[u.modelName]!]
    }
    static func tally(_ agents: [AgentInfo]) -> [[String: Any]] { UseCount.tally(agents).map { ["usage": use($0.use), "count": $0.count] } }
    static func state(_ s: SessionState) -> String {
        switch s { case .busy: return "busy"; case .waiting: return "waiting"; case .background: return "background"; case .idle: return "idle"; case .other: return "other" }
    }

    static func demo(_ language: Language.Choice) async -> [String: Any] {
        order = [:]
        let app = AppModel(demo: { DemoSessions.snapshot(now: clock) }, expandAll: false, language: language), snapshot = DemoSessions.snapshot(now: clock)
        var result: [String: Any] = [:]
        result["app"] = ["version": "0.1.0", "platform": "other", "device": "Demo PC", "cores": cores, "memory": installed, "demo": true,
                         "abilities": ["tray": "click", "pause": true, "intervene": true, "graceful": true, "gpu": true, "frontmost": true, "cloud": true, "links": ["claude", "codex"]] as [String: Any]] as [String: Any]
        var plain = Files.json(app.settings.export(usage: app.usage.settings))!, own = plain["app"] as! [String: Any], look = own["appearance"] as! [String: Any]
        look["language"] = "system"; own["appearance"] = look; plain["app"] = own
        result["settings"] = ["revision": 1, "app": plain["app"]!, "usage": plain["usage"]!, "language": "zh-Hans"]

        func agent(_ a: AgentInfo) -> [String: Any] {
            ["id": a.id, "title": a.title, "phase": some(a.phase), "usage": use(a.use), "startedAt": ms(a.startedAt), "lastActivity": ms(a.lastActivity), "parent": some(a.parentID), "depth": a.depth]
        }
        let list = snapshot.sessions.map { s -> [String: Any] in
            let reason = (s.waitingFor ?? "").contains("question") || (s.waitingFor ?? "").contains("input") ? "question" : s.isPermissionRequest ? "permission" : "other"
            return ["id": s.id, "tool": s.tool.rawValue, "pid": s.pid, "name": s.name, "state": state(s.state), "label": s.state.label, "stateSince": ms(s.stateSince), "usage": use(s.use), "ultracode": s.ultracode,
                    "commands": s.commands, "services": s.services, "reason": s.state == .waiting ? reason : NSNull(), "openable": s.link != nil,
                    "workflows": s.workflows.map { ["id": $0.id, "name": $0.name, "running": $0.running.map(agent), "finished": $0.finished, "failed": $0.failed, "limited": $0.limited, "startedAt": ms($0.startedAt), "uses": tally($0.running)] as [String: Any] },
                    "agents": s.agents.map(agent), "cloud": s.cloud.map { ["id": $0.id, "title": $0.title, "state": some($0.state.map(state)), "label": $0.state?.label ?? ""] as [String: Any] }] as [String: Any]
        }
        result["sessions"] = ["revision": 1, "loaded": true, "sessions": list, "summary": ["agents": snapshot.agents.count, "workflows": snapshot.workflowCount, "running": snapshot.runningSessions, "open": snapshot.sessions.count,
            "waiting": snapshot.sessions.filter { $0.state == .waiting }.map(\.name), "uses": tally(snapshot.agents)] as [String: Any]] as [String: Any]

        // 性能
        func figures(_ cpu: Double, _ memory: UInt64, _ gpu: Double) -> [String: Any] { ["cpu": cpu, "memory": memory, "gpu": gpu] }
        let rows = app.performance.rows
        func sum(_ rows: [ProcessUsage]) -> [String: Any] { figures(rows.reduce(0) { $0 + $1.cpu }, rows.reduce(0) { $0 + $1.memory }, rows.reduce(0) { $0 + $1.gpu }) }
        result["performance"] = ["revision": 1, "measured": true, "total": sum(rows.flatMap(\.usage.processes)), "cores": cores, "memory": installed, "swap": swap,
            "pressure": ["level": "normal", "percent": 38, "text": L("内存压力 \(38)%")] as [String: Any],
            "rows": rows.map { row in
                ["id": "\(row.id)", "name": row.name, "tool": row.tool.rawValue, "figures": sum(row.usage.processes), "others": 0, "otherFigures": figures(0, 0, 0),
                 "processes": row.usage.processes.map { ["key": ["pid": $0.pid, "started": "\($0.started)"] as [String: Any], "name": $0.name, "figures": figures($0.cpu, $0.memory, $0.gpu), "isCommand": $0.isCommand, "paused": $0.paused] as [String: Any] }] as [String: Any]
            },
            "paused": app.performance.paused.map { ["id": "paused-1", "process": $0.process, "count": $0.keys.count, "session": $0.session, "memory": $0.memory, "at": ms($0.date), "reason": $0.reason, "endsAt": NSNull()] as [String: Any] },
            "history": app.performance.interventions.map { ["id": "history-1", "at": ms($0.date), "kind": $0.kind.rawValue, "title": PerformanceFormat.title($0), "session": $0.session, "memory": $0.memory, "reason": $0.reason, "automatic": $0.automatic] as [String: Any] }] as [String: Any]

        await usage(app, &result)
        others(app, &result)
        return result
    }

    // MARK: 用量

    static func timing(_ t: UsageTiming?) -> [String: Any] {
        ["speed": some(t?.speed), "firstToken": some(t?.firstTokenMs.map { Double($0) / 1000 }), "duration": some(t?.durationMs.map { Double($0) / 1000 }), "estimated": t?.estimated ?? false, "samples": t?.durationSamples ?? 0]
    }
    static func amounts(_ tokens: Int, _ cost: Double, _ requests: Int, _ cached: Int, _ cacheable: Int, _ all: Int, _ t: UsageTiming?) -> [String: Any] {
        ["tokens": tokens, "cost": cost, "requests": requests, "hitRate": cacheable > 0 ? Double(cached) / Double(cacheable) : NSNull(), "share": all > 0 ? Double(tokens) / Double(all) : 0, "timing": timing(t)]
    }

    static func usage(_ app: AppModel, _ result: inout [String: Any]) async {
        let store = app.usage, client = store.client!, money = store.settings.money, today = try! await client.summary(.today)
        result["usage-status"] = ["revision": 1, "available": true, "firstScan": false, "syncing": false, "lastSync": ms(clock.addingTimeInterval(-130)),
            "lastResult": ["imported": 12, "skipped": 0, "files": 86, "duplicates": 0, "deferred": 0, "errors": []] as [String: Any], "problem": NSNull(), "job": NSNull(),
            "money": ["currency": money.currency.rawValue, "symbol": money.currency.symbol, "rate": money.rate, "fewerDigits": money.currency.fewerDigits] as [String: Any],
            "rate": ["fetchedAt": NSNull(), "provider": NSNull(), "problem": NSNull()], "today": [money.full(today.totalCost.value, digits: 2)], "ccSwitch": true] as [String: Any]

        var reports: [[String: Any]] = []
        let model = UsageModel(store: store, detached: true), metrics = UsageMetric.allCases
        let every: [(UsageRange, String?, String?)] = UsageRange.presets.map { ($0, nil, nil) } + ["claude", "codex", "agy"].map { (.week, $0, nil) } + DemoBackend.sessions.map { (.week, nil, $0.id) }
        for (range, tool, session) in every {
            model.range = range; model.app = tool
            await model.refresh()
            model.selection = session
            await model.refresh()
            for metric in metrics {
                model.metric = metric
                reports.append(await report(model, client, money))
            }
        }
        result["reports"] = reports

        let logs = try! await client.logs(LogFilters(), page: 0, pageSize: 120)
        result["requests"] = logs.data.map { r -> [String: Any] in
            let speed = r.tokensPerSecond ?? r.estimatedTokensPerSecond
            return ["id": r.requestId, "at": r.createdAt * 1000, "app": r.appType, "appName": UsageApp.name(of: r.appType), "model": r.model, "modelName": ModelName.display(r.pricingModel ?? r.model), "requestModel": NSNull(), "effort": some(r.reasoningEffort),
                    "tiers": [], "multiplier": r.costMultiplier.value, "fresh": r.freshInputTokens, "output": r.outputTokens, "cacheRead": r.cacheReadTokens, "cacheWrite": r.cacheCreationTokens,
                    "costs": ["input": r.inputCostUsd.value, "output": r.outputCostUsd.value, "cacheRead": r.cacheReadCostUsd.value, "cacheWrite": r.cacheCreationCostUsd.value, "total": r.totalCostUsd.value],
                    "unpriced": r.isUnpriced, "timing": ["speed": some(speed), "firstToken": some(r.firstTokenMs.map { Double($0) / 1000 }), "duration": Double(r.latencyMs) / 1000, "estimated": r.isFromSessionLog, "samples": 1] as [String: Any],
                    "status": r.statusCode, "error": some(r.errorMessage)]
        }

        let prices = try! await client.pricing()
        func price(_ p: ModelPricing) -> [String: Any] { ["id": p.modelId, "name": p.displayName, "input": p.inputCostPerMillion, "output": p.outputCostPerMillion, "cacheRead": p.cacheReadCostPerMillion, "cacheWrite": p.cacheCreationCostPerMillion] }
        result["pricing"] = ["rows": prices.map(price), "unpriced": [["model": "demo-experimental", "name": "demo-experimental", "tokens": 1_250_000]], "file": "~/.local/share/org.sessionshelper.desktop/data/model-pricing.json"] as [String: Any]
        let config = ["source": "models.dev", "autoSync": true, "includeCommon": true, "selected": ["anthropic/claude-sonnet-5-6"], "excluded": []] as [String: Any]
        result["catalog-state"] = ["config": config, "lastSync": ms(clock.addingTimeInterval(-7400)), "problem": NSNull(), "loading": false, "syncing": false, "count": 1240] as [String: Any]
        let providers = [("anthropic", "Anthropic"), ("google", "Google"), ("openai", "OpenAI")]
        result["catalog-page"] = ["total": prices.count, "selected": prices.count - 1, "common": prices.count - 1, "providers": providers.map { ["value": $0.0, "title": $0.1] }, "entries": prices.enumerated().map { i, p -> [String: Any] in
            let provider = p.modelId.hasPrefix("claude") ? providers[0] : p.modelId.hasPrefix("gemini") ? providers[1] : providers[2]
            return ["key": provider.0 + "/" + p.modelId, "provider": provider.1, "id": p.modelId, "model": p.modelId, "name": ModelName.display(p.modelId), "released": "2026-1\(i % 3)-0\(i % 9 + 1)", "input": p.inputCostPerMillion, "output": p.outputCostPerMillion,
                    "cacheRead": p.cacheReadCostPerMillion, "cacheWrite": i == 1 ? NSNull() : p.cacheCreationCostPerMillion, "common": i != 1, "synced": i != 2]
        }] as [String: Any]
    }

    static func report(_ m: UsageModel, _ client: UsageClient, _ money: MoneyFormat) async -> [String: Any] {
        let metric = m.metric, (start, end) = m.range.resolve(), all = m.detailTotals!, scale = metric == .cost ? money.rate : 1
        let first = m.range == .all ? m.bars.first.flatMap { Int($0.id) } ?? start : start
        let unit = ["hour": UsageBuckets.Unit.hour, "day": .day, "week": .week, "month": .month].first { $0.value == UsageBuckets.unit(start: first, end: end) }!.key
        let ticks = UsageAxis.ticks(metric, values: m.bars.map { metric.isAdditive ? $0.total * scale : $0.ratio(metric) })
        let sums = m.groups.indices.map { layer in m.bars.reduce(0) { $0 + $1.values[layer] } }, sum = max(sums.reduce(0, +), .leastNonzeroMagnitude)
        func session(_ s: SessionStats) -> [String: Any] {
            ["id": s.sessionId, "app": s.appType, "name": m.name(of: s), "named": true, "openable": true, "firstAt": s.firstAt * 1000, "lastAt": s.lastAt * 1000,
             "figures": amounts(s.totalTokens, s.totalCost.value, s.requestCount, s.cacheReadTokens, s.cacheableInputTokens, m.totals!.tokens, m.timing("session", s.sessionId))]
        }
        let tools = Dictionary(grouping: m.combinations, by: \.app).map { app, items -> [String: Any] in
            func add(_ path: KeyPath<UsageModel.Combination, Int>) -> Int { items.reduce(0) { $0 + $1[keyPath: path] } }
            return ["app": app, "name": UsageApp.name(of: app), "figures": amounts(add(\.tokens), items.reduce(0) { $0 + $1.cost }, add(\.requests), add(\.cached), add(\.cacheable), all.tokens, m.timing("app", app))]
        }.sorted { ($0["app"] as! String) < ($1["app"] as! String) }
        let range = m.range.key!
        return [
            "revision": 1, "query": ["range": text(range), "app": some(m.app), "session": some(m.selection), "metric": metric.rawValue, "compact": false] as [String: Any], "start": start * 1000, "end": end * 1000,
            "totals": amounts(all.tokens, all.cost, all.requests, all.cached, all.cacheable, all.tokens, m.timing("total")), "parts": ["fresh": all.fresh, "output": all.output, "written": all.written, "cached": all.cached],
            "comparison": m.selection == nil && metric.isAdditive ? some(comparison(m)) : NSNull(), "unit": unit, "additive": metric.isAdditive,
            "groups": m.groups.enumerated().map { ["name": ModelName.display($1), "color": $0, "share": sums[$0] / sum] as [String: Any] },
            "bars": m.bars.map { ["at": Int($0.id)! * 1000, "label": $0.label, "title": $0.title, "values": metric.isAdditive ? $0.values.map { $0 * scale } : [], "ratio": metric.isAdditive ? NSNull() : some($0.ratio(metric))] as [String: Any] },
            "ticks": ticks.map { ["value": $0, "label": UsageAxis.label($0, metric, money)] as [String: Any] },
            "models": m.modelGroups.map { g in
                ["app": g.app, "model": g.model, "name": ModelName.display(g.model), "color": m.color(of: g.model), "unpriced": g.unpriced, "figures": amounts(g.tokens, g.cost, g.requests, g.cached, g.cacheable, all.tokens, m.timing("model", g.app, g.model)),
                 "efforts": g.efforts.map { e in ["effort": some(e.effort), "unpriced": e.unpriced, "figures": amounts(e.tokens, e.cost, e.requests, e.cached, e.cacheable, all.tokens, m.timing("effort", e.app, e.model, e.effort ?? ""))] as [String: Any] }] as [String: Any]
            },
            "tools": tools, "sessions": m.sessions.map(session), "older": NSNull(), "apps": m.apps.map { ["app": $0, "name": UsageApp.name(of: $0)] }, "logged": 1200,
            "unpriced": Array(Set(m.combinations.filter(\.unpriced).map(\.model))).sorted(), "selected": some(m.sessions.first { $0.sessionId == m.selection }.map(session)),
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

    // MARK: 其余，原版没有相应的演示数据

    static func code(_ text: String) -> [String: Any] {
        let filter = CIFilter.qrCodeGenerator()
        (filter.message, filter.correctionLevel) = (Data(text.utf8), "M")
        let image = filter.outputImage!, side = Int(image.extent.width), bitmap = CIContext().createCGImage(image, from: image.extent)!
        let context = CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: side, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0)!
        context.interpolationQuality = .none
        context.draw(bitmap, in: CGRect(x: 0, y: 0, width: side, height: side))
        let pixels = context.data!.assumingMemoryBound(to: UInt8.self)
        var path = ""
        for y in 0..<side {
            var x = 0
            while x < side {
                guard pixels[y * side + x] < 128 else { x += 1; continue }
                let from = x
                while x < side, pixels[y * side + x] < 128 { x += 1 }
                path += "M\(from) \(y)h\(x - from)v1H\(from)z"
            }
        }
        return ["text": text, "path": path, "size": side]
    }

    static func others(_ app: AppModel, _ result: inout [String: Any]) {
        var warned = Theme.builtIn[3]
        (warned.id, warned.name, warned.light.tertiary) = ("demo-theme", L("\(L("薄荷")) 副本"), "#8fa39b")
        func slots(_ p: Palette) -> [[String: Any]] {
            Palette.Slot.allCases.map { slot in
                let low = [.text, .secondary, .tertiary, .accentText, .waiting].contains(slot) ? min(Colors.contrast(Colors.rgb(p[keyPath: slot.path])!, Colors.rgb(p.ground)!), Colors.contrast(Colors.rgb(p[keyPath: slot.path])!, Colors.rgb(p.surface)!)) : 21
                return ["slot": slot.rawValue, "title": slot.title, "value": p[keyPath: slot.path], "warning": low < 4.5 ? L("对比度 \(String(format: "%.1f", low))，偏低") : NSNull()]
            }
        }
        result["theme-editor"] = ["id": warned.id, "name": warned.name, "corner": 16, "light": slots(warned.light), "dark": slots(warned.dark)] as [String: Any]

        let host = "sessions-4f2a.local", address = "https://\(host):8443"
        func device(_ id: String, _ name: String, _ host: String, _ days: Double, _ receives: Bool) -> [String: Any] {
            ["id": id, "name": name, "host": host, "added": ms(clock.addingTimeInterval(-days * 86400)), "lastUsed": ms(clock.addingTimeInterval(-days * 3600)), "receives": receives]
        }
        result["phone"] = ["status": "running", "problem": NSNull(), "host": host, "address": address, "devices": [device("d1", "iPhone", host, 12, true), device("d2", L("Android 手机"), host, 3, false)], "justAdded": NSNull(),
            "pairing": NSNull(), "offering": ["status": "off", "problem": NSNull(), "code": NSNull()], "damaged": false, "unsaved": NSNull(), "firewall": "open", "firewallHint": NSNull(),
            "certificate": ["name": "Sessions Helper \(host)", "fingerprint": (0..<32).map { String(format: "%02X", ($0 * 37 + 11) % 256) }.joined(separator: " ")]] as [String: Any]
        // “添加手机”时的两个二维码，由界面在演示中补入
        result["phone-codes"] = ["pairing": ["code": code("\(address)/#demo"), "expires": ms(clock.addingTimeInterval(600))] as [String: Any], "certificate": code("http://\(host):8444")] as [String: Any]
        result["backup"] = ["ready": true, "working": false, "last": ms(clock.addingTimeInterval(-9000)), "message": NSNull(), "failed": false, "unreadable": false, "items": [
            ["id": "b1", "at": ms(clock.addingTimeInterval(-9000)), "size": 6_400_000, "machine": NSNull()], ["id": "b2", "at": ms(clock.addingTimeInterval(-95_400)), "size": 6_310_000, "machine": NSNull()],
            ["id": "b3", "at": ms(clock.addingTimeInterval(-700_000)), "size": 5_120_000, "machine": "Laptop"],
        ] as [[String: Any]]] as [String: Any]
        let sounds = [("im", L("提醒")), ("mail", L("通知"))]
        result["notify"] = ["permission": "granted", "canOpenSettings": true, "sounds": sounds.map { ["value": $0.0, "title": $0.1] }] as [String: Any]
        result["form"] = desktop(assumed(PhoneForm(settings: app.settings, usage: app.usage).json()) as! [String: Any])
    }

    /// 桌面的清单：在手机的清单上加入文件夹、手机访问、通用页与各专用部件的位置。界面据此绘制；实际的内容由 form 模块给出。
    static func desktop(_ form: [String: Any]) -> [String: Any] {
        func slot(_ name: String) -> [String: Any] { ["path": "", "title": "", "value": NSNull(), "enabled": true, "kind": "slot", "slot": name] }
        func group(_ title: String?, _ items: [[String: Any]], _ note: String? = nil) -> [String: Any] { ["title": some(title), "note": some(note), "items": items] }
        func folder(_ path: String, _ title: String, _ placeholder: String, _ note: String?) -> [String: Any] { var item: [String: Any] = ["path": path, "title": title, "value": "", "enabled": true, "kind": "folder", "placeholder": placeholder]; item["note"] = note; return item }
        func section(_ id: String, _ title: String, _ groups: [[String: Any]]) -> [String: Any] { ["id": id, "title": title, "summary": "", "groups": groups] }
        func toggle(_ path: String, _ title: String, _ value: Bool, _ note: String? = nil) -> [String: Any] { var item: [String: Any] = ["path": path, "title": title, "value": value, "enabled": true, "kind": "toggle"]; item["note"] = note; return item }
        func number(_ path: String, _ title: String, _ value: Int, _ range: ClosedRange<Int>, _ unit: String, _ note: String) -> [String: Any] {
            ["path": path, "title": title, "value": value, "enabled": true, "kind": "number", "min": range.lowerBound, "max": range.upperBound, "step": 1, "unit": unit, "note": note]
        }
        var sections = (form["sections"] as! [[String: Any]]).map { s -> [String: Any] in
            var s = s, groups = s["groups"] as! [[String: Any]]
            switch s["id"] as! String {
            case "appearance": groups.append(group(nil, [slot("themeEditor")]))
            case "sessions": groups.append(group(nil, [folder("tools.claudeFolder", L("Claude Code 数据目录"), "~/.claude", nil)]))
            case "alerts", "watch": groups.insert(group(nil, [slot("notifyStatus")]), at: 0)
            case "usage": groups.insert(group(nil, [slot("usageActions")]), at: 1); groups.append(group(nil, [slot("rateStatus")]))
            case "backups":
                groups[0]["items"] = (groups[0]["items"] as! [[String: Any]]) + [folder("backups.folder", L("位置"), "", nil)]
                groups += [group(nil, [slot("backupActions")]), group(L("已有的备份"), [slot("backupItems")])]
            default: break
            }
            s["groups"] = groups
            return s
        }
        let notify = AppSettings.PhoneNotify.allCases.map { ["value": $0.rawValue, "title": $0.title] }
        sections += [
            section("phone", L("手机访问"), [
                group(nil, [toggle("phone.enabled", L("允许手机访问"), true), slot("phoneStatus")]), group(L("手机"), [slot("phoneDevices")]),
                group(L("通知"), [["path": "phone.notify", "title": L("发送到手机"), "value": "always", "enabled": true, "kind": "choice", "options": notify]], L("须先在手机的页面中允许通知；iPhone 须从主屏幕打开页面。内容加密后经 Apple 或 Google 的推送服务转交，对方无法读取。")),
                group(L("选项"), [toggle("phone.canChange", L("允许手机修改设置"), true, L("关闭后，手机只能查看。")), number("phone.port", L("端口"), 8443, 1024...65534, "", L("添加手机时，下载证书的网页使用其后的一个端口。")), number("phone.loginDays", L("登录有效期"), 30, 1...365, L("天"), L("登录后在此期间不需再次验证。"))]),
            ]),
            section("general", L("通用"), [group(L("启动"), [slot("loginItem")]), group(L("设置文件"), [slot("settingsFile")], L("包含本应用与用量统计的全部设置，不含用量数据。")), group(L("数据"), [slot("dataFolder")]), group(L("关于"), [slot("about")])]),
        ]
        return ["canChange": true, "sections": sections]
    }
}
