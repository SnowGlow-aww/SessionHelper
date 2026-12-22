import Foundation
@testable import SessionHelper

// 桌面应用缓存的读取。LevelDB、Snappy 与 V8 的数据均在此合成，只写出测试所需的部分；各处校验和不予核对，写为零。

private func varint(_ value: Int) -> [UInt8] {
    var rest = value, out: [UInt8] = []
    while rest > 0x7F { out.append(UInt8(rest & 0x7F) | 0x80); rest >>= 7 }
    return out + [UInt8(rest)]
}

private func little(_ value: UInt64, _ count: Int) -> [UInt8] { (0..<count).map { UInt8(truncatingIfNeeded: value >> (8 * UInt64($0))) } }

/// 固定种子的随机数（SplitMix64），每次运行的结果相同。
private struct Dice: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
    mutating func bytes(_ count: Int) -> [UInt8] { (0..<count).map { _ in UInt8.random(in: 0...255, using: &self) } }
}

/// V8 的序列化格式。
private struct V8 {
    enum Value { case text(String), number(Double), whole(Int), yes, no, null, undefined, object([(String, Value)]), list([Value]) }
    var bytes: [UInt8] = [0xFF, 0x0F]
    /// 双字节文字之前有无补零的次数
    var padded = 0, unpadded = 0

    mutating func write(_ value: Value) {
        switch value {
        case .text(let text):
            if text.unicodeScalars.allSatisfy({ $0.value < 256 }) {
                bytes += [0x22] + varint(text.unicodeScalars.count) + text.unicodeScalars.map { UInt8($0.value) }
            } else {
                let units = text.utf16.flatMap { [UInt8($0 & 0xFF), UInt8($0 >> 8)] }
                // 内容须从偶数位置开始
                if (bytes.count + 1 + varint(units.count).count) % 2 == 1 { bytes.append(0); padded += 1 } else { unpadded += 1 }
                bytes += [0x63] + varint(units.count) + units
            }
        case .number(let number): bytes += [0x4E] + little(number.bitPattern, 8)
        case .whole(let number): bytes += [0x49] + varint(number * 2)
        case .yes: bytes.append(0x54)
        case .no: bytes.append(0x46)
        case .null: bytes.append(0x30)
        case .undefined: bytes.append(0x5F)
        case .object(let fields):
            bytes.append(0x6F)
            for (key, value) in fields { write(.text(key)); write(value) }
            bytes += [0x7B] + varint(fields.count)
        case .list(let values):
            bytes += [0x41] + varint(values.count)
            for value in values { write(value) }
            bytes += [0x24, 0] + varint(values.count)
        }
    }

    static func bytes(_ value: Value) -> [UInt8] { var out = V8(); out.write(value); return out.bytes }
}

/// 会话列表中的一项，字段与次序同桌面应用的缓存。
private func remote(_ id: String, _ title: String, _ status: String = "running", life: String = "active", updated: String = "2026-12-01T08:00:00.000000Z") -> V8.Value {
    .object([("id", .text(id)), ("title", .text(title)), ("session_status", .text(status)), ("lifecycle_status", .text(life)), ("environment_id", .text("env_1")),
             ("self_hosted_runner_pool_id", .null), ("created_at", .text("2026-12-01T00:00:00.000000Z")), ("updated_at", .text(updated)), ("tags", .list([.text("a")])), ("count", .number(1))])
}

private func client(_ sessions: [V8.Value], before: [V8.Value] = []) -> V8.Value {
    .object([("timestamp", .number(1_766_000_000_000)), ("buster", .text("v1")), ("clientState", .object([("mutations", .list([])), ("queries", .list(before + [
        .object([("state", .object([("data", .object([("pages", .list(sessions)), ("more", .no), ("next", .undefined)])), ("dataUpdateCount", .whole(3))])), ("queryKey", .list([.text("sessions")]))]),
    ]))]))])
}

/// Snappy：贪婪查找重复的内容，三种回溯在条件允许时轮流使用。
private struct Snappy {
    var used: Set<String> = []
    private var turn = 0

    mutating func encode(_ bytes: [UInt8]) -> [UInt8] {
        var out = varint(bytes.count), at = 0, pending = 0, seen: [[UInt8]: Int] = [:]
        func literal(_ range: Range<Int>) -> [UInt8] {
            guard !range.isEmpty else { return [] }
            let count = range.count - 1, extra = count < 60 ? 0 : count < 256 ? 1 : count < 65536 ? 2 : 3
            return (extra == 0 ? [UInt8(count << 2)] : [UInt8((59 + extra) << 2)] + little(UInt64(count), extra)) + bytes[range]
        }
        while at < bytes.count {
            guard at + 4 <= bytes.count else { break }
            let word = Array(bytes[at..<(at + 4)])
            guard let from = seen.updateValue(at, forKey: word) else { at += 1; continue }
            var length = 4
            while at + length < bytes.count, length < 64, bytes[from + length] == bytes[at + length] { length += 1 }
            out += literal(pending..<at)
            let back = at - from
            turn += 1
            if back < 2048, turn % 3 == 0 || length < 12 {
                length = min(length, 11)
                out += [UInt8(1 | (length - 4) << 2 | (back >> 8) << 5), UInt8(back & 0xFF)]
                used.insert("一")
            } else if back < 65536, turn % 3 != 1 {
                out += [UInt8(2 | (length - 1) << 2)] + little(UInt64(back), 2)
                used.insert("二")
            } else {
                out += [UInt8(3 | (length - 1) << 2)] + little(UInt64(back), 4)
                used.insert("四")
            }
            if back < length { used.insert("重叠") }
            at += length
            pending = at
        }
        return out + literal(pending..<bytes.count)
    }

