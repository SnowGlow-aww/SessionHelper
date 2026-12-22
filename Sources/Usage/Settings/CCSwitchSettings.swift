import Foundation

/// CC Switch 中与用量统计有关的设置。其设置文件还包含账号等其他内容，这里只解码以下三项，其余内容不保留、不记录。
struct CCSwitchSettings: Equatable {
    static var database: String { NSHomeDirectory() + "/.cc-switch/cc-switch.db" }
    static var file: String { NSHomeDirectory() + "/.cc-switch/settings.json" }

    /// 以下各项为 nil 表示 CC Switch 中没有设置过
    var autoSync: Bool?
    var refreshInterval: Int?
    var currency: DisplayCurrency?
    var exchangeRates: [String: Double]?
    var rateSource: RateSource?
    var autoExchangeRates: [String: Double]?
    var rateFetchedAt: Date?
    var rateProvider: String?
    var todayItems: [TodayItem]?
    var trendChart: TrendChartType?

    private struct File: Decodable {
        var sessionAutoSyncEnabled: Bool?
        var usageDashboardRefreshIntervalMs: Double?
        var usageDisplay: Display?

        struct Display: Decodable {
            var currency: String?
            var exchangeRates: [String: Double]?
            var sidebarTodayItems: [String]?
            var trendChartType: String?
            var rateSource: String?
            var autoExchangeRates: [String: Double]?
            var rateFetchedAt: Double?
            var rateProvider: String?

            enum CodingKeys: CodingKey { case currency, exchangeRates, sidebarTodayItems, trendChartType, rateSource, autoExchangeRates, rateFetchedAt, rateProvider }

            /// 逐项读取：个别项的类型不符时忽略该项。
            init(from decoder: Decoder) throws {
                let c = try decoder.container(keyedBy: CodingKeys.self)
                func read<T: Decodable>(_ key: CodingKeys) -> T? { try? c.decode(T.self, forKey: key) }
                currency = read(.currency)
                exchangeRates = read(.exchangeRates)
                sidebarTodayItems = read(.sidebarTodayItems)
                trendChartType = read(.trendChartType)
                rateSource = read(.rateSource)
                autoExchangeRates = read(.autoExchangeRates)
                rateFetchedAt = read(.rateFetchedAt)
                rateProvider = read(.rateProvider)
            }
        }

        enum CodingKeys: CodingKey { case sessionAutoSyncEnabled, usageDashboardRefreshIntervalMs, usageDisplay }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            sessionAutoSyncEnabled = try? c.decode(Bool.self, forKey: .sessionAutoSyncEnabled)
            usageDashboardRefreshIntervalMs = try? c.decode(Double.self, forKey: .usageDashboardRefreshIntervalMs)
            usageDisplay = try? c.decode(Display.self, forKey: .usageDisplay)
        }
    }

    init() {}

    init?(path: String) {
        guard let data = FileManager.default.contents(atPath: path) else { return nil }
        self.init(data: data)
    }

    init?(data: Data) {
        guard let file = try? JSONDecoder().decode(File.self, from: data) else { return nil }
        autoSync = file.sessionAutoSyncEnabled
        refreshInterval = file.usageDashboardRefreshIntervalMs.map { milliseconds in
            milliseconds.isFinite ? min(max(Int(milliseconds / 1000), 5), 3600) : 60
        }
        guard let display = file.usageDisplay else { return }
        currency = display.currency.flatMap(DisplayCurrency.init)
        exchangeRates = display.exchangeRates.map(Self.usable)
        rateSource = display.rateSource.flatMap(RateSource.init)
        autoExchangeRates = display.autoExchangeRates.map(Self.usable)
        rateFetchedAt = display.rateFetchedAt.flatMap { $0.isFinite && $0 > 0 ? Date(timeIntervalSince1970: $0 / 1000) : nil }
        // 仅认可两个已知来源，其余文字不带入
        rateProvider = display.rateProvider.flatMap { ["open.er-api.com", "floatrates.com"].contains($0) ? $0 : nil }
        todayItems = display.sidebarTodayItems.map { saved in Array(TodayItem.allCases.filter { saved.contains($0.rawValue) }.prefix(TodayItem.limit)) }
        trendChart = display.trendChartType.flatMap(TrendChartType.init)
    }

    private static func usable(_ rates: [String: Double]) -> [String: Double] {
        rates.filter { DisplayCurrency(rawValue: $0.key) != nil && $0.key != DisplayCurrency.USD.rawValue && ExchangeRates.isValid($0.value) }
    }

    /// 以 CC Switch 中设置过的各项覆盖当前设置，其余保持不变。
    func merged(into current: UsageSettings) -> UsageSettings {
        var s = current
        if let autoSync { s.autoSync = autoSync }
        if let refreshInterval { s.refreshInterval = refreshInterval }
        if let currency { s.currency = currency }
        if let exchangeRates { s.exchangeRates.merge(exchangeRates) { _, new in new } }
        if let rateSource { s.rateSource = rateSource }
        // 本应用已取得更新的汇率时不回退
        if let autoExchangeRates, let rateFetchedAt, rateFetchedAt > s.rateFetchedAt ?? .distantPast {
            s.autoExchangeRates = autoExchangeRates
            s.rateFetchedAt = rateFetchedAt
            s.rateProvider = rateProvider
        }
        if let todayItems { s.todayItems = todayItems }
        if let trendChart { s.trendChart = trendChart }
        return s
    }

    /// 沿用后会发生变化的项目，供用户确认。
    func changes(from current: UsageSettings) -> [String] {
        let next = merged(into: current)
        var lines: [String] = []
        if next.autoSync != current.autoSync { lines.append(next.autoSync ? L("自动扫描会话日志：开启") : L("自动扫描会话日志：关闭")) }
        if next.refreshInterval != current.refreshInterval { lines.append(L("扫描间隔：每 \(next.refreshInterval) 秒")) }
        if next.currency != current.currency { lines.append(L("币种：\(next.currency.settingLabel)")) }
        if next.rateSource != current.rateSource { lines.append(L("汇率来源：\(next.rateSource.settingLabel)")) }
        if next.currency != .USD, next.rate(for: next.currency) != current.rate(for: next.currency) {
            lines.append(L("汇率：1 USD = \(ExchangeRates.text(next.rate(for: next.currency))) \(next.currency.rawValue)"))
        } else if next.exchangeRates != current.exchangeRates {
            lines.append(L("手动填写的汇率"))
        }
        if next.todayItems != current.todayItems { lines.append(L("面板今日用量：\(TodayItem.summary(next.todayItems))")) }
        if next.trendChart != current.trendChart { lines.append(L("趋势图样式：\(next.trendChart.settingLabel)")) }
        return lines
    }
}

// 设置项在界面中的写法，与 cc-switch 的中文文案一致
extension DisplayCurrency { var settingLabel: String { "\(rawValue) · \(name)" } }
extension RateSource { var settingLabel: String { self == .auto ? L("自动获取") : L("手动填写") } }
extension TrendChartType { var settingLabel: String { self == .bar ? L("柱形图") : L("曲线面积图") } }

extension TodayItem {
    var settingLabel: String {
        switch self {
        case .cost: return L("金额")
        case .tokens: return L("Token")
        case .requests: return L("请求数")
        case .hitRate: return L("缓存命中率")
        }
    }

    static func summary(_ items: [TodayItem]) -> String { items.isEmpty ? L("不显示") : items.map(\.settingLabel).joined(separator: " + ") }
}
