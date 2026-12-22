import SwiftUI

enum UsageMetric: String, CaseIterable {
    case tokens, cost, requests, hitRate, speed, firstToken, duration

    var title: String {
        switch self {
        case .tokens: return "Tokens"
        case .cost: return L("费用")
        case .requests: return L("请求")
        case .hitRate: return L("缓存命中率")
        case .speed: return "TPS"
        case .firstToken: return "TTFT"
        case .duration: return L("单次耗时")
        }
    }

    /// 可以相加的指标。比率与时间不能相加，走势图只画一条线，排序与占比以 Token 代替
    var isAdditive: Bool { self == .tokens || self == .cost || self == .requests }
    var additive: UsageMetric { isAdditive ? self : .tokens }
}

/// 用量窗口与面板用量页共用的数据：所选范围内各会话的用量，以及选中会话（或全部）按时段、模型与 effort 的拆分。
@MainActor
final class UsageModel: ObservableObject {
    /// 图中的一根柱：一个小时、一天、一周或一月
    struct Bar: Identifiable {
        var id: String
        var label: String
        var title: String
        /// 与 groups 的顺序一致
        var values: [Double]
        var cached = 0, cacheable = 0
        var total: Double { values.reduce(0, +) }
        var timing: UsageTiming?

        /// 不能相加的指标在该时段的取值；没有数据时为 nil
        func ratio(_ metric: UsageMetric) -> Double? {
            metric == .hitRate ? cacheable > 0 ? Double(cached) / Double(cacheable) : nil : metric.value(timing)
        }
    }

    /// 模型与 effort 的一个组合
    struct Combination: Identifiable, Hashable {
        var app: String
        var model: String
        var effort: String?
        var requests = 0, tokens = 0, cost = 0.0
        /// 命中缓存的输入，与全部可缓存的输入
        var cached = 0, cacheable = 0
        var id: String { "\(app)|\(model)|\(effort ?? "")" }
        /// 有用量而没有价格；价格设为 0 的与免费渠道不算
        var unpriced = false
    }

    struct Totals: Equatable {
        var cost = 0.0, tokens = 0, requests = 0
        var fresh = 0, output = 0, written = 0, cached = 0
        var cacheable: Int { fresh + written + cached }
    }

    @Published var range: UsageRange { didSet { if range != oldValue { selection = nil; remember(); reload() } } }
    @Published var app: String? { didSet { if app != oldValue { selection = nil; reload() } } }
    @Published var metric: UsageMetric { didSet { if metric != oldValue { remember(); rebuild() } } }
    /// 选中的会话；nil 为全部
    @Published var selection: String? { didSet { if selection != oldValue { loadDetail() } } }

    @Published private(set) var sessions: [SessionStats] = []
    @Published private(set) var names: [String: SessionNames.Entry] = [:]
    @Published private(set) var totals: Totals?
    /// 上一个同样长的时段；没有可比的时段时为 nil
    @Published private(set) var previous: Totals?
    /// 有用量的工具，用于筛选
    @Published private(set) var apps: [String] = []
    @Published private(set) var bars: [Bar] = []
    @Published private(set) var groups: [String] = []
    @Published private(set) var combinations: [Combination] = []
    @Published private(set) var detailTotals: Totals?
    @Published private(set) var problem: String?
    @Published private(set) var loading = false

    let store: UsageStore
    private let resolver: Resolver
    private let remembers: Bool
    private let compact: Bool
    private var slices: [UsageSlice] = []
    /// 价格表中的模型
    private var priced: Set<String> = []
    private var timings: [String: UsageTiming] = [:]
    private var bounds = (start: 0, end: 0)
    private var listTask: Task<Void, Never>?
    private var detailTask: Task<Void, Never>?

    private actor Resolver {
        private let names: SessionNames?
        init(_ names: SessionNames?) { self.names = names }
        func resolve(_ sessions: [(app: String, id: String)]) -> [String: SessionNames.Entry] { names?.names(sessions) ?? DemoBackend.names }
    }

