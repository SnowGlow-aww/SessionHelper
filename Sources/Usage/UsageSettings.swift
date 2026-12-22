import Foundation

// 与 cc-switch（MIT）的 UsageDisplaySettings 及 src/components/usage/format.ts 中的取值规则对应。

enum DisplayCurrency: String, Codable, CaseIterable, Identifiable {
    case USD, CNY, EUR, JPY, TWD, TRY, KRW, THB

    var id: String { rawValue }

    var symbol: String {
        switch self {
        case .USD: return "$"
        case .CNY, .JPY: return "¥"
        case .EUR: return "€"
        case .TWD: return "NT$"
        case .TRY: return "₺"
        case .KRW: return "₩"
        case .THB: return "฿"
        }
    }

    var name: String {
        switch self {
        case .USD: return L("美元")
        case .CNY: return L("人民币")
        case .EUR: return L("欧元")
        case .JPY: return L("日元")
        case .TWD: return L("新台币")
        case .TRY: return L("土耳其里拉")
        case .KRW: return L("韩元")
        case .THB: return L("泰铢")
        }
    }

    /// 未填写汇率、也尚未自动取到时的初始值。
    var defaultRate: Double {
        switch self {
        case .USD: return 1
        case .CNY: return 6.8
        case .EUR: return 0.87
        case .JPY: return 158
        case .TWD: return 32
        case .TRY: return 48
        case .KRW: return 1325
        case .THB: return 33.5
        }
    }

    /// 面额大的币种少显示两位小数。
    var fewerDigits: Int { self == .JPY || self == .KRW ? 2 : 0 }
}

enum RateSource: String, Codable, CaseIterable { case auto, manual }
enum TrendChartType: String, Codable, CaseIterable { case bar, area }

enum TodayItem: String, Codable, CaseIterable, Identifiable {
    case cost, tokens, requests, hitRate
    var id: String { rawValue }
    static let limit = 2
}

struct UsageSettings: Codable, Equatable {
    /// 定期扫描会话日志。关闭后仅在手动同步时扫描。
    var autoSync = true
    /// 打开用量窗口时的扫描间隔（秒）
    var refreshInterval = 60
    /// 未打开用量窗口时的扫描间隔（分钟）
    var backgroundMinutes = 10
    /// 请求明细保留的天数，更早的只保留每日合计
    var retainDays = 30
    var currency = DisplayCurrency.USD
    /// 手动填写的汇率：1 美元折合多少，按币种保存
    var exchangeRates: [String: Double] = [:]
    var rateSource = RateSource.manual
    var autoExchangeRates: [String: Double] = [:]
    var rateFetchedAt: Date?
    var rateProvider: String?
    /// 面板顶部“今日”显示的项目，最多两项；为空则不显示
    var todayItems: [TodayItem] = [.cost]
    var trendChart = TrendChartType.bar

    init() {}

    /// 逐项读取：缺少或无法识别的项采用默认值，不影响其他项。
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        func read<T: Decodable>(_ key: CodingKeys, _ fallback: T) -> T { (try? c.decodeIfPresent(T.self, forKey: key)) ?? fallback }
        autoSync = read(.autoSync, true)
        refreshInterval = read(.refreshInterval, 60)
        refreshInterval = min(max(refreshInterval, 5), 3600)
        backgroundMinutes = min(max(read(.backgroundMinutes, 10), 1), 1440)
        retainDays = min(max(read(.retainDays, 30), 1), 3650)
        currency = read(.currency, .USD)
        exchangeRates = read(.exchangeRates, [:])
        rateSource = read(.rateSource, .manual)
        autoExchangeRates = read(.autoExchangeRates, [:])
        rateFetchedAt = (try? c.decodeIfPresent(Date.self, forKey: .rateFetchedAt)) ?? nil
        rateProvider = (try? c.decodeIfPresent(String.self, forKey: .rateProvider)) ?? nil
        todayItems = Array(read(.todayItems, [TodayItem.cost]).prefix(TodayItem.limit))
        trendChart = read(.trendChart, .bar)
    }

    /// 选定币种的汇率：自动模式优先采用自动取得的值，其次为手动填写的值。
    func rate(for currency: DisplayCurrency) -> Double {
        if currency == .USD { return 1 }
        let manual = exchangeRates[currency.rawValue], automatic = autoExchangeRates[currency.rawValue]
        let candidates = rateSource == .auto ? [automatic, manual] : [manual]
        return candidates.compactMap { $0 }.first { $0.isFinite && $0 > 0 } ?? currency.defaultRate
    }

    /// 自动模式下从未取得、或已超过半天，需要重新获取。
    func needsRates(now: Date = Date()) -> Bool {
        guard rateSource == .auto else { return false }
        guard let rateFetchedAt else { return true }
        return now.timeIntervalSince(rateFetchedAt) >= 12 * 3600
    }

    var money: MoneyFormat { MoneyFormat(currency: currency, rate: rate(for: currency)) }
}
