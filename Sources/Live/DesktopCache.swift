import Foundation

/// 从 Claude 桌面应用在本机的缓存中得出云端会话现在的名称与状态。全程只读。
///
/// 派出云端会话时，本机的记录只写下当时的标题；之后改名、归档或运行结束都不再写回。桌面应用把会话列表缓存在自己的 IndexedDB 中，
/// 存储为 LevelDB：最近的写入在 *.log，较早的在 *.ldb。这里只查找会话列表所在的一项，且只取其中的编号、名称与状态。
final class DesktopCache {
    struct Entry: Equatable {
        var title: String
        var archived = false
        /// 桌面应用近来没有更新缓存时为 nil
        var state: SessionState?
        fileprivate var updated = ""
    }

    private let folder: String, blobs: String
    private var checked = Date.distantPast
    private var signature: [String: FileStamp] = [:]
    /// 读到过的会话，以及最近一次读出的内容的序号；序号未变时不必重新解读
    private var known: [String: Entry] = [:]
    private var sequence: UInt64?
    private var fresh = false
    /// 已写成的 *.ldb 不再改变，每个只读一次；正在写入的读不出内容，写完后大小不同，会再读一次
    private var tables: [String: (stamp: FileStamp, item: Item?)] = [:]

    /// value 为 nil 表示已删除
    fileprivate struct Item { var sequence: UInt64; var database: UInt8; var value: [UInt8]? }

    /// folder 为桌面应用的数据目录
    init(folder: String) {
        let base = folder + "/IndexedDB/https_claude.ai_0.indexeddb"
        (self.folder, blobs) = (base + ".leveldb", base + ".blob")
    }

    /// 至多每十秒查看一次，且只在文件有变化时重新读取。
    func entries(now: Date) -> [String: Entry] {
        if now.timeIntervalSince(checked) >= 10 || now < checked {
            checked = now
            let names = Files.names(in: folder).filter { $0.hasSuffix(".log") || $0.hasSuffix(".ldb") }
            let stamps = Dictionary(names.compactMap { name in FileStamp(folder + "/" + name).map { (name, $0) } }, uniquingKeysWith: { a, _ in a })
            fresh = stamps.values.map(\.modified).max().map { now.timeIntervalSince($0) < 900 } ?? false
            // 列出后文件可能随即被合并、删除。有任何一个读不到时不作判断，留待下次，以免退回到较早的内容
            if stamps != signature, stamps.count == names.count { try? refresh(stamps) }
        }
        return fresh ? known : stateless
    }

    private func refresh(_ stamps: [String: FileStamp]) throws {
        let item = try newest(stamps)
        signature = stamps
        guard let item, item.sequence != sequence else { return }
        // 列表只含最近更新的几十个；不在其中的，以及缓存已删除或读不出时，只保留名称与是否归档
        known = stateless
        guard let value = unwrap(item) else { return }
        known.merge(Self.sessions(value)) { $1 }
        sequence = item.sequence
    }

    private var stateless: [String: Entry] { known.mapValues { var entry = $0; entry.state = nil; return entry } }

    /// 序号最大的即为最近一次写入。日志总是比表新，日志中有时不必再读表。
    private func newest(_ stamps: [String: FileStamp]) throws -> Item? {
        func latest(_ items: [Item?]) -> Item? { items.compactMap { $0 }.max { $0.sequence < $1.sequence } }
        func read(_ name: String) throws -> [UInt8] { [UInt8](try Data(contentsOf: URL(fileURLWithPath: folder + "/" + name))) }
        tables = tables.filter { stamps[$0.key] == $0.value.stamp }
        return try latest(stamps.keys.filter { $0.hasSuffix(".log") }.map { LevelDB.log(try read($0)) }) ?? latest(stamps.filter { $0.key.hasSuffix(".ldb") }.map { name, stamp in
            if let done = tables[name] { return done.item }
            let item = LevelDB.table(try read(name))
            tables[name] = (stamp, item)
            return item
        })
    }

    /// 值的开头为版本号；其后的 FF 11 02 表示经 Snappy 压缩，FF 11 01 表示内容过大、另存为文件。
    private func unwrap(_ item: Item) -> [UInt8]? {
        func open(_ bytes: ArraySlice<UInt8>) -> [UInt8]? { bytes.starts(with: [0xFF, 0x11, 0x02]) ? LevelDB.snappy(bytes.dropFirst(3)) : Array(bytes) }
        var reader = LevelDB.Reader((item.value ?? [])[...])
        guard reader.varint() != nil else { return nil }
        guard reader.rest.starts(with: [0xFF, 0x11, 0x01]) else { return open(reader.rest) }
        reader = LevelDB.Reader(reader.rest.dropFirst(3))
        guard let size = reader.varint() else { return nil }
        let base = blobs + "/" + String(item.database, radix: 16)
        let file = Files.names(in: base).flatMap { folder in Files.names(in: base + "/" + folder).map { base + "/" + folder + "/" + $0 } }
            .compactMap { path in FileStamp(path).map { (path, $0) } }.filter { $0.1.size == size }.max { $0.1.modified < $1.1.modified }
        return file.flatMap { FileManager.default.contents(atPath: $0.0) }.flatMap { open([UInt8]($0)[...]) }
    }

