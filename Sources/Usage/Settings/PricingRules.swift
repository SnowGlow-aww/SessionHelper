import Foundation

// 移植自 cc-switch（MIT）的 src/components/usage/PricingConfigPanel.tsx 与 PricingEditModal.tsx

enum PricingRules {
    /// $4.00、$0.075：至少两位小数，最多四位，去掉多余的 0。
    static func unitPrice(_ text: String) -> String {
        guard let value = Double(text), value.isFinite else { return "$" + text }
        var fixed = String(format: "%.4f", value)
        while fixed.hasSuffix("0"), let point = fixed.firstIndex(of: "."), fixed.distance(from: point, to: fixed.endIndex) > 3 { fixed.removeLast() }
        return "$" + fixed
    }

    /// 模型 ID 或显示名称的开头或任意词首与查询内容一致即为匹配，不区分大小写；与模型 ID 完全一致的排在最前。
    static func filter(_ rows: [ModelPricing], query: String) -> [ModelPricing] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !needle.isEmpty else { return rows }
        var matches = rows.filter { startsWord($0.modelId, needle) || startsWord($0.displayName, needle) }
        if let exact = matches.firstIndex(where: { $0.modelId.lowercased() == needle }), exact > 0 { matches.insert(matches.remove(at: exact), at: 0) }
        return matches
    }

    private static let separators: Set<Character> = ["-", ".", "_", "/"]

    private static func startsWord(_ text: String, _ needle: String) -> Bool {
        let text = text.lowercased()
        return text.indices.contains { i in
            let boundary = i == text.startIndex || { $0.isWhitespace || separators.contains($0) }(text[text.index(before: i)])
            return boundary && text[i...].hasPrefix(needle)
        }
    }

    /// 核心库只接受普通写法的非负十进制数，不接受正负号与科学计数法。
    static func isPrice(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespaces).range(of: "^[0-9]+(\\.[0-9]+)?$", options: .regularExpression) != nil
    }

    /// 保存前的检查；没有问题时返回 nil。
    static func problem(_ p: ModelPricing) -> String? {
        if p.modelId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return L("请填写模型 ID") }
        if p.displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return L("请填写显示名称") }
        let prices = [p.inputCostPerMillion, p.outputCostPerMillion, p.cacheReadCostPerMillion, p.cacheCreationCostPerMillion]
        return prices.allSatisfy(isPrice) ? nil : L("价格必须为非负数")
    }

    static func trimmed(_ p: ModelPricing) -> ModelPricing {
        func t(_ s: String) -> String { s.trimmingCharacters(in: .whitespacesAndNewlines) }
        return ModelPricing(modelId: t(p.modelId), displayName: t(p.displayName), inputCostPerMillion: t(p.inputCostPerMillion), outputCostPerMillion: t(p.outputCostPerMillion),
                            cacheReadCostPerMillion: t(p.cacheReadCostPerMillion), cacheCreationCostPerMillion: t(p.cacheCreationCostPerMillion))
    }

    /// OpenCode 的免费渠道以 -free 结尾，费用本就为 0。
    static func isFree(_ model: String) -> Bool { ModelCatalog.normalizedID(model).hasSuffix("-free") }

    /// 有用量但没有价格的模型，用量多的在前。价格表中已有同名模型的不算：其价格为 0 是用户的设定。
    static func unpriced(_ models: [ModelStats], pricing: [ModelPricing]) -> [ModelStats] {
        let known = Set(pricing.map { ModelCatalog.normalizedID($0.modelId) })
        return models.filter { model in
            let id = ModelCatalog.normalizedID(model.model)
            return model.totalTokens > 0 && model.totalCost.value == 0 && !["", "unknown", "null", "none"].contains(id) && !known.contains(id) && !isFree(id)
        }.sorted { $0.totalTokens > $1.totalTokens }
    }
}
