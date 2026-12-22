import Foundation

// 移植自 cc-switch（MIT）的 src-tauri/src/services/exchange_rates.rs 与 src/hooks/useAutoExchangeRates.ts

/// 1 美元折合各显示币种的汇率。两个来源均每天更新一次，主来源不可用时改用备用来源。
struct ExchangeRates: Equatable {
    var rates: [String: Double]
    var fetchedAt: Date
    /// 实际取得数据的来源，用于界面署名
    var source: String

    private struct Source {
        var name: String
        var url: URL
        var parse: (Data) -> [String: Double]?
    }

    private static let sources = [
        Source(name: "open.er-api.com", url: URL(string: "https://open.er-api.com/v6/latest/USD")!, parse: parseOpenERAPI),
        Source(name: "floatrates.com", url: URL(string: "https://www.floatrates.com/daily/usd.json")!, parse: parseFloatRates),
    ]

    /// 依次尝试各来源，采用第一个能够解析的结果。
    static func fetch(get: WebFetch = Web.get, now: () -> Date = Date.init) async throws -> ExchangeRates {
        var failures: [String] = []
        for source in sources {
            do {
                guard let rates = source.parse(try await get(source.url)) else { throw UsageError(message: L("返回的内容无法解析")) }
                return ExchangeRates(rates: rates, fetchedAt: now(), source: source.name)
            } catch {
                failures.append(L("\(source.name)：\(error.localizedDescription)"))
            }
        }
        throw UsageError(message: L("获取汇率失败（\(failures.joined(separator: L("；")))）"))
    }

    /// {"result":"success","rates":{"CNY":6.67,…}}
    static func parseOpenERAPI(_ data: Data) -> [String: Double]? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any], object["result"] as? String == "success",
              let rates = object["rates"] as? [String: Any] else { return nil }
        return usable(rates.compactMapValues(jsonNumber))
    }

    /// {"cny":{"rate":"6.67",…},…}，数值可能是字符串
    static func parseFloatRates(_ data: Data) -> [String: Double]? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        return usable(object.compactMapValues { entry in
            let rate = (entry as? [String: Any])?["rate"]
            return jsonNumber(rate) ?? (rate as? String).flatMap { Double($0.trimmingCharacters(in: .whitespaces)) }
        })
    }

    /// 仅保留界面提供的币种，并去掉无效的数值。
    private static func usable(_ raw: [String: Double]) -> [String: Double]? {
        var result: [String: Double] = [:]
        for (code, rate) in raw {
            guard let currency = DisplayCurrency(rawValue: code.uppercased()), currency != .USD, isValid(rate) else { continue }
            result[currency.rawValue] = rate
        }
        return result.isEmpty ? nil : result
    }

    static func isValid(_ rate: Double) -> Bool { rate.isFinite && rate > 0 }

    /// 仅在用户选择自动获取、且以其他币种显示时才需要联网。
    static func isDue(_ settings: UsageSettings, now: Date = Date()) -> Bool {
        settings.currency != .USD && settings.needsRates(now: now)
    }

    func apply(to settings: inout UsageSettings) {
        settings.autoExchangeRates = rates
        settings.rateFetchedAt = fetchedAt
        settings.rateProvider = source
    }

    /// open.er-api.com 的免费条款要求署名 ExchangeRate-API；使用备用来源时署其自身名称。
    static func attribution(_ source: String?) -> (name: String, url: URL) {
        source == "floatrates.com"
            ? ("FloatRates", URL(string: "https://www.floatrates.com/")!)
            : ("ExchangeRate-API", URL(string: "https://www.exchangerate-api.com/")!)
    }

    /// 汇率的完整写法，不丢失手动填写的位数：7、6.8、0.000123
    static func text(_ rate: Double) -> String {
        rate == rate.rounded() && abs(rate) < 1e15 ? String(Int(rate)) : "\(rate)"
    }
}

extension UsageSettings {
    /// 手动模式下该币种的汇率：填写过的值，或预设值。
    func manualRate(for currency: DisplayCurrency) -> Double {
        exchangeRates[currency.rawValue].flatMap { ExchangeRates.isValid($0) ? $0 : nil } ?? currency.defaultRate
    }

    /// 保存手动填写的汇率；不是大于 0 的数字时返回 false，不作改动。
    /// 未改动时不写入：预设汇率不落入设置，以后调整预设值时仍能随之变化。
    mutating func setManualRate(_ text: String, for currency: DisplayCurrency) -> Bool {
        guard let rate = Double(text.trimmingCharacters(in: .whitespaces)), ExchangeRates.isValid(rate) else { return false }
        if rate != manualRate(for: currency) { exchangeRates[currency.rawValue] = rate }
        return true
    }

    /// 勾选或取消“今日”的一项：按固定次序保存，选满后不再增加。
    mutating func setToday(_ item: TodayItem, _ on: Bool) {
        let next = TodayItem.allCases.filter { $0 == item ? on : todayItems.contains($0) }
        if next.count <= TodayItem.limit { todayItems = next }
    }
}

/// JSON 中的数字；布尔值与其他类型不算。
func jsonNumber(_ value: Any?) -> Double? {
    guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() else { return nil }
    return number.doubleValue
}