    /// compact 用于面板：只取合计、会话与模型，不取图表。
    /// detached 用于手机：不读写所选的范围与指标。
    init(store: UsageStore, compact: Bool = false, detached: Bool = false) {
        self.store = store
        self.compact = compact
        let demo = store.client?.backend is DemoBackend
        remembers = !demo && !detached
        resolver = Resolver(demo ? nil : SessionNames())
        let defaults = UserDefaults.standard
        range = demo || detached ? .week : defaults.string(forKey: compact ? "usage.panelRange" : "usage.range").flatMap(UsageRange.init(key:)) ?? (compact ? .today : .week)
        metric = demo || detached ? .tokens : defaults.string(forKey: compact ? "usage.panelMeasure" : "usage.measure").flatMap(UsageMetric.init) ?? .tokens
        // 面板不提供单次耗时
        if compact, metric == .duration { metric = .tokens }
    }

    private func remember() {
        guard remembers else { return }
        if let key = range.key { UserDefaults.standard.set(key, forKey: compact ? "usage.panelRange" : "usage.range") }
        UserDefaults.standard.set(metric.rawValue, forKey: compact ? "usage.panelMeasure" : "usage.measure")
    }

    // MARK: 取数

    /// 重新读取。已有内容在新结果到达前保持不变，避免闪动。
    func reload() {
        guard let client = store.client else {
            problem = store.problem ?? L("用量数据库不可用")
            return
        }
        listTask?.cancel()
        loading = true
        let range = range, app = app
        listTask = Task { [weak self] in
            do {
                let (start, end) = range.resolve()
                async let sessions = client.sessions(start: start, end: end, app: app)
                async let summary = client.summary(start: start, end: end, app: app)
                async let byApp = client.summaryByApp(range)
                let previous = range.previous(start: start, end: end)
                async let before: UsageSummary? = previous == nil ? nil : client.summary(start: previous!.start, end: previous!.end, app: app)
                let (list, total, tools, earlier) = try await (sessions, summary, byApp, before)
                guard let self, !Task.isCancelled else { return }
                let names = await self.resolver.resolve(list.map { ($0.appType, $0.sessionId) })
                guard !Task.isCancelled else { return }
                self.bounds = (start, end)
                self.sessions = list
                self.names = names
                self.totals = Totals(total)
                self.previous = earlier.flatMap { $0.totalRequests > 0 ? Totals($0) : nil }
                self.apps = UsageApp.allCases.map(\.rawValue).filter { known in tools.contains { $0.appType == known && $0.summary.totalRequests > 0 } }
                self.problem = nil
                self.loading = false
                if let chosen = self.selection, !list.contains(where: { $0.sessionId == chosen }) { self.selection = nil } else { self.loadDetail() }
            } catch {
                guard let self, !Task.isCancelled else { return }
                self.problem = L("读取用量失败：\(error.localizedDescription)")
                self.loading = false
            }
        }
    }

    /// 重新读取，并等到全部结果就绪。
    func refresh() async {
        reload()
        await listTask?.value
        await detailTask?.value
    }

    private func loadDetail() {
        guard let client = store.client else { return }
        detailTask?.cancel()
        let session = selection, app = app, range = range
        detailTask = Task { [weak self] in
            do {
                let (start, end) = range.resolve()
                async let prices = client.pricing()
                async let timing = client.timing(start: start, end: end, app: app, session: session, hourly: end - start <= 86400)
                let slices = try await client.slices(start: start, end: end, app: app, session: session, hourly: end - start <= 86400)
                let priced = Set(((try? await prices) ?? []).map { ModelCatalog.normalizedID($0.modelId) })
                let timings = Dictionary(((try? await timing) ?? []).map { (Self.key($0.level, $0.key), $0) }, uniquingKeysWith: { a, _ in a })
                guard let self, !Task.isCancelled else { return }
                (self.slices, self.priced, self.timings) = (slices, priced, timings)
                self.bounds = (start, end)
                self.rebuild()
            } catch {
                guard let self, !Task.isCancelled else { return }
                self.problem = L("读取用量失败：\(error.localizedDescription)")
            }
        }
    }

    // MARK: 整理

    /// 图中单独着色的模型数；其余合为“其他”
    static let shownModels = 6
    nonisolated static var others: String { L("其他") }