    // MARK: 会话列表

    /// 列表以 V8 的序列化格式保存。逐个查找 id 为 session_… 的对象，依次读取其后的文字项。
    static func sessions(_ bytes: [UInt8]) -> [String: Entry] {
        let mark = Array("\"\u{2}id\"".utf8), prefix = Array("session_".utf8)
        var result: [String: Entry] = [:], at = 0
        func next() -> Int? {
            bytes.withUnsafeBytes { all in
                all.baseAddress.flatMap { base in memmem(base + at, all.count - at, mark, mark.count).map { UnsafeRawPointer($0) - base + mark.count } }
            }
        }
        while let found = next() {
            var reader = LevelDB.Reader(bytes[(found - 1)...]), fields: [String: String] = [:]
            // 读过的部分不再查找：文字中形似对象的内容不计入，也不会反复读取同一段
            defer { at = reader.rest.startIndex }
            guard let id = reader.text() else { continue }
            // 遇到嵌套的内容即止；所需的几项都在其前
            while fields.count < 24, let key = reader.text(), let value = reader.scalar() { fields[key] = value }
            guard id.utf8.starts(with: prefix), id.utf8.count < 64, let title = fields["title"], !title.isEmpty else { continue }
            let status = fields["session_status"], updated = fields["updated_at"] ?? ""
            let entry = Entry(title: title, archived: fields["lifecycle_status"] == "archived" || status == "archived",
                              state: status == "running" ? .busy : status == "idle" ? .idle : status == "requires_action" ? .waiting : nil, updated: updated)
            if let other = result[id], other.updated >= updated { continue }
            result[id] = entry
        }
        return result
    }
}

/// LevelDB 文件的最小读取：只找出键为 react-query-cache 的最新一项。格式有误之处一律略过，不会越界。
enum LevelDB {
    struct Reader {
        private(set) var rest: ArraySlice<UInt8>
        init(_ bytes: ArraySlice<UInt8>) { rest = bytes }

        mutating func byte() -> UInt8? { rest.popFirst() }
        mutating func take(_ count: UInt64) -> ArraySlice<UInt8>? {
            guard count <= UInt64(rest.count) else { return nil }
            defer { rest = rest.dropFirst(Int(count)) }
            return rest.prefix(Int(count))
        }
        mutating func varint() -> UInt64? {
            var value: UInt64 = 0, shift: UInt64 = 0
            while let next = byte() {
                guard shift < 63 else { return nil }
                value |= UInt64(next & 0x7F) << shift
                if next < 0x80 { return value }
                shift += 7
            }
            return nil
        }
        mutating func little(_ count: Int) -> UInt64? { take(UInt64(count))?.reversed().reduce(0) { $0 << 8 | UInt64($1) } }

        /// V8 的文字：" 为单字节，c 为 UTF-16；其前可能有补齐用的零。
        mutating func text() -> String? {
            while rest.first == 0 { rest = rest.dropFirst() }
            guard let kind = rest.first, kind == 0x22 || kind == 0x63 else { return nil }
            rest = rest.dropFirst()
            guard let count = varint(), let bytes = take(count) else { return nil }
            return kind == 0x22 ? String(decoding: bytes.map(UInt16.init), as: UTF16.self)
                : String(decoding: stride(from: bytes.startIndex, to: bytes.endIndex - 1, by: 2).map { UInt16(bytes[$0]) | UInt16(bytes[$0 + 1]) << 8 }, as: UTF16.self)
        }
        /// 文字，或真、假、空一类没有内容的值；其他类型返回 nil。
        mutating func scalar() -> String? {
            if let text = text() { return text }
            guard let kind = rest.first, [0x54, 0x46, 0x30, 0x5F].contains(kind) else { return nil }
            rest = rest.dropFirst()
            return ""
        }
    }

    /// 对象仓库中的数据项：前缀为库、仓库、索引（1 为数据本身），其后为 UTF-16BE 的键。
    private static let name: [UInt8] = [0x01, 17] + "react-query-cache".utf16.flatMap { [UInt8($0 >> 8), UInt8($0 & 0xFF)] }
    private static func database(_ key: ArraySlice<UInt8>) -> UInt8? {
        guard key.count == 4 + name.count, key.first == 0, key[key.startIndex + 3] == 1, key.dropFirst(4).elementsEqual(name) else { return nil }
        return key[key.startIndex + 1]
    }