    static func encode(_ bytes: [UInt8]) -> [UInt8] { var snappy = Snappy(); return snappy.encode(bytes) }
}

/// 一次写入；value 为 nil 表示删除。
private struct Change {
    var key: [UInt8]
    var value: [UInt8]?
    var sequence: UInt64 = 0

    static func key(_ database: UInt8 = 5, _ name: String = "react-query-cache", index: UInt8 = 1) -> [UInt8] {
        [0, database, 1, index, 1] + varint(name.utf16.count) + name.utf16.flatMap { [UInt8($0 >> 8), UInt8($0 & 0xFF)] }
    }

    /// 桌面应用写入的会话列表
    static func list(_ sessions: [V8.Value], _ sequence: UInt64 = 0, compressed: Bool = true, database: UInt8 = 5) -> Change {
        let content = V8.bytes(client(sessions))
        return Change(key: key(database), value: varint(7) + (compressed ? [0xFF, 0x11, 0x02] + Snappy.encode(content) : content), sequence: sequence)
    }
    static func other(_ name: String, _ value: [UInt8], _ sequence: UInt64 = 0) -> Change { Change(key: key(5, name), value: value, sequence: sequence) }
}

/// 日志：每 32 KB 一块，写不下的记录分为首、中、尾几段；块末不足七字节时补零。
private struct Log {
    var bytes: [UInt8] = []

    mutating func record(_ content: [UInt8]) {
        var at = 0, first = true
        repeat {
            let room = 32768 - bytes.count % 32768
            if room < 7 { bytes += [UInt8](repeating: 0, count: room); continue }
            let count = min(room - 7, content.count - at), last = at + count == content.count
            bytes += [0, 0, 0, 0] + little(UInt64(count), 2) + [first ? (last ? 1 : 2) : (last ? 4 : 3)] + content[at..<(at + count)]
            (at, first) = (at + count, false)
            if last { return }
        } while true
    }

    /// 一批写入；其中各项的序号依次加一
    mutating func batch(_ sequence: UInt64, _ changes: [Change]) {
        record(little(sequence, 8) + little(UInt64(changes.count), 4) + changes.flatMap { change in
            [change.value == nil ? 0 : 1] + varint(change.key.count) + change.key + (change.value.map { varint($0.count) + $0 } ?? [])
        })
    }

    static func of(_ changes: Change...) -> [UInt8] {
        var log = Log()
        for change in changes { log.batch(change.sequence, [change]) }
        return log.bytes
    }
}

/// 表：数据块、元数据索引块、索引块与页脚。
private func table(_ changes: [Change], compressed: Bool, blockSize: Int = 4096) -> [UInt8] {
    var out: [UInt8] = []
    func block(_ rows: [(key: [UInt8], value: [UInt8])], every: Int, compressed: Bool) -> [UInt8] {
        var body: [UInt8] = [], restarts: [Int] = [], last: [UInt8] = []
        for (index, row) in rows.enumerated() {
            var shared = 0
            if index % every == 0 { restarts.append(body.count) } else { shared = zip(last, row.key).prefix { $0 == $1 }.count }
            body += varint(shared) + varint(row.key.count - shared) + varint(row.value.count) + row.key[shared...] + row.value
            last = row.key
        }
        if restarts.isEmpty { restarts = [0] }
        body += restarts.flatMap { little(UInt64($0), 4) } + little(UInt64(restarts.count), 4)
        let stored = compressed ? Snappy.encode(body) : body, handle = varint(out.count) + varint(stored.count)
        out += stored + [compressed ? 1 : 0, 0, 0, 0, 0]
        return handle
    }
    let rows = changes.sorted { $0.key == $1.key ? $0.sequence > $1.sequence : $0.key.lexicographicallyPrecedes($1.key) }
        .map { (key: $0.key + little($0.sequence << 8 | ($0.value == nil ? 0 : 1), 8), value: $0.value ?? []) }
    var index: [(key: [UInt8], value: [UInt8])] = [], group: [(key: [UInt8], value: [UInt8])] = []
    for row in rows {
        group.append(row)
        if group.reduce(0, { $0 + $1.key.count + $1.value.count }) >= blockSize { index.append((row.key, block(group, every: 16, compressed: compressed))); group = [] }
    }
    if let last = group.last { index.append((last.key, block(group, every: 16, compressed: compressed))) }
    let handles = block([], every: 1, compressed: false) + block(index, every: 1, compressed: compressed)
    return out + handles + [UInt8](repeating: 0, count: 40 - handles.count) + [0x57, 0xFB, 0x80, 0x8B, 0x24, 0x75, 0x47, 0xDB]
}