    private func rebuild() {
        var combined: [String: Combination] = [:]
        var weight: [String: Double] = [:]
        var totals = Totals()
        for slice in slices {
            var item = Combination(app: slice.appType, model: slice.model, effort: slice.reasoningEffort)
            item = combined[item.id] ?? item
            item.requests += slice.requestCount
            item.tokens += slice.totalTokens
            item.cost += slice.totalCost.value
            item.cached += slice.cacheReadTokens
            item.cacheable += slice.freshInputTokens + slice.cacheReadTokens + slice.cacheCreationTokens
            combined[item.id] = item
            weight[slice.model, default: 0] += slice.value(metric)
            totals.cost += slice.totalCost.value
            totals.tokens += slice.totalTokens
            totals.requests += slice.requestCount
            totals.fresh += slice.freshInputTokens
            totals.output += slice.outputTokens
            totals.written += slice.cacheCreationTokens
            totals.cached += slice.cacheReadTokens
        }
        detailTotals = totals
        combinations = combined.values.map { item in
            var item = item
            item.unpriced = item.tokens > 0 && item.cost == 0 && !PricingRules.isFree(item.model) && !priced.contains(ModelCatalog.normalizedID(item.model))
            return item
        }.sorted { a, b in
            let x = a.value(metric), y = b.value(metric)
            return x == y ? a.id < b.id : x > y
        }
        let ranked = weight.sorted { $0.value == $1.value ? $0.key < $1.key : $0.value > $1.value }.map(\.key)
        groups = ranked.count > Self.shownModels ? Array(ranked.prefix(Self.shownModels - 1)) + [Self.others] : ranked
        bars = UsageBuckets.make(slices, groups: groups, metric: metric, start: bounds.start, end: bounds.end, timings: timings.values.filter { $0.level == "bucket" })
    }

    private static func key(_ level: String, _ parts: [String]) -> String { ([level] + parts).joined(separator: "\u{1f}") }

    /// 某一分组的速度与等待时间：total、app、model、effort、session
    func timing(_ level: String, _ parts: String...) -> UsageTiming? { timings[Self.key(level, parts)] }

    /// 图中每一段的长短
    var unit: String {
        guard let first = bars.first, bars.count > 1, let a = Int(first.id), let b = Int(bars[1].id) else { return L("合计") }
        let days = Double(b - a) / 86400
        return days < 0.9 ? L("按小时") : days < 2 ? L("按天") : days < 20 ? L("按周") : L("按月")
    }

    func color(of model: String) -> Int { groups.firstIndex(of: model) ?? max(0, groups.count - 1) }

    /// 同一工具中的同一模型，其下为各 effort
    struct ModelGroup: Identifiable {
        var app: String
        var model: String
        var efforts: [Combination]
        var id: String { "\(app)|\(model)" }
        var tokens: Int { efforts.reduce(0) { $0 + $1.tokens } }
        var requests: Int { efforts.reduce(0) { $0 + $1.requests } }
        var cost: Double { efforts.reduce(0) { $0 + $1.cost } }
        var cached: Int { efforts.reduce(0) { $0 + $1.cached } }
        var cacheable: Int { efforts.reduce(0) { $0 + $1.cacheable } }
        var unpriced: Bool { efforts.contains(where: \.unpriced) }
        func value(_ metric: UsageMetric) -> Double { efforts.reduce(0) { $0 + $1.value(metric) } }
    }

    /// 各模型按所选指标排序，其下的 effort 同样排序。
    var modelGroups: [ModelGroup] {
        var order: [String] = [], found: [String: ModelGroup] = [:]
        for item in combinations {
            let key = "\(item.app)|\(item.model)"
            if found[key] == nil { order.append(key); found[key] = ModelGroup(app: item.app, model: item.model, efforts: []) }
            found[key]!.efforts.append(item)
        }
        return order.map { found[$0]! }.sorted { ($0.value(metric), $1.id) > ($1.value(metric), $0.id) }
    }

    // MARK: 列表

    func name(of session: SessionStats) -> String {
        names[session.sessionId]?.name ?? L("未命名会话 · \(UsageDates.day(session.firstAt))")
    }

    func text(_ value: Double) -> String { metric.additive.text(value, store.settings.money) }
}

