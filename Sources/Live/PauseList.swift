import Foundation

/// 由本应用暂停的进程。暂停后若无人处理，进程会一直停住，因此单独记录并保存到磁盘：
/// 与会话是否仍然打开无关，应用意外退出后再次启动时也能接着处理。
struct PauseList {
    struct Item: Codable, Identifiable, Hashable {
        var id = UUID()
        var date: Date
        var keys: [ProcessKey]
        /// 为各进程一并停下的上级 shell，在该进程之后恢复（见 ProcessControl.pause）
        var holders: [ProcessKey: [ProcessKey]] = [:]
        /// 所属的会话进程，以及据以处理的设置
        var root: Int32 = 0
        var cause: Watchdog.Cause?
        @Recorded var session: String
        var process: String
        var memory: UInt64
        @Recorded var reason: String
        var automatic: Bool
        /// 预定结束的时间，以开机后的运行时间计，休眠期间不计入；nil 为不结束
        var deadline: TimeInterval?
        var condition = Watchdog.Condition.always
        /// 期满时正在监听端口的不结束
        var sparesListeners = true
        /// 内存恢复正常后自动继续运行
        var resumesWhenCalm = false
        /// 列入之前就已由本应用暂停，因此不自动继续运行
        var wasPaused = false
        var remindedAt: Date

        /// 暂停时另有打算、并非临时停住的
        fileprivate var staysPaused: Bool { wasPaused || deadline == nil && !resumesWhenCalm }
    }

    /// 读取较早的版本保存的内容：只要求处理时必需的几项，其余缺少时取默认值。
    private struct Saved: Decodable {
        var item: Item