/// 一处合成的桌面应用数据目录。
private struct Place {
    let folder: String
    private var database: String { folder + "/IndexedDB/https_claude.ai_0.indexeddb.leveldb" }

    init(_ name: String) {
        folder = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/cache/\(name)"
        try! FileManager.default.createDirectory(atPath: database, withIntermediateDirectories: true)
    }
    func put(_ name: String, _ bytes: [UInt8], age: Double = 0) {
        try! Data(bytes).write(to: URL(fileURLWithPath: path(name)))
        if age != 0 { touch(name, age: age) }
    }
    func touch(_ name: String, age: Double) { try! FileManager.default.setAttributes([.modificationDate: Date().addingTimeInterval(-age)], ofItemAtPath: path(name)) }
    func remove(_ name: String) { try! FileManager.default.removeItem(atPath: path(name)) }
    func path(_ name: String) -> String { database + "/" + name }
    func blob(_ path: String, _ bytes: [UInt8], age: Double = 0) {
        let path = folder + "/IndexedDB/https_claude.ai_0.indexeddb.blob/" + path
        try! FileManager.default.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        try! Data(bytes).write(to: URL(fileURLWithPath: path))
        try! FileManager.default.setAttributes([.modificationDate: Date().addingTimeInterval(-age)], ofItemAtPath: path)
    }
    /// 不沿用先前读到的内容
    func read(_ now: Date = Date()) -> [String: DesktopCache.Entry] { DesktopCache(folder: folder).entries(now: now) }
    func title(_ id: String = "session_a") -> String? { read()[id]?.title }
}

/// 本线程占用的处理器时间（毫秒），不受同时运行的其他测试影响。
private func spent(_ body: () -> Void) -> Double {
    let start = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)
    body()
    return Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - start) / 1e6
}

func testDesktopCache() {
    testSnappy()
    testSessionList()
    testCacheFiles()
    testCacheUpdates()
    testCacheBlobs()
    testDamagedCache()
    testCacheCost()
    testCloudTasks()
}

private func testSnappy() {
    func open(_ bytes: [UInt8]) -> [UInt8]? { LevelDB.snappy(bytes[...]) }
    let abc = Array("abcdefgh".utf8)
    check(open([8, 7 << 2] + abc) == abc && open([0]) == [], "Snappy：字面量与空内容")
    let long = (0..<300).map { UInt8($0 % 251) }
    check(open(varint(100) + [60 << 2, 99] + long.prefix(100)) == Array(long.prefix(100)) && open(varint(300) + [61 << 2, 43, 1] + long) == long, "Snappy：长度另占一字节、两字节的字面量")
    check(open([12, 7 << 2] + abc + [1, 8]) == abc + abc.prefix(4) && open([13, 7 << 2] + abc + [4 << 2 | 2, 7, 0]) == abc + abc[1..<6] && open([10, 7 << 2] + abc + [1 << 2 | 3, 2, 0, 0, 0]) == abc + abc.suffix(2),
          "Snappy：一、二、四字节距离的回溯")
    check(open([12, 0, 97, 7 << 2 | 1, 1]) == [UInt8](repeating: 97, count: 12) && open([9, 2 << 2, 97, 98, 99, 5 << 2 | 2, 3, 0]) == Array("abcabcabc".utf8), "Snappy：距离小于长度时重叠复制")
    let bad: [[UInt8]] = [[], [8], [12, 7 << 2] + abc + [1, 0], [12, 7 << 2] + abc + [1, 9], [11, 7 << 2] + abc + [1, 8], [13, 7 << 2] + abc + [1, 8], [8, 7 << 2] + abc.prefix(7), [8, 60 << 2], [12, 7 << 2] + abc + [2, 1],
                          [0xFF, 0xFF, 0xFF, 0xFF, 0x7F, 0], [UInt8](repeating: 0xFF, count: 20)]
    check(bad.allSatisfy { open($0) == nil }, "Snappy：距离为零或越界、长度不符、内容不全时拒绝")

    var dice = Dice(state: 1), snappy = Snappy(), same = true
    for size in [1, 3, 59, 60, 61, 256, 257, 5000, 70000] {
        var bytes = dice.bytes(size)
        for _ in 0..<(size / 40) {
            // 前后重复的片段，以及一段相同的字节
            let from = Int.random(in: 0..<size, using: &dice), to = Int.random(in: 0..<size, using: &dice), count = min(Int.random(in: 1...90, using: &dice), size - max(from, to))
            let piece = Array(bytes[from..<(from + count)])
            bytes.replaceSubrange(to..<(to + count), with: Bool.random(using: &dice) ? piece : [UInt8](repeating: 7, count: count))
        }
        same = same && open(snappy.encode(bytes)) == bytes
    }
    check(same && snappy.used == ["一", "二", "四", "重叠"], "Snappy：编码后可还原，且用到各种回溯")
}