extension UsageMetric {
    func text(_ value: Double, _ money: MoneyFormat) -> String {
        switch self {
        case .cost: return money.full(value, digits: 2)
        case .tokens: return UsageFormat.tokens(Int(value))
        case .requests: return UsageFormat.integer(Int(value))
        case .hitRate: return UsageFormat.percent(value)
        case .speed: return "\(UsageFormat.speed(value) ?? "—") tok/s"
        case .firstToken, .duration: return UsageFormat.seconds(value)
        }
    }

    /// 速度为每秒 Token，等待时间为秒
    func value(_ timing: UsageTiming?) -> Double? {
        switch self {
        case .speed: return timing?.speed
        case .firstToken: return timing?.firstTokenMs.map { Double($0) / 1000 }
        case .duration: return timing?.durationMs.map { Double($0) / 1000 }
        default: return nil
        }
    }

    /// 悬停提示中的完整数值
    func describe(_ bar: UsageModel.Bar, _ money: MoneyFormat) -> String {
        switch self {
        case .tokens, .requests: return UsageFormat.integer(Int(bar.total))
        case .cost: return money.full(bar.total, digits: 2)
        default: return bar.ratio(self).map { text($0, money) } ?? "—"
        }
    }

    /// 用于柱顶等狭窄处
    func short(_ value: Double, _ money: MoneyFormat) -> String { self == .cost ? money.short(value) : text(value, money) }
}

extension UsageModel.Totals {
    init(_ s: UsageSummary) {
        self.init(cost: s.totalCost.value, tokens: s.realTotalTokens, requests: s.totalRequests, fresh: s.totalInputTokens, output: s.totalOutputTokens,
                  written: s.totalCacheCreationTokens, cached: s.totalCacheReadTokens)
    }
    func value(_ metric: UsageMetric) -> Double { metric == .cost ? cost : metric == .requests ? Double(requests) : Double(tokens) }
    var hitRate: Double? { cacheable > 0 ? Double(cached) / Double(cacheable) : nil }
}

extension SessionStats {
    func value(_ metric: UsageMetric) -> Double { metric == .cost ? totalCost.value : metric == .requests ? Double(requestCount) : Double(totalTokens) }
}

extension UsageSlice {
    func value(_ metric: UsageMetric) -> Double { metric == .cost ? totalCost.value : metric == .requests ? Double(requestCount) : Double(totalTokens) }
}

extension UsageModel.Combination {
    func value(_ metric: UsageMetric) -> Double { metric == .cost ? cost : metric == .requests ? Double(requests) : Double(tokens) }
}

extension UsageRange {
    /// 保存选择时使用；自定义范围不保存
    var key: String? {
        switch self {
        case .today: return "today"
        case .day: return "day"
        case .week: return "week"
        case .twoWeeks: return "twoWeeks"
        case .month: return "month"
        case .all: return "all"
        case .custom: return nil
        }
    }

    init?(key: String) {
        guard let found = UsageRange.presets.first(where: { $0.key == key }) else { return nil }
        self = found
    }

    /// 紧接在前、同样长的时段；“当天”与昨天同一时刻之前相比。
    func previous(start: Int, end: Int) -> (start: Int, end: Int)? {
        switch self {
        case .all: return nil
        case .today: return (start - 86400, end - 86400)
        case .week, .twoWeeks, .month:
            let days = self == .week ? 7 : self == .twoWeeks ? 14 : 30
            return (start - days * 86400, end - days * 86400)
        case .day, .custom: return (start - (end - start), start - 1)
        }
    }
}

/// 图表的分段：一天以内按小时，两个月以内按天，一年以内按周，更长按月。没有用量的时段同样列出。
enum UsageBuckets {
    enum Unit { case hour, day, week, month }

    static func unit(start: Int, end: Int) -> Unit {
        let days = Double(end - start) / 86400
        return days <= 1 ? .hour : days <= 62 ? .day : days <= 370 ? .week : .month
    }

