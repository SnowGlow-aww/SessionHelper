import Foundation
@testable import SessionHelper

// 用量设置的逻辑测试，用例取自 cc-switch 的 tests/ 与 exchange_rates.rs
var failures = 0, checks = 0
func expect(_ ok: @autoclosure () throws -> Bool, _ label: String, line: Int = #line) {
    checks += 1
    if (try? ok()) != true { failures += 1; print("FAIL \(line): \(label)") }
}
func same<T: Equatable>(_ a: T, _ b: T, _ label: String, line: Int = #line) {
    checks += 1
    if a != b { failures += 1; print("FAIL \(line): \(label)\n   got \(a)\n  want \(b)") }
}

func config(_ change: [String: Any] = [:]) -> [String: Any] {
    ["source": "models.dev", "autoSyncEnabled": true, "includeCommonModels": true, "selectedModelKeys": ["relay/custom-model"], "excludedCommonModelKeys": [String](), "lastSyncAt": NSNull(), "lastSyncError": NSNull()]
        .merging(change) { $1 }
}
func syncConfig(selected: [String] = [], excluded: [String] = []) -> ModelsDevSyncConfig {
    ModelsDevSyncConfig(source: nil, autoSyncEnabled: true, includeCommonModels: true, selectedModelKeys: selected, excludedCommonModelKeys: excluded)
}
func modelsDev(_ object: [String: Any]) -> [CatalogEntry] { try! ModelCatalog.parseModelsDev(json(object)) }
func modelInfo(_ models: [[String: Any]], vendors: [[String: Any]] = []) -> [CatalogEntry] {
    try! ModelCatalog.parseModelInfo(models: json(["data": models]), vendors: json(["data": vendors]))
}

// MARK: 汇率

