import Foundation

/// 会存入记录或用于匹配的文字（干预的原因、没有名称的会话等）：始终以中文原文保存，读取时才译为当前语言，
/// 因此切换语言后较早的记录随之改变，据以比较的内容则不变。原文由 $ 取得。
///
/// 译文列在 English.recorded 中。保存的是填入后的整句，据其中的数字与工具名称找回原来的键。
@propertyWrapper
struct Recorded: Codable, Hashable {
    private var original: String

    init(wrappedValue: String) { original = wrappedValue }
    var wrappedValue: String {
        get { Self.text(original) }
        set { original = newValue }
    }
    var projectedValue: String { original }

    init(from decoder: Decoder) throws { original = try decoder.singleValueContainer().decode(String.self) }
    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(original)
    }

    /// 供保存的原文。
    static func L(_ phrase: Phrase) -> String { phrase.text(in: .chinese) }

    static func text(_ original: String, in language: Language = .current) -> String {
        guard language != .chinese else { return original }
        // 原因之后可能附有另一句，见 PerformanceModel.carryOut
        let parts = original.components(separatedBy: "；").map { translate($0, language) } // 不译
        return parts.contains(nil) ? original : parts.compactMap { $0 }.joined(separator: "; ")
    }

    private static func translate(_ text: String, _ language: Language) -> String? {
        if let found = English.recorded[text] { return found }
        // 更名之前保存的
        if text.hasPrefix("SessionHelper ") { return translate("Sessions Helper " + text.dropFirst("SessionHelper ".count), language) }
        var key = "", values: [String] = [], rest = text[...]
        while let found = rest.range(of: "[0-9]+|" + Tool.allCases.map { "\\b\($0.name)\\b" }.joined(separator: "|"), options: .regularExpression) {
            key += rest[..<found.lowerBound] + "{\(values.count)}"
            values.append(String(rest[found]))
            rest = rest[found.upperBound...]
        }
        guard !values.isEmpty, English.recorded[key + rest] != nil else { return nil }
        return Phrase(key: key + rest, values: values).text(in: language)
    }
}
