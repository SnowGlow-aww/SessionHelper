import Foundation

// 移植自 cc-switch（MIT）的 src/lib/modelsDev.ts、src/lib/modelInfoDev.ts 与 src/lib/modelsDevPricing.ts

/// 公开的模型价格目录。
enum CatalogSource: String, CaseIterable, Identifiable {
    case modelsDev = "models.dev"
    case modelInfoDev = "modelinfo.dev"

    var id: String { rawValue }

    init(saved: String?) { self = saved == CatalogSource.modelInfoDev.rawValue ? .modelInfoDev : .modelsDev }

    static let modelInfoPrefix = "modelinfo:"

    /// 所选模型的键是否属于本目录。
    func owns(_ key: String) -> Bool { key.hasPrefix(Self.modelInfoPrefix) == (self == .modelInfoDev) }
}

struct CatalogEntry: Identifiable, Hashable {
    var key: String
    var providerID: String
    var providerName: String
    var modelID: String
    var normalizedID: String
    var modelName: String
    var releaseDate: String
    var input: Double
    var output: Double
    /// nil 表示目录没有公布此项价格，不等于免费
    var cacheRead: Double?
    var cacheWrite: Double?
    /// 供搜索使用的小写文字
    var haystack: String

    var id: String { key }

    init(key: String, providerID: String, providerName: String, modelID: String, normalizedID: String, modelName: String, releaseDate: String,
         input: Double, output: Double, cacheRead: Double?, cacheWrite: Double?) {
        self.key = key
        self.providerID = providerID
        self.providerName = providerName
        self.modelID = modelID
        self.normalizedID = normalizedID
        self.modelName = modelName
        self.releaseDate = releaseDate
        self.input = input
        self.output = output
        self.cacheRead = cacheRead
        self.cacheWrite = cacheWrite
        haystack = [modelID, normalizedID, modelName, providerName].joined(separator: "\n").lowercased()
    }
}

enum ModelCatalog {
    // MARK: 获取与解析

    static func fetch(_ source: CatalogSource, get: @escaping WebFetch = Web.get) async throws -> [CatalogEntry] {
        @Sendable func load(_ address: String) async throws -> Data {
            do { return try await get(URL(string: address)!) } catch { throw UsageError(message: L("无法从 \(source.rawValue) 获取数据：\(error.localizedDescription)")) }
        }
        switch source {
        case .modelsDev:
            return try parseModelsDev(await load("https://models.dev/api.json"))
        case .modelInfoDev:
            async let models = load("https://modelinfo.dev/v1/models")
            // 供应商名称仅用于显示，取不到时以供应商 ID 代替
            async let vendors = try? load("https://modelinfo.dev/v1/vendors")
            return try parseModelInfo(models: await models, vendors: await vendors)
        }
    }

