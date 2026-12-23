import Foundation
@testable import SessionHelper

func json(_ object: Any) -> Data { try! JSONSerialization.data(withJSONObject: object, options: .fragmentsAllowed) }

/// 与 model_pricing.rs 相同规则的内存实现
final class MemoryBackend: UsageBackend, @unchecked Sendable {
    var config: [String: Any] = [:]
    /// 依次取用的设置：模拟下载期间发生的改动
    var script: [[String: Any]] = []
    var rows: [[String: Any]] = []
    var models: [[String: Any]] = []
    var recorded: [[String: Any]] = []
    var updates: [[String: Any]] = []
    var saved: [[String: Any]] = []
    var calls: [String] = []
    var reject = false
    var failing: Set<String> = []
    var retained: [Int] = []

    /// 每次调用期间执行
    var during: (() -> Void)?

    func call(_ command: String, _ a: [String: Any]) throws -> Data {
        calls.append(command)
        during?()
        // 与正式实现一致：参数必须能写成 JSON
        let a = try JSONSerialization.jsonObject(with: JSONSerialization.data(withJSONObject: a)) as! [String: Any]
        if failing.contains(command) { throw UsageError(message: "失败") }
        switch command {
        case "get_models_dev_sync_config":
            if !script.isEmpty { config = script.removeFirst() }
            return json(["config": config, "configPath": "/tmp/model-pricing.json"])
        case "save_models_dev_sync_config": config = a["config"] as! [String: Any]; saved.append(config); return json(NSNull())
        case "record_models_dev_sync_result":
            recorded.append(a)
            if reject || a["expectedSource"] as? String != config["source"] as? String { return json(NSNull()) }
            let r = a["result"] as! [String: Any]
            if r["status"] as? String == "success" {
                config["lastSyncAt"] = r["syncedAt"]; config["lastSyncError"] = NSNull()
                return json((r["entries"] as! [Any]).count)
            }
            config["lastSyncError"] = r["error"]
            return json(0)
        case "get_model_pricing": return json(rows)
        case "update_model_pricing": updates.append(a); return json(NSNull())
        case "delete_model_pricing": return json(NSNull())
        case "maintain": retained.append(a["retainDays"] as! Int); return json(NSNull())
        case "get_model_stats": return json(models)
        case "import_cc_switch": return json(["requests": 1200, "dailyRollups": 90, "pricing": 40, "syncedFiles": 300])
        case "rebuild_codex_usage": return json(["imported": 5, "skipped": 0, "filesScanned": 3, "suspectedDuplicates": 1, "deferredFiles": 2, "errors": []])
        case "sync_session_usage": return json(["imported": 1200, "skipped": 0, "filesScanned": 3, "suspectedDuplicates": 0, "deferredFiles": 0, "errors": []])
        default: return json(NSNull())
        }
    }
}