        private enum Key: String, CodingKey { case id, date, keys, holders, root, cause, session, process, memory, reason, automatic, deadline, condition, sparesListeners, resumesWhenCalm, wasPaused, remindedAt }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: Key.self)
            func read<T: Decodable>(_ key: Key, _ fallback: T) -> T { ((try? c.decodeIfPresent(T.self, forKey: key)) ?? nil) ?? fallback }
            let date = read(.date, Date()), keys = try c.decode([ProcessKey].self, forKey: .keys)
            // 早先只有一份名单，视为各进程共用
            let shared = Dictionary(keys.map { ($0, read(.holders, [ProcessKey]())) }, uniquingKeysWith: { a, _ in a })
            item = Item(id: read(.id, UUID()), date: date, keys: keys, holders: read(.holders, shared), root: read(.root, 0), cause: read(.cause, nil), session: read(.session, ""),
                        process: read(.process, L("进程")), memory: read(.memory, 0), reason: read(.reason, ""), automatic: read(.automatic, true), deadline: read(.deadline, nil),
                        condition: read(.condition, .always), sparesListeners: read(.sparesListeners, true), resumesWhenCalm: read(.resumesWhenCalm, false),
                        wasPaused: read(.wasPaused, false), remindedAt: read(.remindedAt, date))
        }
    }

    enum Decision: Equatable {
        case terminate(Item)
        /// 等待期满而不应结束，保持暂停
        case keep(Item)
        case resume(Item)
        case remind(Item)
        /// 进程已退出或已在别处恢复，不再列出；须恢复一并停下的 shell
        case release([ProcessKey])
        /// 刚暂停就又运行起来，暂停对它无效
        case slipped(Item)
    }

    static let reminderInterval: TimeInterval = 3600

    private(set) var items: [Item] = []
    private let path: String?

    init(path: String?) {
        self.path = path
        if let path, let data = FileManager.default.contents(atPath: path), let saved = try? JSONDecoder().decode([Lenient].self, from: data) { items = saved.compactMap(\.item) }
    }

    /// 逐项读取：一项无法识别时，其余的仍须处理，否则那些进程会一直停住。
    private struct Lenient: Decodable {
        var item: Item?
        init(from decoder: Decoder) { item = try? Saved(from: decoder).item }
    }

    /// 用户手动暂停的进程，不再由看护逻辑处理
    var held: Set<ProcessKey> { Set(items.filter { !$0.automatic }.flatMap(\.keys)) }

    mutating func add(_ item: Item) {
        var item = item
        for old in items where old.keys.contains(where: item.keys.contains) {
            item.wasPaused = item.wasPaused || old.staysPaused
            // 此时上级 shell 已经停住，新的记录中仍须保留
            for (key, shells) in old.holders where item.keys.contains(key) { item.holders[key] = (item.holders[key] ?? []) + shells.filter { !(item.holders[key] ?? []).contains($0) } }
        }
        for index in items.indices {
            items[index].keys.removeAll(where: item.keys.contains)
            // 已转入新的记录；留在原处会被当作仍然需要
            for key in item.keys { items[index].holders[key] = nil }
        }
        items.removeAll { $0.keys.isEmpty }
        items.append(item)
        save()
    }

    /// 已恢复、已结束或另行处理的进程不再列出。返回因此应当恢复的 shell。
    @discardableResult
    mutating func remove(_ keys: [ProcessKey]) -> [ProcessKey] { drop { keys.contains($0) } }

    /// 上次运行时留下的：正在等待结束的恢复运行，因为等待已经中断；其余保持暂停，重新提醒。
    mutating func recover(now: Date = Date(), isPaused: (ProcessKey) -> Bool = ProcessControl.isPaused) -> [Decision] {
        let released = drop { !isPaused($0) }
        let decisions = items.map { $0.deadline == nil ? Decision.remind($0) : .resume($0) }
        for index in items.indices { items[index].remindedAt = now }
        save()
        return (released.isEmpty ? [] : [.release(released)]) + decisions
    }

    /// 每次采样后调用，uptime 为开机后的运行时间；mayTerminate 核对期满的进程此刻是否仍应结束。
    mutating func step(uptime: TimeInterval, tight: Bool, critical: Bool, calm: Bool, now: Date = Date(),
                       isPaused: (ProcessKey) -> Bool = ProcessControl.isPaused, exists: (ProcessKey) -> Bool = ProcessControl.matches,
                       mayTerminate: (Item) -> Bool = { _ in true }) -> [Decision] {
        guard !items.isEmpty else { return [] }
        let before = items
        var decisions: [Decision] = [], gone: Set<ProcessKey> = []
        for index in items.indices {
            gone.formUnion(items[index].keys.filter { !exists($0) })
            var item = items[index]
            item.keys.removeAll(where: gone.contains)
            if item.keys.isEmpty { continue }
            if let deadline = item.deadline {
                // 等待期间即使已不再停住，期满仍须有结论。
                guard uptime >= deadline else { continue }
                items[index].deadline = nil
                let holds = item.condition == .always || critical || item.condition == .tight && tight
                if holds, mayTerminate(item) { decisions.append(.terminate(item)); continue }
                items[index].resumesWhenCalm = !item.wasPaused
                items[index].remindedAt = now
                (item.resumesWhenCalm, item.remindedAt) = (items[index].resumesWhenCalm, now)
                decisions.append(.keep(item))
            } else if !item.keys.contains(where: isPaused) {
                gone.formUnion(item.keys)
                if item.automatic, now.timeIntervalSince(item.date) < 60 { decisions.append(.slipped(item)) }
            } else if item.resumesWhenCalm, calm {
                decisions.append(.resume(item))
            } else if item.automatic, now.timeIntervalSince(item.remindedAt) >= Self.reminderInterval {
                items[index].remindedAt = now
                decisions.append(.remind(item))
            }
        }
        if !gone.isEmpty {
            let released = drop(gone.contains)
            if !released.isEmpty { decisions.append(.release(released)) }
        } else if items != before { save() }
        return decisions
    }

    /// 到最近一次预定结束还有多久
    func remaining(uptime: TimeInterval) -> TimeInterval? { items.compactMap(\.deadline).min().map { max(0, $0 - uptime) } }

    /// 移除符合条件的进程，返回因此应当恢复的 shell。仍有其他暂停的进程需要它停着，或它自身也在列表中的除外。
    private mutating func drop(_ condition: (ProcessKey) -> Bool) -> [ProcessKey] {
        var released: [ProcessKey] = [], changed = false
        for index in items.indices {
            let leaving = items[index].keys.filter(condition)
            guard !leaving.isEmpty else { continue }
            changed = true
            items[index].keys.removeAll(where: leaving.contains)
            for key in leaving { released += items[index].holders.removeValue(forKey: key) ?? [] }
        }
        guard changed else { return [] }
        items.removeAll { $0.keys.isEmpty }
        save()
        let needed = Set(items.flatMap { $0.keys + $0.holders.values.joined() })
        var seen: Set<ProcessKey> = []
        return released.filter { !needed.contains($0) && seen.insert($0).inserted }
    }

    private func save() {
        guard let path else { return }
        if items.isEmpty { try? FileManager.default.removeItem(atPath: path); return }
        try? FileManager.default.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        try? JSONEncoder().encode(items).write(to: URL(fileURLWithPath: path), options: .atomic)
    }
}