func rateTests() async {
    let er = ExchangeRates.parseOpenERAPI(Data(#"{"result":"success","rates":{"USD":1,"CNY":6.67,"EUR":0.89,"JPY":158.1,"TWD":32.4,"TRY":49.6,"KRW":1398.5,"THB":33.5,"GBP":0.74}}"#.utf8))
    same(er?.count, 7, "open.er-api 仅保留目标币种")
    same(er?["THB"], 33.5, "THB"); same(er?["CNY"], 6.67, "CNY"); same(er?["GBP"], nil, "GBP"); same(er?["USD"], nil, "USD")
    same(ExchangeRates.parseOpenERAPI(Data(#"{"result":"error","rates":{"CNY":6.67}}"#.utf8)), nil, "result 为 error")
    same(ExchangeRates.parseOpenERAPI(Data(#"{"result":"success","rates":{"GBP":0.74}}"#.utf8)), nil, "没有目标币种")
    same(ExchangeRates.parseOpenERAPI(Data("not json".utf8)), nil, "不是 JSON")
    let fr = ExchangeRates.parseFloatRates(Data(#"{"cny":{"code":"CNY","rate":"6.67"},"twd":{"rate":"32.5"},"jpy":{"rate":158.1},"krw":{"rate":"1398.5"},"try":{"rate":"0"},"eur":{"rate":"oops"}}"#.utf8))
    same(fr, ["CNY": 6.67, "TWD": 32.5, "JPY": 158.1, "KRW": 1398.5], "floatrates")
    same(ExchangeRates.parseFloatRates(Data("[]".utf8)), nil, "floatrates 空数组")

    let good = Data(#"{"cny":{"rate":"6.9"}}"#.utf8)
    let fallback = try? await ExchangeRates.fetch(get: { url in
        if url.host == "open.er-api.com" { throw UsageError(message: "HTTP 503") }
        return good
    }, now: { Date(timeIntervalSince1970: 5) })
    same(fallback, ExchangeRates(rates: ["CNY": 6.9], fetchedAt: Date(timeIntervalSince1970: 5), source: "floatrates.com"), "改用备用来源")
    do {
        _ = try await ExchangeRates.fetch(get: { _ in Data("x".utf8) })
        expect(false, "两个来源都失败应抛出错误")
    } catch { same(error.localizedDescription, "获取汇率失败（open.er-api.com：返回的内容无法解析；floatrates.com：返回的内容无法解析）", "错误信息") }

    var s = UsageSettings()
    s.rateSource = .auto
    expect(!ExchangeRates.isDue(s), "按美元显示时不联网")
    s.currency = .CNY
    expect(ExchangeRates.isDue(s), "从未获取")
    s.rateFetchedAt = Date(); expect(!ExchangeRates.isDue(s), "刚获取过")
    s.rateFetchedAt = Date(timeIntervalSinceNow: -13 * 3600); expect(ExchangeRates.isDue(s), "超过半天")
    s.rateSource = .manual; expect(!ExchangeRates.isDue(s), "手动模式")
    same(ExchangeRates.attribution("floatrates.com").name, "FloatRates", "署名"); same(ExchangeRates.attribution(nil).url.absoluteString, "https://www.exchangerate-api.com/", "署名链接")

    var m = UsageSettings()
    m.currency = .TWD
    expect(m.setManualRate("32", for: .TWD), "预设值有效"); same(m.exchangeRates, [:], "未改动时不写入预设汇率")
    m.exchangeRates = ["CNY": 7, "EUR": 0.9]
    for bad in ["0", "-1", "", "abc", "inf", "nan", "6,9"] { expect(!m.setManualRate(bad, for: .CNY), "拒绝 \(bad)") }
    same(m.exchangeRates, ["CNY": 7, "EUR": 0.9], "无效值不写入")
    expect(m.setManualRate(" 7.25 ", for: .CNY), "7.25"); same(m.exchangeRates, ["CNY": 7.25, "EUR": 0.9], "保留其他币种")
    expect(m.setManualRate("1400", for: .KRW), "1400"); same(m.exchangeRates, ["CNY": 7.25, "EUR": 0.9, "KRW": 1400], "保留其他币种")
    same([6.8, 158, 0.000123, 1325].map(ExchangeRates.text), ["6.8", "158", "0.000123", "1325"], "汇率写法")

    var t = UsageSettings()
    t.setToday(.hitRate, true); same(t.todayItems, [.cost, .hitRate], "按固定次序")
    t.setToday(.tokens, true); same(t.todayItems, [.cost, .hitRate], "选满后不再增加")
    t.setToday(.cost, false); same(t.todayItems, [.hitRate], "取消")
    t.setToday(.hitRate, false); same(t.todayItems, [], "全部取消")
}

// MARK: 目录

func catalogTests() {
    for (raw, want) in [("claude-opus-4-5", "claude-opus-4-5"), ("z-ai/glm-4.7", "glm-4.7"), ("clarifai/main/models/mm-poly-8b", "mm-poly-8b"), ("MiniMaxAI/MiniMax-M2.1", "minimax-m2.1"),
                        ("claude-sonnet-4-thinking:8192", "claude-sonnet-4-thinking"), ("claude-sonnet-4@20250514", "claude-sonnet-4-20250514"), ("claude-sonnet-4-5[1m]", "claude-sonnet-4-5"),
                        ("Vendor/Claude-Sonnet-4@2025:free", "claude-sonnet-4-2025"), ("", ""), ("a/", ""), (":x", "")] { same(ModelCatalog.normalizedID(raw), want, raw) }
    for (value, want) in [(5.0, "5"), (25, "25"), (0.5, "0.5"), (6.25, "6.25"), (1.0395, "1.0395"), (0.000001, "0.000001"), (0.0000004, "0"), (0, "0"), (-1, "0"), (.nan, "0"), (.infinity, "0"),
                          (1e-8, "0"), (1e21, "0"), (0.000123, "0.000123"), (123456.789, "123456.789")] { same(ModelCatalog.price(value), want, "\(value)") }
    same([nil, 0, 0.075].map(ModelCatalog.priceLabel), ["—", "$0", "$0.075"], "未公布的价格不写成 $0")

    func qwen(_ read: Any) -> [CatalogEntry] {
        modelInfo([["id": "qwen4-max", "owned_by": "alibaba", "prices": [["currency": "USD", "unit": "1M_tokens", "input": 1.413, "output": 4.24, "cache_read": read, "cache_write": NSNull()]]]])
    }
    let current = [ModelPricing(modelId: "qwen4-max", displayName: "Qwen4 Max", inputCostPerMillion: "1.50", outputCostPerMillion: "4.50", cacheReadCostPerMillion: "0.075", cacheCreationCostPerMillion: "1.875")]
    let kept = ModelCatalog.pricing(qwen(NSNull()), current: current)
    same(kept.map { [$0.inputCostPerMillion, $0.outputCostPerMillion, $0.cacheReadCostPerMillion, $0.cacheCreationCostPerMillion] }, [["1.413", "4.24", "0.075", "1.875"]], "沿用已有的缓存价格")
    same(ModelCatalog.pricing(qwen(0), current: current)[0].cacheReadCostPerMillion, "0", "目录写明免费")
    same(ModelCatalog.pricing(qwen(NSNull()), current: [])[0].cacheReadCostPerMillion, "0", "没有已有价格")

    let md = modelsDev(["deepseek": ["models": ["deepseek-v4-pro": ["cost": ["input": 0.66, "output": 1.98]]]]])
    let mi = modelInfo([["id": "deepseek-v4-pro", "owned_by": "deepseek", "prices": [["currency": "USD", "unit": "1M_tokens", "input": 1.32, "output": 3.96]]]])
    for key in ["deepseek/deepseek-v4-pro", "modelinfo:deepseek/deepseek-v4-pro"] {
        same(ModelCatalog.selection(md, config: syncConfig(excluded: [key]), source: .modelsDev).count, 0, "排除对两个目录都有效")
        same(ModelCatalog.selection(mi, config: syncConfig(excluded: [key]), source: .modelInfoDev).count, 0, "排除对两个目录都有效")
    }
    same(ModelCatalog.selection(mi, config: syncConfig(selected: ["modelinfo:deepseek/deepseek-v4-pro"], excluded: ["deepseek/deepseek-v4-pro"]), source: .modelInfoDev).count, 1, "明确选择的仍会同步")

    let flat = modelsDev(["acme": ["name": "Acme AI", "models": ["old-model": ["name": "Old Model", "release_date": "2024-01-01", "cost": ["input": 1, "output": 2]],
                                                                "new-model": ["name": "New Model", "release_date": "2025-06-01", "cost": ["input": 3, "output": 6, "cache_read": 0.3, "cache_write": 3.75]],
                                                                "free-model": ["name": "No Cost Model"]]],
                          "bare": ["models": ["Vendor/Some-Model:free": ["release_date": "2025-01", "cost": ["input": 0.1]]]]])
    same(flat.map(\.key), ["acme/new-model", "bare/Vendor/Some-Model:free", "acme/old-model"], "按发布日期排列")
    same(flat[0].cacheRead, 0.3, "缓存读取"); same(flat[0].cacheWrite, 3.75, "缓存写入")
    same(flat[1].providerName, "bare", "供应商名称"); same(flat[1].normalizedID, "some-model", "规范化"); same(flat[1].output, 0, "缺少的价格补 0"); same(flat[1].cacheRead, 0, "缺少的价格补 0")

    let cost = ["input": 1, "output": 2]
    same(modelsDev(["acme": ["models": [
        "multimodal-chat": ["name": "Multimodal Chat", "modalities": ["input": ["text", "image", "audio", "video"], "output": ["text"]], "cost": cost],
        "legacy-chat": ["status": "deprecated", "modalities": ["output": ["text"]], "cost": cost], "speech-model": ["modalities": ["output": ["audio"]], "cost": cost],
        "mixed-output-model": ["modalities": ["output": ["text", "audio"]], "cost": cost], "movie-generator": ["modalities": ["output": ["video"]], "cost": cost], "fallback-video-model": ["cost": cost],
    ]]]).map(\.modelID), ["multimodal-chat"], "去掉已弃用与非文本输出的模型")

    var openai: [String: Any] = ["gpt-image-1": ["release_date": "2026-01-01", "cost": cost]]
    for v in 1...7 { openai["gpt-\(v)"] = ["name": "GPT \(v)", "release_date": "2025-0\(v)-01", "cost": ["input": v, "output": v * 2]] }
    let families = modelsDev(["openai": ["models": openai], "aggregator": ["models": ["gpt-7": ["release_date": "2026-02-01", "cost": cost]]], "anthropic": ["models": ["claude-sonnet-5": ["cost": cost]]],
                              "deepseek": ["models": ["deepseek-chat": ["cost": cost]]], "xiaomi": ["models": ["mimo-v2.5": ["cost": cost], "mimo-v2.5-tts": ["cost": cost]]], "longcat": ["models": ["LongCat-2.0": ["cost": cost]]]])
    same(Set(ModelCatalog.commonModels(families, source: .modelsDev).map(\.key)),
         ["openai/gpt-7", "openai/gpt-6", "openai/gpt-5", "openai/gpt-4", "openai/gpt-3", "openai/gpt-2", "anthropic/claude-sonnet-5", "deepseek/deepseek-chat", "xiaomi/mimo-v2.5", "longcat/LongCat-2.0"], "常用模型")

    var editions: [String: Any] = ["gpt-6": ["release_date": "2026-11-17", "cost": cost]]
    for v in 1...6 { editions["gpt-\(v)-healthcare"] = ["release_date": "2026-12-11", "cost": cost] }
    let industry = modelsDev(["openai": ["models": editions], "zai": ["models": ["glm-5-legal": ["release_date": "2026-11-02", "cost": cost], "glm-5": ["release_date": "2026-08-14", "cost": cost]]]])
    same(ModelCatalog.commonModels(industry, source: .modelsDev).map(\.key).sorted(), ["openai/gpt-6", "zai/glm-5"], "行业版不占名额")
    expect(ModelCatalog.selection(industry, config: syncConfig(selected: ["openai/gpt-1-healthcare"]), source: .modelsDev).contains { $0.key == "openai/gpt-1-healthcare" }, "行业版可手动选择")

    let mixed = modelsDev(["openai": ["models": ["gpt-5": ["name": "GPT-5 Official", "release_date": "2025-08-01", "cost": ["input": 1, "output": 2]]]],
                           "relay": ["models": ["vendor/GPT-5": ["name": "GPT-5 Relay", "release_date": "2025-07-01", "cost": ["input": 9, "output": 18]], "custom-model": ["name": "Custom", "release_date": "2025-06-01", "cost": ["input": 0.5, "output": 1]]]]])
    same(ModelCatalog.selection(mixed, config: syncConfig(selected: ["relay/vendor/GPT-5", "relay/custom-model"], excluded: ["openai/gpt-5"]), source: .modelsDev).map(\.key), ["relay/vendor/GPT-5", "relay/custom-model"], "合并选择")
    let merged = ModelCatalog.pricing(mixed.filter { $0.normalizedID == "gpt-5" }, current: [])
    same(merged.map { [$0.modelId, $0.displayName, $0.inputCostPerMillion] }, [["gpt-5", "GPT-5 Official", "1"]], "同一 ID 只取第一个")

    let usd: [String: Any] = ["currency": "USD", "unit": "1M_tokens", "input": 1, "output": 2]
    let info = modelInfo([
        ["id": "gpt-5", "owned_by": "openai", "name": "GPT-5", "api": ["types": ["chat", "responses"]], "modalities": ["output": ["text"]], "info": ["status": "active", "release_date": "2026-08-01"],
         "prices": [["currency": "USD", "unit": "1M_tokens", "input": 1.25, "output": 10, "cache_read": 0.125, "cache_write": NSNull()]]],
        ["id": "glm-5", "owned_by": "zhipu", "name": "GLM-5", "api": ["types": ["chat"]], "info": ["status": "active", "release_date": "2026-02-12"],
         "prices": [["currency": "CNY", "unit": "1M_tokens", "input": 4, "output": 18], ["currency": "USD", "unit": "1M_tokens", "input": 1, "output": 3.2, "cache_read": 0.2]]],
        ["id": "cny-only-model", "owned_by": "zhipu", "prices": [["currency": "CNY", "unit": "1M_tokens", "input": 2, "output": 6]]],
        ["id": "retired-model", "owned_by": "openai", "info": ["status": "retired"], "prices": [usd]],
        ["id": "glm-ocr", "owned_by": "zhipu", "api": ["types": ["ocr"]], "prices": [usd]],
        ["id": "per-request-model", "owned_by": "google", "prices": [["currency": "USD", "unit": "request", "input": 0.1]]],
        ["id": "score-output-model", "owned_by": "google", "modalities": ["output": ["text", "score"]], "prices": [usd]],
    ], vendors: [["id": "openai", "name": "OpenAI"], ["id": "zhipu", "name": "Zhipu AI"]])
    same(info.map(\.key), ["modelinfo:openai/gpt-5", "modelinfo:zhipu/glm-5"], "modelinfo.dev")
    same(info[0].providerName, "OpenAI", "供应商名称"); same(info[0].cacheRead, 0.125, "缓存读取"); same(info[0].cacheWrite, nil, "未公布"); same(info[1].providerName, "Zhipu AI", "供应商名称"); same(info[1].output, 3.2, "输出")
    let vendors = modelInfo([("longcat-2.0", "meituan"), ("kimi-k3", "moonshot"), ("minimax-m4", "minimax"), ("glm-5.4", "zhipu")].map { ["id": $0.0, "owned_by": $0.1, "prices": [usd]] })
    same(Set(ModelCatalog.commonModels(vendors, source: .modelInfoDev).map(\.key)), ["modelinfo:meituan/longcat-2.0", "modelinfo:moonshot/kimi-k3", "modelinfo:minimax/minimax-m4", "modelinfo:zhipu/glm-5.4"], "modelinfo.dev 的供应商对应关系")
    same(ModelCatalog.commonModels(vendors, source: .modelsDev).count, 0, "对应关系不混用")
    expect((try? ModelCatalog.parseModelInfo(models: json(["error": "x"]), vendors: nil)) == nil, "缺少 data 数组时报错")
    expect((try? ModelCatalog.parseModelsDev(Data("<html>".utf8))) == nil, "不是 JSON 时报错")
}

// MARK: 选择对话框

func selectionTests() {
    let entries = modelsDev(["openai": ["name": "OpenAI", "models": ["gpt-5": ["name": "GPT-5", "release_date": "2025-08-01", "cost": ["input": 1, "output": 2]]]],
                             "deepseek": ["name": "DeepSeek", "models": ["deepseek-chat": ["name": "DeepSeek Chat", "release_date": "2025-12-01", "cost": ["input": 0.3, "output": 1.2]]]],
                             "relay": ["models": ["custom": ["cost": ["input": 1]]]]])
    var c = syncConfig(); c.source = "models.dev"
    var s = CatalogSelection(config: c); s.use(entries)
    same(s.effective, ["openai/gpt-5", "deepseek/deepseek-chat"], "默认包含常用模型")
    let deepseek = entries.first { $0.providerID == "deepseek" }!, custom = entries.first { $0.providerID == "relay" }!
    s.toggle(deepseek); same(s.effective, ["openai/gpt-5"], "取消常用模型"); same(s.excluded, ["deepseek/deepseek-chat"], "记入排除")
    s.toggle(custom); s.apply(to: &c)
    same(c.selectedModelKeys, ["relay/custom"], "保存手动选择"); same(c.excludedCommonModelKeys, ["deepseek/deepseek-chat"], "保存排除")
    s.toggle(deepseek); expect(s.effective.contains(deepseek.key) && s.excluded.isEmpty, "重新选择后移出排除")
    s.deselect(entries); same(s.effective, [], "清空"); same(s.excluded, ["openai/gpt-5", "deepseek/deepseek-chat"], "清空时常用模型记入排除")
    s.select(entries); same(s.effective.count, 3, "全选"); same(s.excluded, [], "全选")

    var other = syncConfig(selected: ["openai/gpt-5", "modelinfo:zhipu/glm-5"], excluded: ["openai/gpt-4o"]); other.source = "modelinfo.dev"; other.includeCommonModels = false
    let o = CatalogSelection(config: other); same(o.effective, ["modelinfo:zhipu/glm-5"], "只显示当前目录的选择")
    o.apply(to: &other); same(other.selectedModelKeys, ["modelinfo:zhipu/glm-5", "openai/gpt-5"], "保留另一目录的选择"); same(other.excludedCommonModelKeys, ["openai/gpt-4o"], "保留排除")

    var cross = syncConfig(excluded: ["modelinfo:deepseek/deepseek-chat"])
    var x = CatalogSelection(config: cross); x.use(entries); expect(!x.effective.contains(deepseek.key), "另一目录中的排除同样有效")
    x.toggle(deepseek); expect(x.effective.contains(deepseek.key), "重新选择"); x.apply(to: &cross)
    same(cross.selectedModelKeys, ["deepseek/deepseek-chat"], "仅作用于当前目录"); same(cross.excludedCommonModelKeys, ["modelinfo:deepseek/deepseek-chat"], "另一目录的排除保留")

    same(CatalogFilter(query: " DEEP ").apply(entries).map(\.key), ["deepseek/deepseek-chat"], "搜索不区分大小写"); same(CatalogFilter(providerID: "relay").apply(entries).count, 1, "按供应商筛选")
    same(CatalogFilter.providers(entries).map(\.name), ["DeepSeek", "OpenAI", "relay"], "供应商按名称排列")
}

// MARK: 同步

let catalogJSON = json(["openai": ["models": ["gpt-5": ["name": "GPT-5", "release_date": "2025-08-01", "cost": ["input": 1, "output": 2]]]],
                        "relay": ["models": ["custom-model": ["name": "Custom Model", "release_date": "2025-07-01", "cost": ["input": 0.5, "output": 1]]]]])
final class Network: @unchecked Sendable { var urls: [String] = []; var fail = false; var data = catalogJSON
    func get(_ url: URL) throws -> Data { urls.append(url.absoluteString); if fail { throw UsageError(message: "offline") }; return data } }

func syncTests() async {
    typealias Outcome = CatalogSync.Outcome
    let clock = Date(timeIntervalSince1970: 1_790_000_000)
    func run(_ b: MemoryBackend, _ n: Network = Network(), force: Bool = false) async throws -> (Outcome, Network) {
        let sync = CatalogSync(client: UsageClient(backend: b), load: { try await ModelCatalog.fetch($0, get: { try n.get($0) }) }, now: { clock })
        return (try await sync.run(force: force), n)
    }
    func entries(_ b: MemoryBackend) -> [[String: String]] { ((b.recorded.last?["result"] as? [String: Any])?["entries"] as? [[String: String]]) ?? [] }
    let b = MemoryBackend()

    b.config = config(["autoSyncEnabled": false])
    var (r, n) = try! await run(b); expect(r.skipped && n.urls.isEmpty && b.recorded.isEmpty, "关闭自动同步时不联网")

    let recent = clock.timeIntervalSince1970 * 1000 - 6 * 3600_000 + 60_000
    b.config = config(["lastSyncAt": Int(recent)])
    (r, n) = try! await run(b); same(r, Outcome(syncedAt: recent), "未到间隔"); expect(n.urls.isEmpty && b.recorded.isEmpty, "未到间隔时不联网")

    b.config = config(); b.calls = []
    (r, n) = try! await run(b)
    same(entries(b).map { $0["modelId"] }, ["gpt-5", "custom-model"], "写入常用与手动选择的模型"); same(entries(b).map { $0["inputCostPerMillion"] }, ["1", "0.5"], "价格")
    same(r, Outcome(skipped: false, imported: 2, changed: 2, syncedAt: 1_790_000_000_000), "结果"); same(b.recorded.count, 1, "一次写入"); same(b.recorded[0]["force"] as? Bool, false, "force")
    same((b.recorded[0]["result"] as? [String: Any])?["syncedAt"] as? Int, 1_790_000_000_000, "整数毫秒"); expect(!b.calls.contains("get_model_pricing"), "价格齐全时不读取已有价格")

    for failing in [false, true] {
        b.config = config(); b.recorded = []; b.reject = true; let n = Network(); n.fail = failing
        let (r, _) = try! await run(b, n); same(r, Outcome(), "写入时已过期"); same(b.recorded.count, 1, "只提交一次"); b.reject = false
    }
    b.recorded = []; b.script = [config(), config(["autoSyncEnabled": false, "lastSyncAt": 123])]
    (r, n) = try! await run(b); same(r, Outcome(syncedAt: 123), "下载期间关闭了自动同步"); expect(b.recorded.isEmpty, "不写入")
    b.script = [config(), config(["includeCommonModels": false])]
    _ = try! await run(b); same(entries(b).map { $0["modelId"] }, ["custom-model"], "采用下载期间改动后的选择")
    b.config = config(["autoSyncEnabled": false, "includeCommonModels": false, "lastSyncAt": Int(clock.timeIntervalSince1970 * 1000)])
    (r, n) = try! await run(b, force: true); expect(!r.skipped, "手动同步不受开关与间隔限制"); same(b.recorded.last?["force"] as? Bool, true, "force"); same(entries(b).map { $0["modelId"] }, ["custom-model"], "手动同步")

    b.config = config(["lastSyncAt": 123]); b.recorded = []
    do { let n = Network(); n.fail = true; _ = try await run(b, n); expect(false, "应抛出错误") } catch { same(error.localizedDescription, "无法从 models.dev 获取数据：offline", "错误信息") }
    same((b.recorded.first?["result"] as? [String: String]), ["status": "failure", "error": "无法从 models.dev 获取数据：offline"], "记录错误"); same(b.config["lastSyncAt"] as? Int, 123, "保留上次成功的时间")

    let info = Network()
    info.data = json(["data": [["id": "glm-5", "owned_by": "zhipu", "name": "GLM-5", "info": ["release_date": "2026-02-12"], "prices": [["currency": "USD", "unit": "1M_tokens", "input": 1, "output": 3.2]]],
                               ["id": "custom-info", "owned_by": "relay", "name": "Custom Info", "info": ["release_date": "2026-01-01"], "prices": [["currency": "USD", "unit": "1M_tokens", "input": 0.4, "output": 0.8]]]]])
    b.config = config(["source": "modelinfo.dev", "selectedModelKeys": ["modelinfo:relay/custom-info"]])
    b.rows = [["modelId": "glm-5", "displayName": "GLM-5", "inputCostPerMillion": "9", "outputCostPerMillion": "9", "cacheReadCostPerMillion": "0.2", "cacheCreationCostPerMillion": "0.3"]]
    (r, n) = try! await run(b, info)
    expect(n.urls.allSatisfy { $0.hasPrefix("https://modelinfo.dev/") } && n.urls.count == 2, "只访问 modelinfo.dev"); same(b.recorded.last?["expectedSource"] as? String, "modelinfo.dev", "来源")
    same(entries(b).map { [$0["modelId"], $0["inputCostPerMillion"], $0["cacheReadCostPerMillion"], $0["cacheCreationCostPerMillion"]] }, [["glm-5", "1", "0.2", "0.3"], ["custom-info", "0.4", "0", "0"]], "沿用未公布的缓存价格")

    for failing in [false, true] {
        b.recorded = []; b.script = [config(), config(["source": "modelinfo.dev", "lastSyncAt": 999])]; let n = Network(); n.fail = failing
        let (r, _) = try! await run(b, n); same(r, Outcome(syncedAt: 999), "下载期间更换了目录"); expect(b.recorded.isEmpty, "不写入")
    }
}

// MARK: 价格表

func pricingTests() {
    func row(_ id: String, _ name: String = "") -> ModelPricing { ModelPricing(modelId: id, displayName: name, inputCostPerMillion: "1", outputCostPerMillion: "2", cacheReadCostPerMillion: "0.1", cacheCreationCostPerMillion: "1.25") }
    let rows = [row("claude-3-5-haiku-20241022", "Claude 3.5 Haiku"), row("claude-3-5-sonnet-20241022", "Claude 3.5 Sonnet"), row("gpt-5-mini", "GPT-5 mini"), row("gpt-5", "GPT-5")]
    for (query, want) in [("  ", rows.map(\.modelId)), ("CLAUDE 3.5 s", ["claude-3-5-sonnet-20241022"]), ("claude-3-5", ["claude-3-5-haiku-20241022", "claude-3-5-sonnet-20241022"]), ("sonnet", ["claude-3-5-sonnet-20241022"]),
                          ("mini", ["gpt-5-mini"]), ("3.5 haiku", ["claude-3-5-haiku-20241022"]), ("net", []), ("laude", []), ("ini", []), ("gpt-5", ["gpt-5", "gpt-5-mini"])] {
        same(PricingRules.filter(rows, query: query).map(\.modelId), want, "搜索 \(query)")
    }
    for (text, want) in [("4", "$4.00"), ("0.075", "$0.075"), ("1.50", "$1.50"), ("0", "$0.00"), ("0.00001", "$0.00"), ("12.34567", "$12.3457"), ("abc", "$abc"), ("100", "$100.00")] { same(PricingRules.unitPrice(text), want, text) }
    for ok in ["0", "1.25", " 3 ", "0.0001"] { expect(PricingRules.isPrice(ok), ok) }
    for bad in ["", "-1", "+1", "1e3", ".5", "1.", "1,2", "x", "Infinity", "１"] { expect(!PricingRules.isPrice(bad), bad) }
    same(PricingRules.problem(row("  ", "x")), "请填写模型 ID", "模型 ID"); same(PricingRules.problem(row("x", " ")), "请填写显示名称", "显示名称"); same(PricingRules.problem(row("x", "y")), nil, "有效")
    var bad = row("x", "y"); bad.outputCostPerMillion = "-1"; same(PricingRules.problem(bad), "价格必须为非负数", "价格")

    func stats(_ m: String, _ tokens: Int, _ cost: String) -> ModelStats { ModelStats(model: m, requestCount: 1, totalTokens: tokens, totalCost: Money(cost), avgCostPerRequest: Money("0"), successRate: 100, cacheReadTokens: 0, cacheableInputTokens: 0) }
    same(PricingRules.unpriced([stats("a", 5, "0"), stats("b", 9, "0.0"), stats("priced", 100, "1.2"), stats("empty", 0, "0"), stats("unknown", 9, "0"), stats("Vendor/GPT-5", 9, "0")], pricing: rows).map(\.model), ["b", "a"], "没有价格的模型")
}

// MARK: CC Switch 设置

func ccSwitchTests() {
    let file: [String: Any] = ["sessionAutoSyncEnabled": false, "usageDashboardRefreshIntervalMs": 30000, "secretToken": "do-not-keep",
                               "usageDisplay": ["currency": "CNY", "exchangeRates": ["CNY": 7.1, "GBP": 0.7, "EUR": -1], "sidebarTodayItems": ["hitRate", "cost", "x"], "requestLogColumns": ["hitRate": false], "trendChartType": "area",
                                                "rateSource": "auto", "autoExchangeRates": ["CNY": 6.9], "rateFetchedAt": 1_790_000_000_000, "rateProvider": "open.er-api.com"]]
    let s = CCSwitchSettings(data: json(file))!
    same(s.autoSync, false, "自动扫描"); same(s.refreshInterval, 30, "间隔"); same(s.currency, .CNY, "币种"); same(s.exchangeRates, ["CNY": 7.1], "汇率"); same(s.todayItems, [.cost, .hitRate], "今日"); same(s.trendChart, .area, "趋势图")
    same(s.rateFetchedAt, Date(timeIntervalSince1970: 1_790_000_000), "获取时间"); expect(!"\(s)".contains("do-not-keep"), "不保留其他内容")
    var current = UsageSettings(); current.exchangeRates = ["EUR": 0.9]
    let m = s.merged(into: current)
    same(m.exchangeRates, ["EUR": 0.9, "CNY": 7.1], "合并汇率"); same(m.rate(for: .CNY), 6.9, "自动汇率")
    same(s.changes(from: current), ["自动扫描会话日志：关闭", "扫描间隔：每 30 秒", "币种：CNY · 人民币", "汇率来源：自动获取", "汇率：1 USD = 6.9 CNY", "面板今日用量：金额 + 缓存命中率", "趋势图样式：曲线面积图"], "变化的项目")
    same(s.changes(from: m), [], "沿用后没有变化")
    same(CCSwitchSettings(data: json(["theme": "dark"]))?.changes(from: current), [], "没有用量设置"); expect(CCSwitchSettings(data: Data("x".utf8)) == nil, "无法解析"); expect(CCSwitchSettings(path: "/nonexistent") == nil, "文件不存在")
    let odd = CCSwitchSettings(data: json(["usageDashboardRefreshIntervalMs": 7000, "usageDisplay": ["currency": "XXX", "sidebarTodayItems": [String](), "trendChartType": 3, "rateProvider": "evil"]]))!
    same(odd.refreshInterval, 7, "其他间隔照用"); same(odd.currency, nil, "无法识别的币种"); same(odd.todayItems, [], "空列表表示不显示"); same(odd.trendChart, nil, "类型不符"); same(odd.rateProvider, nil, "未知来源")
}

// MARK: 后台任务与界面操作

@MainActor func storeTests() async {
    let b = MemoryBackend(), n = Network()
    b.config = config(["autoSyncEnabled": false])
    var settings = UsageSettings(); settings.currency = .CNY
    let store = UsageStore(client: UsageClient(backend: b), settings: settings)
    var clock = Date(timeIntervalSince1970: 1_790_000_000)
    let rates = Data(#"{"result":"success","rates":{"CNY":6.6}}"#.utf8)
    let updater = BackgroundUpdater(get: { url in let data = try n.get(url); return url.host == "open.er-api.com" ? rates : data }, now: { clock })
    await updater.run(store); same(n.urls, [], "均未开启时不联网"); same(b.calls, ["get_models_dev_sync_config"], "只读取一次设置")
    await updater.run(store); same(b.calls.count, 1, "五分钟内不重复读取设置")
    store.settings.rateSource = .auto; n.fail = true
    await updater.run(store); same(n.urls.count, 2, "依次尝试两个来源"); await updater.run(store); same(n.urls.count, 2, "失败后等待一小时"); same(store.settings.rateFetchedAt, nil, "失败时不改动")
    clock += 3601; n.fail = false; b.config = config()
    await updater.run(store); same(store.settings.autoExchangeRates, ["CNY": 6.6], "更新汇率"); same(store.settings.rateProvider, "open.er-api.com", "来源"); same(b.recorded.count, 1, "同步价格"); same(store.revision, 1, "通知界面")
    let count = n.urls.count; clock += 600
    await updater.run(store); same(n.urls.count, count, "未到间隔时不联网")
    clock += 6 * 3600; n.fail = true
    await updater.run(store); same(b.recorded.count, 2, "记录失败"); clock += 600; let after = n.urls.count
    await updater.run(store); same(n.urls.count, after, "失败后等待一小时")

    // 缩短保留天数后随即清理，逐级调整时只取最后的值；延长时不清理
    store.pruneDelay = .milliseconds(60); b.calls = []
    let shown = store.revision
    store.settings.retainDays = 20; store.settings.retainDays = 10; try? await Task.sleep(for: .milliseconds(300))
    same(b.calls, ["maintain"], "缩短后清理一次"); same(b.retained, [10], "按最后的天数"); same(store.revision, shown + 1, "清理后通知界面"); expect(!store.syncing, "清理后恢复")
    store.settings.retainDays = 40; try? await Task.sleep(for: .milliseconds(200)); same(b.retained, [10], "延长时不清理")
    // 汇率写回设置会取消定时任务：后台更新必须仍能完成
    let outer = Task { await UsageBackgroundTasks.runIfDue(store: UsageStore(client: UsageClient(backend: MemoryBackend()), settings: UsageSettings())) }
    outer.cancel(); await outer.value

    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString); try! FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let db = dir.appendingPathComponent("cc-switch.db").path, file = dir.appendingPathComponent("settings.json").path
    let m = UsageSettingsModel(database: db, settingsFile: file, get: { _ in rates })
    m.refreshAvailability(); expect(!m.hasCCSwitch, "没有数据库时不可导入")
    FileManager.default.createFile(atPath: db, contents: Data()); m.refreshAvailability(); expect(m.hasCCSwitch, "有数据库时可导入")
    let before = store.revision
    await m.importCCSwitchNow(store); same(m.importNotice?.text, "导入完成：请求记录 1,200 条，每日汇总 90 条，模型价格 40 条，已扫描文件的记录 300 条。", "导入结果"); same(m.offer, nil, "没有设置文件时不询问"); same(store.revision, before + 1, "通知界面")
    try! json(["usageDisplay": ["currency": "EUR", "trendChartType": "area"]]).write(to: URL(fileURLWithPath: file))
    await m.importCCSwitchNow(store); expect(m.offer != nil, "询问是否沿用"); m.acceptOffer(store); same(store.settings.currency, .EUR, "沿用"); same(store.settings.trendChart, .area, "沿用"); same(m.offer, nil, "沿用后不再询问")
    b.failing = ["import_cc_switch", "rebuild_codex_usage"]
    await m.importCCSwitchNow(store); same(m.importNotice, .failure("导入失败：失败"), "导入失败"); await m.rebuildCodexNow(store); same(m.rebuildNotice, .failure("Codex 用量重建失败：失败"), "重建失败"); b.failing = []
    await m.rebuildCodexNow(store); same(m.rebuildNotice, .warning("重建完成：导入 5 条，错误 0 个，疑似重复 1 条，暂缓文件 2 个。"), "重建结果")
    // 其间不可自动更新
    var working: [Int] = []
    b.during = { DispatchQueue.main.sync { MainActor.assumeIsolated { working.append(store.working) } } }
    await m.rebuildCodexNow(store); await m.importCCSwitchNow(store); b.during = nil
    same(working.prefix(2) + [store.working], [1, 1, 0], "重建与导入期间标明正在进行")
    await m.sync(store); same(m.syncNotice, .success("同步完成：新增 1,200 条，扫描 3 个文件，错误 0 个。"), "同步结果")
    store.settings.autoExchangeRates = [:]; await m.refreshRates(store); same(store.settings.autoExchangeRates, ["CNY": 6.6], "刷新汇率")

    n.fail = false; b.config = config(["lastSyncAt": 5, "lastSyncError": "x"]); b.saved = []
    let p = PricingModel(store: store, get: { try n.get($0) }); await p.reload()
    await p.use(.modelInfoDev); same(b.config["source"] as? String, "modelinfo.dev", "更换目录"); expect(b.saved.last?["lastSyncAt"] is NSNull && b.saved.last?["lastSyncError"] is NSNull, "清除上次同步的记录")
    same(b.recorded.last?["expectedSource"] as? String, "modelinfo.dev", "更换目录后随即同步")
    await p.use(.modelsDev); await p.setAutoSync(false); same(b.config["autoSyncEnabled"] as? Bool, false, "关闭自动同步")
    let records = b.recorded.count; await p.setAutoSync(true); same(b.recorded.count, records + 1, "开启后随即同步"); same(p.catalog?.config.lastSyncError, nil, "状态已更新")
    // 未经用户开启不得联网；手动同步一次也不等于开启
    b.config = config(["selectedModelKeys": [String](), "autoSyncEnabled": false]); let quiet = n.urls.count, cold = BackgroundUpdater(get: { try n.get($0) }, now: { clock }); store.settings.rateSource = .manual
    await cold.run(store); same(n.urls.count, quiet, "初始设置不联网"); await p.reload(); same(p.catalog?.config.autoSyncEnabled, false, "初始设置显示为关闭")
    await p.syncCatalog(); expect(n.urls.count > quiet && p.catalog?.config.autoSyncEnabled == false && b.config["autoSyncEnabled"] as? Bool == false, "手动同步后自动同步仍为关闭"); let manual = n.urls.count
    await p.setAutoSync(true); expect(n.urls.count > manual && p.catalog?.config.autoSyncEnabled == true, "用户开启后联网"); clock += 3600; b.config["lastSyncAt"] = Int(clock.timeIntervalSince1970 * 1000) - 7 * 3_600_000; let on = n.urls.count
    await cold.run(store); expect(n.urls.count > on, "此后按间隔自动同步")
    b.config["lastSyncAt"] = 777
    try! await p.save(CatalogSelection(config: p.catalog!.config)); same(b.config["lastSyncAt"] as? Int, 777, "保存选择时不覆盖后台写入的时间")
    let entry = modelInfo([["id": "qwen4-max", "owned_by": "alibaba", "prices": [["currency": "USD", "unit": "1M_tokens", "input": 1.413, "output": 4.24]]]])[0]
    b.rows = [["modelId": "qwen4-max", "displayName": "Qwen4 Max", "inputCostPerMillion": "1.50", "outputCostPerMillion": "4.50", "cacheReadCostPerMillion": "0.075", "cacheCreationCostPerMillion": "1.875"]]
    try! await p.importEntry(entry); same(b.updates.last.map { [$0["modelId"], $0["inputCost"], $0["cacheReadCost"], $0["cacheCreationCost"]].map { $0 as? String } }, ["qwen4-max", "1.413", "0.075", "1.875"], "导入单个模型")
}

func webTests() async {
    struct Bytes: AsyncSequence { typealias Element = UInt8; var count: Int
        struct Iterator: AsyncIteratorProtocol { var left: Int; mutating func next() async -> UInt8? { left > 0 ? { left -= 1; return 1 }() : nil } }
        func makeAsyncIterator() -> Iterator { Iterator(left: count) } }
    same((try? await Web.collect(Bytes(count: 200_000), limit: 200_000))?.count, 200_000, "读取全部内容")
    same((try? await Web.collect(Bytes(count: 200_001), limit: 200_000)) == nil, true, "超过上限时放弃")
}

/// 核心库的错误信息随应用的语言改变
func languageTests() {
    func failure() -> String { do { _ = try CoreBackend(database: "relative.db"); return "" } catch { return error.localizedDescription } }
    same(failure(), "dbPath 必须是绝对路径", "核心库的中文错误")
    Language.application = .english
    same(failure(), "dbPath must be an absolute path", "核心库的英文错误")
    Language.application = .chinese
    same(failure(), "dbPath 必须是绝对路径", "改回中文")
}

await rateTests(); catalogTests(); selectionTests(); await syncTests(); pricingTests(); ccSwitchTests(); await storeTests(); await webTests(); languageTests()
print("\(checks - failures)/\(checks) 通过")
exit(failures == 0 ? 0 : 1)