private func testSessionList() {
    func read(_ value: V8.Value) -> [String: DesktopCache.Entry] { DesktopCache.sessions(V8.bytes(value)) }
    var writer = V8()
    writer.write(client([remote("session_a", "Plain é title"), remote("session_bc", "整理文档"), remote("session_d", "修复 🐛 与测试", "idle"), remote("session_ef", "等待答复", "requires_action"), remote("session_g", "未知", "other")]))
    let list = DesktopCache.sessions(writer.bytes)
    for count in 1...6 { writer.write(remote("session_" + String(repeating: "z", count: count), "第 \(count) 项")) }
    let more = DesktopCache.sessions(writer.bytes)
    check((1...6).allSatisfy { more["session_" + String(repeating: "z", count: $0)]?.title == "第 \($0) 项" } && list.mapValues(\.title) == ["session_a": "Plain é title", "session_bc": "整理文档", "session_d": "修复 🐛 与测试", "session_ef": "等待答复", "session_g": "未知"] && writer.padded > 0 && writer.unpadded > 0,
          "读出单字节与双字节的标题，不论有无补零（\(writer.padded) 与 \(writer.unpadded) 处）")
    check(["session_a", "session_d", "session_ef", "session_g"].map { list[$0]?.state } == [.busy, .idle, .waiting, nil] && !list.values.contains(where: \.archived), "状态")
    let archived = read(client([remote("session_a", "甲", "idle", life: "archived"), remote("session_b", "乙", "archived")]))
    check(archived["session_a"]?.archived == true && archived["session_b"]?.archived == true, "已归档")
    let old = remote("session_a", "旧名", "running", updated: "2026-12-01T08:00:00.000000Z"), new = remote("session_a", "新名", "idle", updated: "2026-12-01T09:00:00.000000Z")
    check([[old, new], [new, old]].allSatisfy { read(client($0))["session_a"]?.title == "新名" && read(client($0))["session_a"]?.state == .idle }, "同一会话出现两次时取更新较晚的，与先后无关")

    let noise: [V8.Value] = [
        .object([("id", .text("session_a")), ("name", .text("没有标题")), ("nested", .object([("title", .text("嵌套的标题"))]))]),
        .object([("id", .text("session_x")), ("data", .object([("title", .text("嵌套的标题"))]))]),
        .object([("id", .text("session_empty")), ("title", .text(""))]),
        .object([("id", .text("msg_1")), ("title", .text("不是会话")), ("text", .text("见 session_a 与 session_zz")), ("session_id", .text("session_yy")), ("sessionId", .text("session_ww"))]),
        .object([("id", .text("session_" + String(repeating: "x", count: 80))), ("title", .text("编号过长"))]),
        .object([("id", .text("session_中文")), ("title", .text("编号不是单字节文字"))]),
        .list([.text("id"), .text("session_vv"), .text("\"id\":\"session_uu\",\"title\":\"文字中的 JSON\"")]),
        .object([("id", .number(5)), ("title", .text("编号为数字"))]),
    ]
    let mixed = read(client([remote("session_a", "session_b \"id\" session_c")] + noise, before: noise))
    check(mixed.mapValues(\.title) == ["session_a": "session_b \"id\" session_c"], "形似会话编号的其他内容不受影响：\(mixed.keys.sorted())")
    // 文字的内容恰为一个会话写成的字节
    let forged = String(decoding: V8.bytes(remote("session_b", "文字中的会话")).dropFirst(3).map(UInt16.init), as: UTF16.self)
    let inside = read(client([remote("session_a", forged), .object([("id", .text("msg_1")), ("text", .text(forged))]), remote("session_c", "其后的会话")]))
    check(inside.keys.sorted() == ["session_a", "session_c"] && inside["session_a"]?.title == forged, "文字中形似会话的字节不计入，其后的会话照常读出：\(inside.keys.sorted())")
    // 每处都像是对象的开头，且其后的内容都可以读下去；若各自从头读起，约需一分钟
    let pairs = [UInt8]((0..<10000).flatMap { _ in [0x22, 2, 105, 100, 0x22, 9] + Array("session_a".utf8) })
    let long = (0..<20000).reversed().flatMap { index -> [UInt8] in let rest = index * 8; return [0x22, 2, 105, 100, 0x22, UInt8(rest & 0x7F) | 0x80, UInt8(rest >> 7 & 0x7F) | 0x80, UInt8(rest >> 14)] }
    let used = [pairs, long].map { bytes in spent { _ = DesktopCache.sessions(bytes) } }
    check(used.allSatisfy { $0 < 500 }, String(format: "每个字节只读一次，耗时与长度成正比：%.0f 与 %.0f 毫秒", used[0], used[1]))
}