    /// 日志：每 32 KB 一块，块内为带类型的片段（1 完整，2、3、4 为首、中、尾），拼成一批写入。
    fileprivate static func log(_ bytes: [UInt8]) -> DesktopCache.Item? {
        var best: DesktopCache.Item?, batch: [UInt8]?
        func apply(_ bytes: [UInt8]) {
            var reader = Reader(bytes[...])
            guard let first = reader.little(8), let count = reader.little(4) else { return }
            for index in 0..<count {
                // 0 为删除，1 为写入
                guard let kind = reader.byte(), kind < 2, let length = reader.varint(), let key = reader.take(length) else { return }
                var value: ArraySlice<UInt8>?
                if kind == 1 {
                    guard let size = reader.varint(), let bytes = reader.take(size) else { return }
                    value = bytes
                }
                if let database = database(key), first &+ index >= best?.sequence ?? 0 { best = .init(sequence: first &+ index, database: database, value: value.map(Array.init)) }
            }
        }
        for block in stride(from: 0, to: bytes.count, by: 32768) {
            var reader = Reader(bytes[block..<min(block + 32768, bytes.count)])
            // 块末不足以写下片段头时补零
            while reader.rest.count >= 7 {
                guard reader.little(4) != nil, let length = reader.little(2), let kind = reader.byte(), (1...4).contains(kind), let part = reader.take(length) else { batch = nil; break }
                if kind == 1 || kind == 2 { batch = [] }
                // 缺少开头的片段不完整，略过
                batch? += part
                if kind == 1 || kind == 4 { batch.map(apply); batch = nil }
            }
        }
        return best
    }

    private static let magic: [UInt8] = [0x57, 0xFB, 0x80, 0x8B, 0x24, 0x75, 0x47, 0xDB]
    /// 表：文件末尾指出索引所在，索引逐一指向数据块；键只写出与前一个不同的部分。
    fileprivate static func table(_ bytes: [UInt8]) -> DesktopCache.Item? {
        guard bytes.count > 48 else { return nil }
        var footer = Reader(bytes.suffix(48)), best: DesktopCache.Item?
        guard bytes.suffix(8).elementsEqual(magic), footer.varint() != nil, footer.varint() != nil, let at = footer.varint(), let size = footer.varint(), let index = block(bytes, at, size) else { return nil }
        each(index) { _, handle in
            var reader = Reader(handle)
            guard let at = reader.varint(), let size = reader.varint(), let data = block(bytes, at, size) else { return }
            each(data) { key, value in
                guard key.count > 8, let database = database(key.dropLast(8)) else { return }
                // 键的末尾八字节为序号与类型，类型 0 为删除
                let tail = key.suffix(8).reversed().reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
                if tail >> 8 >= best?.sequence ?? 0 { best = .init(sequence: tail >> 8, database: database, value: tail & 0xFF == 1 ? Array(value) : nil) }
            }
        }
        return best
    }

    private static func block(_ bytes: [UInt8], _ at: UInt64, _ size: UInt64) -> [UInt8]? {
        guard at < UInt64(bytes.count), size < UInt64(bytes.count) - at else { return nil }
        let start = Int(at), end = start + Int(size)
        return bytes[end] == 1 ? snappy(bytes[start..<end]) : bytes[end] == 0 ? Array(bytes[start..<end]) : nil
    }

    private static func each(_ block: [UInt8], _ body: (ArraySlice<UInt8>, ArraySlice<UInt8>) -> Void) {
        guard block.count >= 4 else { return }
        var tail = Reader(block.suffix(4))
        guard let restarts = tail.little(4), restarts * 4 + 4 <= UInt64(block.count) else { return }
        var reader = Reader(block[..<(block.count - 4 - Int(restarts) * 4)]), key: [UInt8] = []
        while !reader.rest.isEmpty {
            guard let shared = reader.varint(), let added = reader.varint(), let size = reader.varint(), shared <= UInt64(key.count), let suffix = reader.take(added), let value = reader.take(size) else { return }
            key.removeLast(key.count - Int(shared))
            key += suffix
            body(key[...], value)
        }
    }

    static func snappy(_ bytes: ArraySlice<UInt8>) -> [UInt8]? {
        var reader = Reader(bytes)
        guard let size = reader.varint(), size <= 64 << 20 else { return nil }
        var out: [UInt8] = []
        out.reserveCapacity(Int(size))
        while let tag = reader.byte() {
            var count = UInt64(tag >> 2) + 1, back: UInt64
            switch tag & 3 {
            case 0:
                if count > 60 { guard let long = reader.little(Int(count) - 60) else { return nil }; count = long + 1 }
                guard UInt64(out.count) + count <= size, let literal = reader.take(count) else { return nil }
                out += literal
                continue
            case 1:
                guard let low = reader.byte() else { return nil }
                count = UInt64(tag >> 2 & 7) + 4
                back = UInt64(tag >> 5) << 8 | UInt64(low)
            default:
                guard let long = reader.little(tag & 3 == 2 ? 2 : 4) else { return nil }
                back = long
            }
            guard back > 0, back <= UInt64(out.count), UInt64(out.count) + count <= size else { return nil }
            // 距离可以小于长度，须逐个复制
            for _ in 0..<count { out.append(out[out.count - Int(back)]) }
        }
        return out.count == Int(size) ? out : nil
    }
}
