import Foundation

// 移植自 cc-switch（MIT）的 src/components/usage/format.ts，显示规则保持一致。

/// 库中金额一律为美元，仅在显示时换算。
struct MoneyFormat: Equatable {
    var currency: DisplayCurrency = .USD
    var rate: Double = 1

    /// 固定小数位：$1.23、¥8.36。换算后的金额最多两位小数；过小的金额改写两位有效数字，避免显示为 0。
    func full(_ usd: Double?, digits: Int) -> String {
        guard let usd, usd.isFinite else { return "--" }
        let value = usd * rate
        let shown = currency == .USD ? digits : max(0, min(digits - currency.fewerDigits, 2))
        let fixed = String(format: "%.\(shown)f", value)
        if shown < digits, value != 0, Double(fixed) == 0 { return currency.symbol + Self.plain(value, significant: 2) }
        return currency.symbol + Self.grouped(fixed)
    }

    /// 按大小取位数并去掉末尾的 0：$0.0081、$0.012、$1.25
    func compact(_ usd: Double) -> String {
        let value = usd * rate
        if value < 0.01 { return currency.symbol + Self.trimmed(value, digits: 4) }
        if value < 1 { return currency.symbol + Self.trimmed(value, digits: 3) }
        return currency.symbol + Self.grouped(String(format: "%.2f", value))
    }

    /// 用于狭窄处：100 以上不带小数。
    func short(_ usd: Double?) -> String {
        guard let usd else { return "--" }
        return full(usd, digits: abs(usd * rate) >= 100 ? 0 : 2)
    }

    /// 坐标轴刻度：传入的值已换算为显示币种。
    func tick(_ value: Double) -> String { currency.symbol + Self.grouped(Self.trimmed(value, digits: 6)) }

    static func trimmed(_ value: Double, digits: Int) -> String {
        var text = String(format: "%.\(digits)f", value)
        guard text.contains(".") else { return text }
        while text.hasSuffix("0") { text.removeLast() }
        if text.hasSuffix(".") { text.removeLast() }
        return text == "-0" ? "0" : text
    }

    static func plain(_ value: Double, significant: Int) -> String {
        guard value != 0 else { return "0" }
        let digits = max(0, significant - 1 - Int(floor(log10(abs(value)))))
        return trimmed(value, digits: min(digits, 12))
    }

    static func grouped(_ fixed: String) -> String {
        let parts = fixed.split(separator: ".", omittingEmptySubsequences: false)
        let negative = parts[0].hasPrefix("-")
        let digits = Array(negative ? parts[0].dropFirst() : parts[0])
        var whole = ""
        for (i, d) in digits.enumerated() {
            if i > 0, (digits.count - i) % 3 == 0 { whole.append(",") }
            whole.append(d)
        }
        return (negative ? "-" : "") + whole + (parts.count > 1 ? "." + parts[1] : "")
    }
}

enum UsageFormat {
    static func integer(_ value: Int?) -> String { value.map { MoneyFormat.grouped(String($0)) } ?? "--" }

    /// 1 万以下写全，以上最多 3 位有效数字：48.2K、189K、18.2M。
    static func tokens(_ value: Int?) -> String {
        guard let value else { return "--" }
        let number = Double(value), size = abs(number)
        if size < 10_000 { return integer(value) }
        let units: [(Double, String)] = [(1e9, "B"), (1e6, "M"), (1e3, "K")]
        for (i, (unit, suffix)) in units.enumerated() where size >= unit {
            let scaled = threeDigits(number / unit)
            // 999.95K 进位为 1000K 时改用上一级单位
            if abs(scaled) >= 1000, i > 0 { return MoneyFormat.trimmed(threeDigits(number / units[i - 1].0), digits: 3) + units[i - 1].1 }
            return MoneyFormat.trimmed(scaled, digits: 3) + suffix
        }
        return integer(value)
    }

    private static func threeDigits(_ value: Double) -> Double {
        guard value != 0 else { return 0 }
        let factor = pow(10, 2 - floor(log10(abs(value))))
        return (value * factor).rounded() / factor
    }

    /// 大数字的中文写法：3.25 亿、48.2 万
    static func tokensInWords(_ value: Int, decimals: Int = 1) -> String {
        guard value > 0 else { return "0" }
        if value >= 100_000_000 { return String(format: "%.2f 亿", Double(value) / 1e8) }
        if value >= 10_000 { return String(format: "%.\(decimals)f 万", Double(value) / 1e4) }
        return integer(value)
    }

    /// rate 为 0–1；四舍五入到 100.0 时写作 100%。
    static func percent(_ rate: Double) -> String {
        let percent = max(0, min(100, rate * 100))
        return String(format: percent >= 99.95 ? "%.0f%%" : "%.1f%%", percent)
    }

    static func speed(_ tokensPerSecond: Double?) -> String? {
        tokensPerSecond.map { $0 >= 1 ? String(Int($0.rounded())) : String(format: "%.1f", $0) }
    }

    /// 1.9 秒、2 分 5 秒
    static func seconds(_ value: Double) -> String {
        value < 60 ? String(format: value < 10 ? "%.1f 秒" : "%.0f 秒", value) : "\(Int(value) / 60) 分 \(Int(value) % 60) 秒"
    }

    static func firstToken(_ milliseconds: Double?) -> String? {
        guard let milliseconds, milliseconds >= 0 else { return nil }
        return String(format: "%.1fs", milliseconds / 1000)
    }

    /// 汇总速度：总输出 ÷ 总时长。
    static func aggregateSpeed(output: Int?, milliseconds: Int?) -> Double? {
        guard let output, let milliseconds, output > 0, milliseconds > 0 else { return nil }
        return Double(output) / (Double(milliseconds) / 1000)
    }

    static func ago(_ date: Date, now: Date = Date()) -> String {
        let minutes = max(0, Int(now.timeIntervalSince(date) / 60))
        if minutes < 1 { return "刚刚" }
        if minutes < 60 { return "\(minutes) 分钟前" }
        if minutes < 1440 { return "\(minutes / 60) 小时前" }
        return "\(minutes / 1440) 天前"
    }
}

extension RequestLog {
    /// 由会话日志导入，而非路由服务记录。
    var isFromSessionLog: Bool { dataSource.map { !$0.isEmpty && $0 != "proxy" } ?? false }
    private var succeeded: Bool { (200..<300).contains(statusCode) }

    /// 精确速度：仅限路由服务记录、有首字时间的请求。
    var tokensPerSecond: Double? {
        guard succeeded, !isFromSessionLog, outputTokens >= 100, let firstTokenMs, firstTokenMs >= 0 else { return nil }
        let generation = latencyMs - firstTokenMs
        guard generation >= 100, outputTokens * 1000 <= 10_000 * generation else { return nil }
        return Double(outputTokens) / (Double(generation) / 1000)
    }

    /// 估算速度：会话日志没有首字计时，按整段耗时计算。
    var estimatedTokensPerSecond: Double? {
        guard succeeded, isFromSessionLog, outputTokens >= 200, latencyMs >= 1000, outputTokens * 1000 <= 10_000 * latencyMs else { return nil }
        return Double(outputTokens) / (Double(latencyMs) / 1000)
    }

    /// 有用量但没有价格。
    var isUnpriced: Bool {
        succeeded && inputTokens + outputTokens + cacheReadTokens + cacheCreationTokens > 0 && costMultiplier.value != 0 && totalCostUsd.value == 0
    }
}