private func testCacheFiles() {
    var dice = Dice(state: 2)
    let place = Place("files")
    check(place.read().isEmpty, "没有缓存文件时为空")
    // 块末的余量不同时，分别为写不下片段头、恰好写下一个空片段，以及只写下几个字节
    var whole = true
    for room in 0...10 {
        var log = Log()
        log.batch(1, [.other("filler", dice.bytes(32768 - room - 7 - 8 - 4 - 1 - 1 - Change.key(5, "filler").count - 3))])
        guard log.bytes.count == 32768 - room else { whole = false; break }
        log.batch(2, [.list([remote("session_a", "跨块 \(room)")])])
        place.put("000004.log", log.bytes)
        whole = whole && place.title() == "跨块 \(room)"
    }
    check(whole, "日志：记录可跨越 32 KB 的块")
    var wide = Log()
    wide.batch(1, [.other("before", dice.bytes(100)), Change(key: Change.key(), value: varint(7) + V8.bytes(client([remote("session_a", "占用数块")], before: [.text(String(repeating: "填充", count: 30000))]))), .other("after", dice.bytes(50000))])
    place.put("000004.log", wide.bytes)
    check(wide.bytes.count > 5 * 32768 && place.title() == "占用数块", "日志：一批中有数项，且一项占用数块")

    place.put("000004.log", Log.of(.list([remote("session_a", "一")], 3), .list([remote("session_a", "二")], 8), Change(key: Change.key(index: 2), value: [1], sequence: 9), .other("react-query-cachf", [1], 10)))
    check(place.title() == "二", "日志：多次写入时取序号最大的，且不受其他键影响")
    place.put("000009.log", Log.of(.list([remote("session_a", "后一个日志")], 20)))
    place.put("000010.log", Log.of(.other("unrelated", [1], 30)))
    check(place.title() == "后一个日志", "日志：有数个文件时取序号最大的")

    // 残缺的记录：若仍采用，读到的会是“残缺”
    let good = Log.of(.list([remote("session_a", "完整")], 1)), partial = Log.of(.list([remote("session_a", "残缺")], 2)), body = Array(partial.dropFirst(7))
    func piece(_ kind: UInt8, _ bytes: ArraySlice<UInt8>) -> [UInt8] { [0, 0, 0, 0] + little(UInt64(bytes.count), 2) + [kind] + bytes }
    place.remove("000009.log"); place.remove("000010.log")
    var broken = good + piece(2, body[..<100]) + piece(9, [])
    broken += [UInt8](repeating: 0, count: 32768 - broken.count) + piece(4, body[100...])
    let unknown = Log.of(Change(key: Change.key(), value: nil, sequence: 2)).enumerated().map { $0 == 7 + 12 ? 5 : $1 }
    for (what, bytes) in [("缺少开头", good + piece(4, body[...])), ("中间有误", broken), ("类型不明", good + unknown), ("尚未写完", good + partial.dropLast())] {
        place.put("000004.log", bytes)
        check(place.title() == "完整", "日志：略过\(what)的记录")
    }

    let fill = (0..<400).map { Change.other("query-\($0)", Array("相同的开头 \($0)".utf8) + dice.bytes(20), 100 + UInt64($0)) }
    for compressed in [true, false] {
        let place = Place("table-\(compressed)"), what = compressed ? "压缩的表" : "未压缩的表"
        let bytes = table(fill + [.list([remote("session_a", "表中旧")], 5), .list([remote("session_a", "表中新")], 50, compressed: compressed)], compressed: compressed)
        place.put("000005.ldb", bytes)
        check(bytes.count > 3 * 4096 && place.title() == "表中新", "\(what)：有数个数据块，同一键取序号最大的")
        place.put("000003.ldb", table([.list([remote("session_a", "另一表")], 60)], compressed: compressed))
        check(place.title() == "另一表", "\(what)：有数个文件时取序号最大的，与文件名无关")
        place.put("000006.log", Log.of(.other("unrelated", [1], 600)))
        check(place.title() == "另一表", "\(what)：日志中没有时取自表")
        place.put("000006.log", Log.of(.list([remote("session_a", "日志")], 700)))
        check(place.title() == "日志", "\(what)：日志中的比表中的新")
        place.put("000006.log", Log.of(Change(key: Change.key(), value: nil, sequence: 700)))
        check(place.read().isEmpty, "\(what)：日志中已删除时不再采用表中的旧内容")
        place.remove("000006.log"); place.put("000003.ldb", table([Change(key: Change.key(), value: nil, sequence: 60)], compressed: compressed))
        check(place.read().isEmpty, "\(what)：表中已删除时不再采用较早的内容")
    }
}

