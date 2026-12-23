import Foundation

/// 跟踪一份对话记录（jsonl）的末尾，得到最近一次请求使用的模型与 effort。
/// 记录可达数 GB，因此只读末尾，之后只读新增部分。
final class TranscriptTail {
    private(set) var use = ModelUse()
    /// 最后一条回复已正常结束，之后没有新的请求。
    private(set) var ended = false
    /// 最后一条记录是“被用户中断”。
    private(set) var interrupted = false
    /// 最后一条记录是请求出错（多为达到用量上限）。出错后随即重试成功的，会有后续记录。
    private(set) var failed = false

    private var offset: UInt64 = 0
    private var inode: UInt64?

    private static let windows: [UInt64] = [256 << 10, 2 << 20, 16 << 20]
    private static let forwardLimit: UInt64 = 8 << 20

    func update(_ path: String, _ stamp: FileStamp) {
        if inode != stamp.inode || stamp.size < offset {
            inode = stamp.inode
            offset = 0
            use = ModelUse()
            ended = false
            interrupted = false
            failed = false
            readTail(path, stamp.size)
        } else if stamp.size > offset {
            if stamp.size - offset > Self.forwardLimit {
                readTail(path, stamp.size)
            } else if let data = Files.read(path, from: offset, to: stamp.size) {
                let (lines, consumed) = data.completeLines()
                lines.forEach(take)
                offset += UInt64(consumed)
            }
        }
    }

    private func readTail(_ path: String, _ size: UInt64) {
        for window in Self.windows {
            let start = size > window ? size - window : 0
            guard let data = Files.read(path, from: start, to: size) else { return }
            var (lines, consumed) = data.completeLines()
            // 从中间读起时，第一行多半不完整。
            if start > 0, !lines.isEmpty { lines.removeFirst() }
            if let last = lines.lastIndex(where: { Self.use(in: $0)?.effort != nil }) {
                lines[last...].forEach(take)
            } else if start > 0, window != Self.windows.last {
                continue
            } else {
                lines.forEach(take)
            }
            offset = start + UInt64(consumed)
            return
        }
    }

    private func take(_ line: Data) {
        if let found = Self.use(in: line) {
            // 换用不记录 effort 的模型后，不沿用上一个模型的 effort。
            use = ModelUse(model: found.model ?? use.model, effort: found.effort ?? (found.model == use.model ? use.effort : nil))
            ended = found.stopReason == "end_turn"
            interrupted = false
            failed = false
        } else if line.holds("\"isApiErrorMessage\":true"), line.holds("\"type\":\"assistant\""),
                  Files.json(line)?["isApiErrorMessage"] as? Bool == true {
            failed = true
        } else if line.holds("[Request interrupted by user"), line.holds("\"type\":\"user\"") {
            interrupted = Self.isInterruption(line)
            failed = false
        } else if line.holds("\"type\":\"user\"") {
            // 工具结果或新的提问：对话仍在继续。
            ended = false
            interrupted = false
            failed = false
        }
    }

    private struct Found {
        var model: String?
        var effort: String?
        var stopReason: String?
    }

    /// 从回复或请求记录中取模型与 effort；其他记录返回 nil。
    private static func use(in line: Data) -> Found? {
        if line.holds("\"type\":\"assistant\""), let row = Files.json(line), row["type"] as? String == "assistant" {
            guard let message = row["message"] as? [String: Any],
                  let model = message["model"] as? String, model != "<synthetic>" else { return nil }
            return Found(model: model, effort: row["effort"] as? String, stopReason: message["stop_reason"] as? String)
        }
        if line.holds("\"type\":\"api-request\""), let row = Files.json(line), row["type"] as? String == "api-request" {
            guard let params = row["params"] as? [String: Any], let model = params["model"] as? String else { return nil }
            let config = params["output_config"] as? [String: Any]
            return Found(model: model, effort: config?["effort"] as? String)
        }
        return nil
    }

    private static func isInterruption(_ line: Data) -> Bool {
        guard let row = Files.json(line), row["type"] as? String == "user",
              let message = row["message"] as? [String: Any] else { return false }
        let text: String?
        if let content = message["content"] as? String {
            text = content
        } else {
            text = (message["content"] as? [[String: Any]])?.compactMap { $0["text"] as? String }.first
        }
        return text?.hasPrefix("[Request interrupted by user") ?? false
    }
}

/// 跟踪一次 workflow 运行的 journal.jsonl。
final class Journal {
    struct Start {
        var agentID: String
        var key: String
        var label: String?
        var phase: String?
    }

    private(set) var starts: [Start] = []
    private(set) var finished: Set<String> = []
    private(set) var failed: Set<String> = []
    /// 已结束的代理。其记录不再改变，不必再读
    var settled: [String: AgentInfo] = [:]

    private var offset: UInt64 = 0
    private var inode: UInt64?

    func update(_ path: String, _ stamp: FileStamp) {
        if inode != stamp.inode || stamp.size < offset {
            inode = stamp.inode
            offset = 0
            starts = []
            finished = []
            failed = []
            settled = [:]
        }
        guard stamp.size > offset, let data = Files.read(path, from: offset, to: stamp.size) else { return }
        let (lines, consumed) = data.completeLines()
        offset += UInt64(consumed)
        for line in lines {
            guard let row = Files.json(line), let agent = row["agentId"] as? String else { continue }
            switch row["type"] as? String {
            case "started":
                starts.append(Start(agentID: agent, key: row["key"] as? String ?? agent,
                                    label: row["label"] as? String, phase: row["phase"] as? String))
            case "result": finished.insert(agent)
            case "failed": failed.insert(agent)
            default: break
            }
        }
    }
}
