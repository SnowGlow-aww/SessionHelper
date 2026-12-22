import Foundation

/// 界面语言。原文为简体中文，译文见 English 开头的各文件；没有译文的显示原文。
enum Language: String {
    case chinese = "zh-Hans", english = "en"

    /// 设置中的选择
    enum Choice: String, Codable, CaseIterable {
        case system, chinese = "zh-Hans", english = "en"
        /// 语言以其自身的名称列出，任何语言下都能认出
        var title: String { self == .system ? L("跟随系统") : self == .chinese ? "简体中文" : "English" }
        /// preferred 为系统或浏览器的语言，按优先次序
        func resolve(_ preferred: [String] = Locale.preferredLanguages) -> Language {
            switch self {
            case .chinese: return .chinese
            case .english: return .english
            case .system: return preferred.first.map { $0.lowercased().hasPrefix("zh") } ?? true ? .chinese : .english
            }
        }
    }

    /// 应用目前的语言，随设置改变
    static var application: Language {
        get { lock.withLock { stored } }
        set {
            lock.withLock { stored = newValue }
            usage_core_set_language(newValue.rawValue)
        }
    }
    private static let lock = NSLock()
    nonisolated(unsafe) private static var stored = Language.chinese

    /// 应答手机时可能与应用不同
    @TaskLocal static var override: Language?
    static var current: Language { override ?? application }
    /// 应答手机时，凡会改动应用自身的都在此中进行：由此发出的通知、建立的定时任务仍用应用的语言，不沿用手机的
    static func asApplication<T>(_ work: () throws -> T) rethrows -> T { try $override.withValue(nil, operation: work) }

    /// 日期与数字的格式；十二或二十四小时制依系统设置
    var locale: Locale {
        var parts = Locale.Components(identifier: self == .chinese ? "zh-Hans" : "en_US")
        parts.hourCycle = Locale.current.hourCycle
        return Locale(components: parts)
    }
}

/// 界面文字：以中文原文为键取得当前语言的译文。插入的内容在键中依次写作 {0}、{1}……
///
/// 译文可以调换次序，并按数量区分单复数：“{0} {0|agent|agents}”在 {0} 为 1 时取前者。
func L(_ phrase: Phrase) -> String { phrase.text(in: .current) }

/// 同一个词在不同场合译法不同时，另写明场合；译文的键为“原文#场合”，没有时按原文查找。
func L(_ phrase: Phrase, _ context: String) -> String { phrase.text(in: .current, context) }

struct Phrase: ExpressibleByStringInterpolation {
    let key: String
    let values: [String]

    init(key: String, values: [String]) { (self.key, self.values) = (key, values) }
    init(stringLiteral value: String) { (key, values) = (value, []) }
    init(stringInterpolation: StringInterpolation) { (key, values) = (stringInterpolation.key, stringInterpolation.values) }

    struct StringInterpolation: StringInterpolationProtocol {
        var key = "", values: [String] = []
        init(literalCapacity: Int, interpolationCount: Int) { key.reserveCapacity(literalCapacity + interpolationCount * 3) }
        mutating func appendLiteral(_ literal: String) { key += literal }
        mutating func appendInterpolation(_ value: some Any) {
            key += "{\(values.count)}"
            values.append("\(value)")
        }
    }

    func text(in language: Language, _ context: String? = nil) -> String {
        let source = language == .english ? context.flatMap { English.text[key + "#" + $0] } ?? English.text[key] ?? key : key
        guard !values.isEmpty, source.contains("{") else { return source }
        var result = "", rest = source[...]
        while let open = rest.firstIndex(of: "{"), let close = rest[open...].firstIndex(of: "}") {
            result += rest[..<open]
            let parts = rest[rest.index(after: open)..<close].split(separator: "|", omittingEmptySubsequences: false)
            if let index = parts.first.flatMap({ Int($0) }), values.indices.contains(index), parts.count == 1 || parts.count == 3 {
                result += parts.count == 1 ? values[index] : String(values[index] == "1" ? parts[1] : parts[2])
            } else {
                result += rest[open...close]
            }
            rest = rest[rest.index(after: close)...]
        }
        return result + rest
    }
}

/// 英文译文，按界面分在各文件中；重复的键以先列出的为准。
enum English {
    static let text: [String: String] = parts.reduce(into: [:]) { $0.merge($1) { first, _ in first } }
    private static let parts = [common, settings, sessions, recorded, usage, phone]

    static let common: [String: String] = [
        "跟随系统": "System",
    ]
}