private func testCacheUpdates() {
    let place = Place("updates"), start = Date()
    func log(_ changes: Change..., age: Double = 0) { var log = Log(); for change in changes { log.batch(change.sequence, [change]) }; place.put("000004.log", log.bytes, age: age) }
    log(.list([remote("session_a", "原名")], 1))
    let cache = DesktopCache(folder: place.folder)
    check(cache.entries(now: start)["session_a"]?.title == "原名" && cache.entries(now: start)["session_a"]?.state == .busy, "首次读取")
    log(.list([remote("session_a", "原名")], 1), .list([remote("session_a", "改名", "idle")], 2))
    check(cache.entries(now: start.addingTimeInterval(5))["session_a"]?.title == "原名", "十秒以内不重复查看")
    check(cache.entries(now: start.addingTimeInterval(10))["session_a"]?.title == "改名", "改名后更新")
    let stale = cache.entries(now: start.addingTimeInterval(910))
    check(stale["session_a"]?.title == "改名" && stale["session_a"]?.state == nil, "十五分钟未更新时状态为空，名称仍在")
    log(.list([remote("session_a", "改名", "idle")], 2), .other("unrelated", [1], 3), age: -915)
    check(cache.entries(now: start.addingTimeInterval(921))["session_a"]?.state == .idle, "恢复更新后重新给出状态")
    log(.list([remote("session_a", "改名")], 2), age: 1000)
    check(place.read()["session_a"].map { $0.title == "改名" && $0.state == nil } == true, "启动时缓存已较旧：只有名称")

    log(.list([remote("session_a", "再次改名")], 3))
    check(cache.entries(now: start.addingTimeInterval(-3600))["session_a"]?.title == "再次改名", "系统时间调回后照常更新")

    // 桌面应用写表时逐步写入，可能读到一半
    let tables = Place("partial"), full = table([.list([remote("session_a", "新表")], 9)], compressed: true)
    tables.put("000003.ldb", table([.list([remote("session_a", "旧表")], 2)], compressed: true))
    tables.put("000005.ldb", Array(full.prefix(full.count / 2)))
    let reader = DesktopCache(folder: tables.folder)
    check(reader.entries(now: start)["session_a"]?.title == "旧表", "尚未写完的表暂不采用")
    tables.put("000005.ldb", full)
    check(reader.entries(now: start.addingTimeInterval(11))["session_a"]?.title == "新表", "该表写完后采用")
    tables.remove("000003.ldb"); tables.remove("000005.ldb")
    check(reader.entries(now: start.addingTimeInterval(22))["session_a"]?.title == "新表", "文件暂时读不到时沿用已知的名称")
    testCacheGaps()
    // 改写内容而保持大小与修改时间不变：读到新内容即说明又读了一次
    let quiet = Place("quiet"), hidden = Log.of(Change(key: Change.key(5, "react-query-cachf"), value: Change.list([remote("session_a", "甲")]).value, sequence: 1)), shown = Log.of(.list([remote("session_a", "甲")], 1))
    quiet.put("000004.log", hidden, age: 60)
    let modified = try! FileManager.default.attributesOfItem(atPath: quiet.path("000004.log"))[.modificationDate]!
    let watched = DesktopCache(folder: quiet.folder)
    _ = watched.entries(now: start)
    quiet.put("000004.log", shown)
    try! FileManager.default.setAttributes([.modificationDate: modified], ofItemAtPath: quiet.path("000004.log"))
    check(hidden.count == shown.count && watched.entries(now: start.addingTimeInterval(11)).isEmpty && quiet.title() == "甲", "没有会话列表时，文件不变也不重复读取")
}

/// 有的文件一时读不到，以及内容从缓存中消失。
private func testCacheGaps() {
    let start = Date()
    func later(_ steps: Double) -> Date { start.addingTimeInterval(steps * 11) }
    // 列出文件之后、读取之前，日志可能已合并为表并删除；以没有读取权限代替
    let place = Place("gaps"), old = table([.list([remote("session_a", "旧名")], 2)], compressed: true)
    place.put("000003.ldb", old)
    place.put("000004.log", Log.of(.list([remote("session_a", "新名")], 9)))
    let cache = DesktopCache(folder: place.folder)
    _ = cache.entries(now: start)
    place.put("000004.log", Log.of(.list([remote("session_a", "新名")], 9), .list([remote("session_a", "再次改名")], 10)))
    chmod(place.path("000004.log"), 0)
    check(cache.entries(now: later(1))["session_a"]?.title == "新名", "日志一时读不到时，不退回到表中的旧名称")
    chmod(place.path("000004.log"), 0o600)
    check(cache.entries(now: later(2))["session_a"]?.title == "再次改名", "日志恢复可读后，即使没有变化也会再读")
    // 列出后即已删除的文件，以指向不存在之处的链接代替
    place.remove("000004.log")
    try! FileManager.default.createSymbolicLink(atPath: place.path("000004.log"), withDestinationPath: place.path("missing"))
    check(cache.entries(now: later(3))["session_a"]?.title == "再次改名", "日志在列出后消失时，不退回到表中的旧名称")

    let tables = Place("gaps-table")
    tables.put("000003.ldb", old); chmod(tables.path("000003.ldb"), 0)
    let reader = DesktopCache(folder: tables.folder)
    check(reader.entries(now: start).isEmpty, "表读不到时为空")
    chmod(tables.path("000003.ldb"), 0o600)
    check(reader.entries(now: later(1))["session_a"]?.title == "旧名", "表恢复可读后会再读")

    let gone = Place("gone"), watched = DesktopCache(folder: gone.folder)
    let full = Change.list([remote("session_a", "甲"), remote("session_b", "乙", life: "archived"), remote("session_c", "丙")], 1)
    gone.put("000004.log", Log.of(full))
    check(watched.entries(now: start)["session_a"]?.state == .busy, "消失之前有状态")
    let short = Change.list([remote("session_c", "丙", "idle", updated: "2026-12-02T08:00:00.000000Z")], 2)
    gone.put("000004.log", Log.of(full, short))
    let left = watched.entries(now: later(1))
    check(left["session_a"].map { $0.title == "甲" && !$0.archived && $0.state == nil } == true && left["session_b"]?.archived == true && left["session_c"]?.state == .idle, "不再列于其中的会话只保留名称与是否归档")
    gone.put("000004.log", Log.of(full, short, Change(key: Change.key(), value: nil, sequence: 3)))
    let last = watched.entries(now: later(2))
    check(last["session_c"].map { $0.title == "丙" && $0.state == nil } == true && last.count == 3, "缓存已删除后只保留名称，不再给出状态")
}

