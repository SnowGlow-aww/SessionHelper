import Foundation

/// 由会话编号查出名称与打开链接，供用量按会话列出。只读各工具写在本机的记录。
final class SessionNames {
    struct Entry: Hashable {
        var name: String
        var link: URL?
    }

    private let claude: String
    private let desktop: String
    private let codex: String
    private let antigravity: [String]
    private var records: [String: (stamp: FileStamp, session: String?, entry: Entry?)] = [:]
    private var titles: [String: Entry?] = [:]

    init(claude: String, desktop: String, codex: String, antigravity: [String]) {
        (self.claude, self.desktop, self.codex, self.antigravity) = (claude, desktop, codex, antigravity)
    }

    convenience init(claudeFolder: String? = nil) {
        let env = ProcessInfo.processInfo.environment, home = NSHomeDirectory()
        self.init(claude: claudeFolder ?? env["CLAUDE_CONFIG_DIR"] ?? home + "/.claude",
                  desktop: home + "/Library/Application Support/Claude/claude-code-sessions",
                  codex: env["CODEX_HOME"] ?? home + "/.codex",
                  antigravity: ["antigravity", "antigravity-cli", "antigravity-ide"].map { "\(home)/.gemini/\($0)" })
    }

    /// 键为会话编号。查不到的不出现在结果中。
    func names(_ sessions: [(app: String, id: String)]) -> [String: Entry] {
        var result: [String: Entry] = [:]
        let wanted = Dictionary(grouping: sessions, by: \.app).mapValues { Set($0.map(\.id)) }
        if let ids = wanted["claude"] { claudeNames(ids, &result) }
        if let ids = wanted["codex"] { codexNames(ids, &result) }
        if let ids = wanted["agy"] { antigravityNames(ids, &result) }
        return result
    }

    private func claudeNames(_ ids: Set<String>, _ result: inout [String: Entry]) {
        for account in Files.names(in: desktop) {
            for organisation in Files.names(in: "\(desktop)/\(account)") {
                let folder = "\(desktop)/\(account)/\(organisation)"
                for name in Files.names(in: folder) where name.hasPrefix("local_") && name.hasSuffix(".json") {
                    let path = "\(folder)/\(name)"
                    guard let stamp = FileStamp(path) else { continue }
                    if records[path]?.stamp != stamp {
                        let record = Files.json(path)
                        let title = (record?["title"] as? String).flatMap { $0.isEmpty ? nil : $0 }
                        records[path] = (stamp, record?["cliSessionId"] as? String, title.map { Entry(name: $0, link: URL(string: "claude://claude.ai/epitaxy/\(name.dropLast(5))")) })
                    }
                    if let known = records[path], let session = known.session, ids.contains(session), let entry = known.entry { result[session] = entry }
                }
            }
        }
        // 终端会话没有桌面版记录，名称取自改名时另存的文件。
        let projects = Files.names(in: claude + "/projects")
        for id in ids where result[id] == nil {
            if let known = titles[id] { result[id] = known; continue }
            let title = projects.lazy.compactMap { Files.json("\(self.claude)/projects/\($0)/\(id)/custom-title.json")?["customTitle"] as? String }.first { !$0.isEmpty }
            titles[id] = title.map { Entry(name: $0) }
            result[id] = title.map { Entry(name: $0) }
        }
    }

    private func codexNames(_ ids: Set<String>, _ result: inout [String: Entry]) {
        guard let data = FileManager.default.contents(atPath: codex + "/session_index.jsonl") else { return }
        // 改名会追加新的一行，以最后一行为准。
        for line in data.split(separator: 0x0A) {
            guard let row = Files.json(line), let id = row["id"] as? String, ids.contains(id), let name = row["thread_name"] as? String, !name.isEmpty else { continue }
            result[id] = Entry(name: name, link: URL(string: "codex://threads/\(id)"))
        }
    }

    private func antigravityNames(_ ids: Set<String>, _ result: inout [String: Entry]) {
        for root in antigravity {
            guard let reader = SQLiteReader(root + "/conversation_summaries.db") else { continue }
            for row in reader.rows("SELECT conversation_id, title FROM conversation_summaries") ?? [] where row.count == 2 {
                guard let id = row[0].string, ids.contains(id), let title = row[1].string, let name = SessionTitle.clean(title) else { continue }
                result[id] = Entry(name: name)
            }
        }
    }
}