    static func parseModelsDev(_ data: Data) throws -> [CatalogEntry] {
        guard let providers = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw unreadable(.modelsDev) }
        var entries: [CatalogEntry] = []
        for (providerID, value) in providers {
            guard let provider = value as? [String: Any] else { continue }
            let providerName = text(provider["name"]) ?? providerID
            for (modelID, value) in provider["models"] as? [String: Any] ?? [:] {
                let model = value as? [String: Any] ?? [:]
                if text(model["status"])?.lowercased() == "deprecated" { continue }
                guard onlyTextOutput(model["modalities"]), !hasNonTextMarker(modelID, text(model["name"])) else { continue }
                let cost = model["cost"] as? [String: Any]
                let input = jsonNumber(cost?["input"]), output = jsonNumber(cost?["output"])
                guard input != nil || output != nil else { continue }
                let normalized = normalizedID(modelID)
                guard !normalized.isEmpty else { continue }
                entries.append(CatalogEntry(
                    key: "\(providerID)/\(modelID)", providerID: providerID, providerName: providerName, modelID: modelID, normalizedID: normalized,
                    modelName: text(model["name"]) ?? modelID, releaseDate: model["release_date"] as? String ?? "", input: input ?? 0, output: output ?? 0,
                    cacheRead: jsonNumber(cost?["cache_read"]) ?? 0, cacheWrite: jsonNumber(cost?["cache_write"]) ?? 0))
            }
        }
        return sorted(entries)
    }

    static func parseModelInfo(models: Data, vendors: Data?) throws -> [CatalogEntry] {
        guard let list = items(models) else { throw unreadable(.modelInfoDev) }
        var names: [String: String] = [:]
        for vendor in vendors.flatMap(items) ?? [] {
            if let id = text(vendor["id"]), let name = trimmed(vendor["name"]) { names[id] = name }
        }
        let textAPIs: Set = ["chat", "responses", "messages", "completions", "generate", "interactions"]
        var entries: [CatalogEntry] = []
        for model in list {
            guard let modelID = model["id"] as? String, trimmed(modelID) != nil else { continue }
            let info = model["info"] as? [String: Any]
            if let status = text(info?["status"])?.lowercased(), status == "deprecated" || status == "retired" { continue }
            guard onlyTextOutput(model["modalities"]), !hasNonTextMarker(modelID, text(model["name"])) else { continue }
            let apis = strings((model["api"] as? [String: Any])?["types"])
            if !apis.isEmpty, textAPIs.isDisjoint(with: apis) { continue }
            let price = (model["prices"] as? [Any] ?? []).lazy.compactMap { $0 as? [String: Any] }.first {
                text($0["currency"])?.uppercased() == "USD" && text($0["unit"]) == "1M_tokens" && (jsonNumber($0["input"]) != nil || jsonNumber($0["output"]) != nil)
            }
            guard let price else { continue }
            let normalized = normalizedID(modelID)
            guard !normalized.isEmpty else { continue }
            let providerID = trimmed(model["owned_by"]) ?? "unknown"
            entries.append(CatalogEntry(
                key: "\(CatalogSource.modelInfoPrefix)\(providerID)/\(modelID)", providerID: providerID, providerName: names[providerID] ?? providerID, modelID: modelID, normalizedID: normalized,
                modelName: trimmed(model["name"]) ?? modelID, releaseDate: info?["release_date"] as? String ?? "", input: jsonNumber(price["input"]) ?? 0, output: jsonNumber(price["output"]) ?? 0,
                cacheRead: jsonNumber(price["cache_read"]), cacheWrite: jsonNumber(price["cache_write"])))
        }
        return sorted(entries)
    }

    private static func unreadable(_ source: CatalogSource) -> UsageError { UsageError(message: L("\(source.rawValue) 返回的内容无法解析")) }

    private static func items(_ data: Data) -> [[String: Any]]? {
        ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any]).flatMap { $0["data"] as? [Any] }?.compactMap { $0 as? [String: Any] }
    }

    private static func text(_ value: Any?) -> String? { (value as? String).flatMap { $0.isEmpty ? nil : $0 } }

    private static func trimmed(_ value: Any?) -> String? { text((value as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)) }

    private static func strings(_ value: Any?) -> [String] { (value as? [Any] ?? []).compactMap { ($0 as? String)?.lowercased() } }

    private static let nonTextMarkers = ["audio", "deprecated", "embedding", "image", "moderation", "realtime", "transcribe", "tts", "video"]
    private static let nonTextOutputs: Set = ["3d", "audio", "embedding", "image", "score", "video"]

    private static func hasNonTextMarker(_ modelID: String, _ name: String?) -> Bool {
        let searchable = "\(modelID) \(name ?? "")".lowercased()
        return nonTextMarkers.contains { searchable.contains($0) }
    }

    private static func onlyTextOutput(_ modalities: Any?) -> Bool {
        let output = strings((modalities as? [String: Any])?["output"])
        return output.isEmpty || output.contains("text") && nonTextOutputs.isDisjoint(with: output)
    }

    /// 最新发布的在前。日期与名称都相同时依次按供应商与模型 ID 排列，使同样的数据总是得到同样的次序。
    private static func sorted(_ entries: [CatalogEntry]) -> [CatalogEntry] {
        entries.sorted { a, b in
            if a.releaseDate != b.releaseDate { return a.releaseDate > b.releaseDate }
            let names = byName(a.modelName, b.modelName)
            if names != .orderedSame { return names == .orderedAscending }
            return (a.providerID, a.modelID) < (b.providerID, b.modelID)
        }
    }

    private static let english = Locale(identifier: "en")
    static func byName(_ a: String, _ b: String) -> ComparisonResult { a.compare(b, locale: english) }

    // MARK: 模型 ID 与价格的写法

    /// 去掉命名空间前缀（vendor/）、冒号后缀与 [1m] 标记并改为小写，使同一模型在不同供应商处的写法一致。
    static func normalizedID(_ modelID: String) -> String {
        let last = modelID.split(separator: "/", omittingEmptySubsequences: false).last ?? ""
        let base = last.split(separator: ":", omittingEmptySubsequences: false).first ?? ""
        var result = base.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "@", with: "-").lowercased()
        if result.hasSuffix("[1m]") { result = String(result.dropLast(4)).trimmingCharacters(in: .whitespacesAndNewlines) }
        return result
    }

    /// 写入价格表的十进制字符串：最多六位小数，不使用科学计数法。
    static func price(_ value: Double) -> String {
        guard value.isFinite, value > 0, value < 1e12 else { return "0" }
        return MoneyFormat.trimmed(value, digits: 6)
    }

    /// 目录列表中显示的价格；未公布的写作“—”，不可写成 $0。
    static func priceLabel(_ value: Double?) -> String { value.map { "$" + price($0) } ?? "—" }

    // MARK: 常用模型与同步范围

    private struct Family {
        var modelsDev: String
        var modelInfo: String
        var prefixes: [String]
    }

    private static let families = [
        Family(modelsDev: "anthropic", modelInfo: "anthropic", prefixes: ["claude-"]),
        Family(modelsDev: "openai", modelInfo: "openai", prefixes: ["gpt-", "o1-", "o3-", "o4-"]),
        Family(modelsDev: "google", modelInfo: "google", prefixes: ["gemini-"]),
        Family(modelsDev: "xai", modelInfo: "xai", prefixes: ["grok-"]),
        Family(modelsDev: "deepseek", modelInfo: "deepseek", prefixes: ["deepseek-"]),
        Family(modelsDev: "alibaba", modelInfo: "alibaba", prefixes: ["qwen"]),
        Family(modelsDev: "xiaomi", modelInfo: "xiaomi", prefixes: ["mimo-"]),
        Family(modelsDev: "longcat", modelInfo: "meituan", prefixes: ["longcat-"]),
        Family(modelsDev: "moonshotai", modelInfo: "moonshot", prefixes: ["kimi-"]),
        Family(modelsDev: "minimax-cn", modelInfo: "minimax", prefixes: ["minimax-m"]),
        Family(modelsDev: "zai", modelInfo: "zhipu", prefixes: ["glm-"]),
    ]
    private static let familyLimit = 6
    /// 行业版与通用版同价且成批发布，计入会占满每个系列的名额；仍可手动选择。
    private static let industrySuffixes = ["-healthcare", "-legal"]

    /// 每个系列取最近发布的几个模型。
    static func commonModels(_ entries: [CatalogEntry], source: CatalogSource) -> [CatalogEntry] {
        families.flatMap { family in
            let provider = source == .modelsDev ? family.modelsDev : family.modelInfo
            return entries.lazy.filter { entry in
                guard entry.providerID == provider else { return false }
                let id = entry.modelID.lowercased()
                return family.prefixes.contains { id.hasPrefix($0) } && !industrySuffixes.contains { id.hasSuffix($0) }
            }.prefix(familyLimit)
        }
    }

    /// 取消勾选常用模型是为了保留本地价格。价格表中每个规范化 ID 只有一行、不分目录，因此在一个目录中取消勾选的模型，更换目录后同样不会自动同步。
    static func excludedIDs(_ keys: some Sequence<String>) -> Set<String> { Set(keys.map(normalizedID)) }

    static func selection(_ entries: [CatalogEntry], config: ModelsDevSyncConfig, source: CatalogSource) -> [CatalogEntry] {
        let explicit = Set(config.selectedModelKeys), excluded = excludedIDs(config.excludedCommonModelKeys)
        let common = config.includeCommonModels ? Set(commonModels(entries, source: source).map(\.key)) : []
        return entries.filter { explicit.contains($0.key) || common.contains($0.key) && !excluded.contains($0.normalizedID) }
    }

    /// 转为要写入的价格；同一规范化 ID 只取第一个。未公布的缓存价格沿用 current 中已有的值，没有时才写 0。
    static func pricing(_ entries: [CatalogEntry], current: [ModelPricing]) -> [ModelPricing] {
        let existing = Dictionary(current.map { ($0.modelId, $0) }) { first, _ in first }
        var seen: Set<String> = []
        return entries.filter { seen.insert($0.normalizedID).inserted }.map { entry in
            let row = existing[entry.normalizedID]
            return ModelPricing(modelId: entry.normalizedID, displayName: entry.modelName, inputCostPerMillion: price(entry.input), outputCostPerMillion: price(entry.output),
                                cacheReadCostPerMillion: entry.cacheRead.map(price) ?? row?.cacheReadCostPerMillion ?? "0",
                                cacheCreationCostPerMillion: entry.cacheWrite.map(price) ?? row?.cacheCreationCostPerMillion ?? "0")
        }
    }
}

/// 目录列表的筛选条件。
struct CatalogFilter: Equatable {
    var query = ""
    var providerID: String?

    var isActive: Bool { providerID != nil || !needle.isEmpty }
    private var needle: String { query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }

    func apply(_ entries: [CatalogEntry]) -> [CatalogEntry] {
        guard isActive else { return entries }
        let needle = needle
        return entries.filter { (providerID == nil || $0.providerID == providerID) && (needle.isEmpty || $0.haystack.contains(needle)) }
    }

    /// 出现过的供应商，按名称排列。
    static func providers(_ entries: [CatalogEntry]) -> [(id: String, name: String)] {
        var seen: Set<String> = []
        return entries.filter { seen.insert($0.providerID).inserted }.map { ($0.providerID, $0.providerName) }
            .sorted { ModelCatalog.byName($0.name, $1.name) == .orderedAscending }
    }
}