private func testCacheBlobs() {
    let place = Place("blobs")
    func pointer(_ size: Int, _ sequence: UInt64) -> Change { Change(key: Change.key(0x1A), value: varint(300) + [0xFF, 0x11, 0x01] + varint(size) + varint(0), sequence: sequence) }
    func content(_ title: String) -> [UInt8] { V8.bytes(client([remote("session_a", title)])) }
    let plain = content("另存为文件"), packed = [0xFF, 0x11, 0x02] + Snappy.encode(content("另存且压缩"))
    place.blob("1a/00/1", plain); place.blob("1a/00/2", packed)
    place.put("000004.log", Log.of(pointer(plain.count, 1)))
    check(place.title() == "另存为文件", "内容过大、另存为文件时从该文件读取")
    place.put("000004.log", Log.of(pointer(packed.count, 2)))
    check(place.title() == "另存且压缩", "另存的文件可以是压缩的")
    let (first, second) = (content("甲甲"), content("乙乙"))
    place.blob("1a/00/3", first, age: 5); place.blob("1a/01/104", second, age: 100); place.blob("5/00/1", second)
    place.put("000004.log", Log.of(pointer(first.count, 3)))
    check(first.count == second.count && place.title() == "甲甲", "大小相同时取最近写入的，且不取其他库的文件")
    let cache = DesktopCache(folder: place.folder), start = Date()
    _ = cache.entries(now: start)
    place.put("000004.log", Log.of(pointer(12345, 4)))
    check(cache.entries(now: start.addingTimeInterval(11))["session_a"]?.title == "甲甲" && place.read().isEmpty, "找不到该文件时沿用已知的名称")
}

private func testDamagedCache() {
    var dice = Dice(state: 3)
    let sessions = (0..<6).map { remote("session_\($0)", $0 % 2 == 0 ? "标题 \($0)" : "title \($0)") }, content = V8.bytes(client(sessions)), packed = Snappy.encode(content)
    func harm(_ bytes: [UInt8]) -> [UInt8] {
        var bytes = bytes
        for _ in 0..<Int.random(in: 1...4, using: &dice) where !bytes.isEmpty {
            let at = Int.random(in: 0..<bytes.count, using: &dice)
            switch Int.random(in: 0..<7, using: &dice) {
            case 0: bytes.removeLast(bytes.count - at)
            case 1: bytes[at] = [0, 0x7F, 0x80, 0xFF].randomElement(using: &dice)!
            case 2: bytes[at] ^= 1 << UInt8.random(in: 0..<8, using: &dice)
            case 3: bytes.insert(contentsOf: dice.bytes(Int.random(in: 1...12, using: &dice)), at: at)
            case 4: bytes.removeSubrange(at..<min(bytes.count, at + Int.random(in: 1...12, using: &dice)))
            case 5: for index in at..<min(bytes.count, at + 10) { bytes[index] = 0xFF }
            default: bytes[at] = UInt8.random(in: 0...255, using: &dice)
            }
        }
        return bytes
    }
    var log = Log()
    log.batch(1, [.other("filler", dice.bytes(32700))]); log.batch(2, [.list(sessions), .other("after", dice.bytes(40))])
    let few = (0..<20).map { Change.other("q\($0)", dice.bytes(12), UInt64($0)) } + [.list(sessions, 50), .list(sessions, 40, compressed: false)]
    let files = [("000004.log", log.bytes), ("000004.log", Log.of(.list(sessions, 2))), ("000005.ldb", table(few, compressed: true, blockSize: 600)), ("000005.ldb", table(few, compressed: false, blockSize: 600))]
    // 陷入死循环时由系统结束测试进程
    alarm(120)
    let place = Place("damaged")
    // 页脚所指的索引块恰好止于文件末尾、超出末尾，或起于末尾；标识不符
    let sound = files[3].1, body = sound.count - 48
    func footer(_ at: Int, _ size: Int) -> [UInt8] { let handles = [0, 0] + varint(at) + varint(size); return sound.prefix(body) + handles + [UInt8](repeating: 0, count: 40 - handles.count) + sound.suffix(8) }
    for (at, size) in [(0, sound.count), (10, sound.count - 10), (sound.count - 1, 1), (sound.count - 1, 0), (sound.count, 0), (body, Int.max - body)] {
        place.put("000005.ldb", footer(at, size))
        check(place.read().isEmpty, "索引块的位置有误时略过：\(at) 起 \(size) 字节")
    }
    place.put("000005.ldb", sound.dropLast() + [0])
    check(place.read().isEmpty, "页脚标识不符的表不采用")
    place.remove("000005.ldb")
    var intact = 0, lost = 0
    for (name, bytes) in files {
        place.put(name, bytes)
        check(place.read().count == 6, "未损坏时可以读出（\(name)，\(bytes.count) 字节）")
        for _ in 0..<1500 {
            place.put(name, harm(bytes))
            if place.read().count == 6 { intact += 1 } else { lost += 1 }
        }
        // 页脚与末尾的几块最易越界，逐字节截断与改写
        for cut in 1...min(120, bytes.count) {
            place.put(name, Array(bytes.dropLast(cut))); _ = place.read()
            var changed = bytes; changed[bytes.count - cut] = 0xFF
            place.put(name, changed); _ = place.read()
        }
        place.remove(name)
    }
    check(intact > 100 && lost > 100, "文件被截断或改坏 6000 次，均不崩溃（仍可读出 \(intact) 次）")
    for _ in 0..<4000 {
        _ = LevelDB.snappy(harm(packed)[...])
        _ = DesktopCache.sessions(harm(content))
    }
    for _ in 0..<2000 { let noise = dice.bytes(Int.random(in: 0...200, using: &dice)); _ = LevelDB.snappy(noise[...]); _ = DesktopCache.sessions(noise) }
    alarm(0)
    check(true, "压缩内容与会话列表被改坏 10000 次，均不崩溃")
}