    static func make(_ slices: [UsageSlice], groups: [String], metric: UsageMetric, start: Int, end: Int, timings: [UsageTiming] = [], calendar: Calendar = .current) -> [UsageModel.Bar] {
        guard !slices.isEmpty else { return [] }
        let dated = slices.compactMap { slice in UsageDates.parse(slice.bucket, calendar).map { (slice, $0) } }
        guard let first = dated.map(\.1).min() else { return [] }
        // “全部”从 1970 年算起，改从最早的记录开始。
        let from = max(Date(timeIntervalSince1970: TimeInterval(start)), start == 0 ? first : .distantPast), to = Date(timeIntervalSince1970: TimeInterval(end))
        let unit = unit(start: Int(from.timeIntervalSince1970), end: end)
        func floor(_ date: Date) -> Date {
            switch unit {
            case .hour: return calendar.dateInterval(of: .hour, for: date)?.start ?? date
            case .day: return calendar.startOfDay(for: date)
            case .week: return calendar.dateInterval(of: .weekOfYear, for: date)?.start ?? date
            case .month: return calendar.dateInterval(of: .month, for: date)?.start ?? date
            }
        }
        let component: Calendar.Component = unit == .hour ? .hour : unit == .day ? .day : unit == .week ? .weekOfYear : .month
        var index: [Date: Int] = [:], bars: [UsageModel.Bar] = []
        var at = floor(from)
        while at <= to, bars.count < 1000 {
            index[at] = bars.count
            let (label, title) = UsageDates.label(at, unit, today: to, calendar)
            bars.append(.init(id: String(Int(at.timeIntervalSince1970)), label: label, title: title, values: Array(repeating: 0, count: groups.count)))
            guard let next = calendar.date(byAdding: component, value: 1, to: at), next > at else { break }
            at = floor(next)
        }
        for (slice, date) in dated {
            guard let bar = index[floor(date)], !groups.isEmpty else { continue }
            bars[bar].values[groups.firstIndex(of: slice.model) ?? groups.count - 1] += slice.value(metric)
            bars[bar].cached += slice.cacheReadTokens
            bars[bar].cacheable += slice.freshInputTokens + slice.cacheReadTokens + slice.cacheCreationTokens
        }
        for timing in timings {
            guard let date = timing.key.first.flatMap({ UsageDates.parse($0, calendar) }), let bar = index[floor(date)] else { continue }
            bars[bar].timing = bars[bar].timing?.merged(timing) ?? timing
        }
        return bars
    }
}

enum UsageDates {
    static func parse(_ bucket: String, _ calendar: Calendar) -> Date? {
        let parts = bucket.split(whereSeparator: { $0 == "-" || $0 == "T" }).compactMap { Int($0) }
        guard parts.count >= 3 else { return nil }
        return calendar.date(from: DateComponents(year: parts[0], month: parts[1], day: parts[2], hour: parts.count > 3 ? parts[3] : 0))
    }

    static func label(_ date: Date, _ unit: UsageBuckets.Unit, today: Date, _ calendar: Calendar) -> (String, String) {
        let c = calendar.dateComponents([.year, .month, .day, .hour, .weekday], from: date)
        let month = month(c.month!), day = L("\(month) 月 \(c.day!) 日"), english = Language.current == .english
        switch unit {
        case .hour:
            let clock = String(format: "%02d:00", c.hour!)
            return (clock, day + (english ? ", " : " ") + clock)
        case .day:
            let weekday = names.shortWeekdaySymbols[c.weekday! - 1]
            return (calendar.isDate(date, inSameDayAs: today) ? L("今天") : "\(c.month!)/\(c.day!)", english ? "\(weekday), \(day)" : "\(day) \(weekday)")
        case .week: return ("\(c.month!)/\(c.day!)", L("\(day)起的一周"))
        case .month: return (L("\(month) 月"), L("\(c.year!) 年 \(month) 月"))
        }
    }

    /// 星期与月份的名称
    private static var names: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.locale = Language.current.locale
        return calendar
    }
    /// 中文为数字，英文为缩写
    private static func month(_ number: Int) -> String { Language.current == .english ? names.shortMonthSymbols[number - 1] : String(number) }

    static func day(_ seconds: Int) -> String {
        let c = Calendar.current.dateComponents([.month, .day], from: Date(timeIntervalSince1970: TimeInterval(seconds)))
        return L("\(month(c.month!)) 月 \(c.day!) 日")
    }

    static func moment(_ seconds: Int) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(seconds)), c = Calendar.current.dateComponents([.month, .day, .hour, .minute, .second], from: date)
        let clock = String(format: "%02d:%02d:%02d", c.hour!, c.minute!, c.second!)
        return Calendar.current.isDateInToday(date) ? clock : "\(c.month!)/\(c.day!) \(clock)"
    }
}