private func testCacheCost() {
    // 日志至多约 4 MB；其中会话列表写入数十次，其余为别的内容
    var dice = Dice(state: 4), log = Log()
    let noise = dice.bytes(60000), many = (0..<200).map { remote("session_\($0)", "会话 \($0)", updated: "2026-12-01T08:00:00.\(100_000 + $0)Z") }
    let list = Change.list(many)
    for index in 0..<60 { log.batch(UInt64(index), [index % 2 == 0 ? list : .other("noise", noise)]) }
    while log.bytes.count < 4 << 20 { log.batch(100, [.other("noise", noise)]) }
    let place = Place("cost"), start = Date()
    place.put("000004.log", log.bytes)
    let cache = DesktopCache(folder: place.folder)
    var now = start, count = 0
    let first = spent { count = cache.entries(now: now).count }
    let still = spent { for _ in 0..<50 { now += 11; _ = cache.entries(now: now) } } / 50
    let moving = (0..<10).map { index -> Double in
        log.batch(UInt64(200 + index), [.other("noise", [1])]); place.put("000004.log", log.bytes); now += 11
        return spent { _ = cache.entries(now: now) }
    }.reduce(0, +) / 10
    print(String(format: "      4 MB 日志：首次 %.1f 毫秒，无变化 %.2f 毫秒，有变化 %.1f 毫秒", first, still, moving))
    check(count == 200 && first < 300 && still < 5 && moving < 50, "读取的耗时在限度之内")
}

/// 会话记录 → hostSessionId → 桌面记录 → cloudSpawnedTasks，名称与状态取自缓存。
private func testCloudTasks() {
    let place = Place("cloud"), desktop = place.folder + "/claude-code-sessions"
    session("cloud", host: "local_cloud")
    write("\(desktop)/a/b/local_cloud.json", text(["title": "本机会话", "cloudSpawnedTasks": [
        ["sessionId": "session_a", "title": "派出时甲"], ["sessionId": "session_b", "title": "派出时乙"], ["sessionId": "session_c", "title": "派出时丙"], ["sessionId": "session_d"], ["sessionId": "session_e", "title": "刚派出的"],
        ["sessionId": "session_../x", "title": "编号有误"], ["title": "没有编号"],
    ]]))
    func tasks(_ source: ClaudeSource, _ now: Date) -> [CloudTask]? { source.sessions(now: now).first { $0.id == "cloud" }?.cloud }
    let start = Date(), source = ClaudeSource(claude: claude, desktop: desktop)
    check(tasks(source, start)?.map(\.title) == ["派出时甲", "派出时乙", "派出时丙", "云端会话", "刚派出的"] && tasks(source, start)?.allSatisfy { $0.state == nil } == true, "没有缓存时沿用派出时的标题")
    place.put("000005.ldb", table([.list([remote("session_a", "先前的名称"), remote("session_c", "丙")], 5)], compressed: true))
    place.put("000006.log", Log.of(.list([remote("session_a", "改名后的甲"), remote("session_c", "丙", "idle", life: "archived"), remote("session_d", "Fourth", "requires_action"), remote("session_other", "别处派出的")], 9)))
    let listed = tasks(source, start.addingTimeInterval(11))
    check(listed?.map(\.id) == ["session_a", "session_d", "session_e"] && listed?.map(\.title) == ["改名后的甲", "Fourth", "刚派出的"], "改名后以缓存为准；已归档的，以及较早派出而已不在缓存中的不列出；刚派出、尚未写入缓存的沿用原标题")
    check(listed?.map(\.state) == [.busy, .waiting, nil] && listed?.first?.link?.absoluteString == "https://claude.ai/code/session_a", "云端会话的状态与链接")
    let later = tasks(source, start.addingTimeInterval(1000))
    check(later?.map(\.title) == ["改名后的甲", "Fourth", "刚派出的"] && later?.allSatisfy { $0.state == nil } == true, "缓存久未更新时只保留名称")
    try! FileManager.default.removeItem(atPath: "\(claude)/sessions/cloud.json")
}
