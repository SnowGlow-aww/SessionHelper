import Foundation
import SQLite3

enum SQLiteValue {
    case null
    case integer(Int64)
    case real(Double)
    case text(String)
    case blob(Data)

    var int: Int? {
        switch self {
        case .integer(let value): return Int(value)
        case .real(let value): return Int(value)
        default: return nil
        }
    }

    /// 空字符串视同未填写。
    var string: String? {
        if case .text(let value) = self, !value.isEmpty { return value }
        return nil
    }

    var data: Data? {
        if case .blob(let value) = self { return value }
        return nil
    }
}

/// 只读访问其他程序正在使用的 SQLite 数据库。
///
/// 连接只在读取期间存在：WAL 模式下连接即使空闲也占有共享锁，长期不关闭会使对方退出时无法收回日志。
/// 共享内存文件同样以只读方式打开，因此不改动任何文件，也不会触发检查点。
final class SQLiteReader {
    private var db: OpaquePointer?

    /// 数据库不存在、正在创建或暂时无法读取时返回 nil，由调用方沿用上次结果。
    init?(_ path: String) {
        guard FileStamp(path) != nil else { return nil }
        // 正常关闭后的 WAL 数据库没有共享内存文件，只读方式无法打开，SQLite 还会在对方的文件夹里留下一个空的日志文件。
        // 此时若日志中没有尚未并入的内容，数据库文件本身就是完整的。
        let closed = Self.usesWAL(path) && FileStamp(path + "-shm") == nil
        if !closed, open(path, "mode=ro&readonly_shm=1") { return }
        if let wal = FileStamp(path + "-wal"), wal.size > 0 { return nil }
        guard open(path, "mode=ro&immutable=1") else { return nil }
    }

    deinit { sqlite3_close_v2(db) }

    /// 文件头的第 18 字节为读取格式版本，2 表示 WAL。
    private static func usesWAL(_ path: String) -> Bool {
        guard let file = FileHandle(forReadingAtPath: path) else { return false }
        defer { try? file.close() }
        guard let header = try? file.read(upToCount: 19), header.count == 19 else { return false }
        return header.starts(with: Data("SQLite format 3\0".utf8)) && header[18] == 2
    }

    private func open(_ path: String, _ options: String) -> Bool {
        var allowed = CharacterSet.urlPathAllowed
        allowed.remove(charactersIn: "?#%;")
        guard let escaped = path.addingPercentEncoding(withAllowedCharacters: allowed) else { return false }
        let flags = SQLITE_OPEN_READONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NOMUTEX
        if sqlite3_open_v2("file:\(escaped)?\(options)", &db, flags, nil) == SQLITE_OK {
            sqlite3_busy_timeout(db, 20)
            if sqlite3_exec(db, "SELECT 1 FROM sqlite_master LIMIT 1", nil, nil, nil) == SQLITE_OK { return true }
        }
        sqlite3_close_v2(db)
        db = nil
        return false
    }

    /// 在同一时刻的内容上执行多条查询；中途失败时返回 nil。
    func snapshot<T>(_ body: () -> T?) -> T? {
        guard sqlite3_exec(db, "BEGIN", nil, nil, nil) == SQLITE_OK else { return nil }
        defer { sqlite3_exec(db, "COMMIT", nil, nil, nil) }
        return body()
    }

    /// 查询结果；表或列不存在、数据库正忙时返回 nil。
    func rows(_ sql: String, _ values: [SQLiteValue] = []) -> [[SQLiteValue]]? {
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(db, sql, -1, &statement, nil) == SQLITE_OK else { return nil }
        defer { sqlite3_finalize(statement) }
        // 通知 SQLite 自行复制内容。
        let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)
        for (index, value) in values.enumerated() {
            let at = Int32(index + 1)
            switch value {
            case .null: sqlite3_bind_null(statement, at)
            case .integer(let value): sqlite3_bind_int64(statement, at, value)
            case .real(let value): sqlite3_bind_double(statement, at, value)
            case .text(let value): sqlite3_bind_text(statement, at, value, -1, transient)
            case .blob(let value):
                _ = value.withUnsafeBytes { sqlite3_bind_blob(statement, at, $0.baseAddress, Int32($0.count), transient) }
            }
        }
        var rows: [[SQLiteValue]] = []
        while true {
            switch sqlite3_step(statement) {
            case SQLITE_ROW: rows.append((0..<sqlite3_column_count(statement)).map { Self.value(statement, $0) })
            case SQLITE_DONE: return rows
            default: return nil
            }
        }
    }

    private static func value(_ statement: OpaquePointer?, _ column: Int32) -> SQLiteValue {
        switch sqlite3_column_type(statement, column) {
        case SQLITE_INTEGER: return .integer(sqlite3_column_int64(statement, column))
        case SQLITE_FLOAT: return .real(sqlite3_column_double(statement, column))
        case SQLITE_TEXT: return .text(sqlite3_column_text(statement, column).map { String(cString: $0) } ?? "")
        case SQLITE_BLOB:
            let count = Int(sqlite3_column_bytes(statement, column))
            guard count > 0, let bytes = sqlite3_column_blob(statement, column) else { return .blob(Data()) }
            return .blob(Data(bytes: bytes, count: count))
        default: return .null
        }
    }

    func columns(of table: String) -> Set<String> {
        Set((rows("SELECT name FROM pragma_table_info(?)", [.text(table)]) ?? []).compactMap { $0[0].string })
    }

    /// 分段读取一个二进制字段。单个字段可达上百 MB，不能整体载入。
    func blob<T>(_ table: String, _ column: String, row: Int, _ body: (_ size: Int, _ read: (Range<Int>) -> Data?) -> T?) -> T? {
        var handle: OpaquePointer?
        guard sqlite3_blob_open(db, "main", table, column, Int64(row), 0, &handle) == SQLITE_OK else {
            sqlite3_blob_close(handle)
            return nil
        }
        defer { sqlite3_blob_close(handle) }
        let size = Int(sqlite3_blob_bytes(handle))
        return body(size) { range in
            guard range.lowerBound >= 0, range.upperBound <= size, !range.isEmpty else { return nil }
            var data = Data(count: range.count)
            let status = data.withUnsafeMutableBytes { sqlite3_blob_read(handle, $0.baseAddress, Int32($0.count), Int32(range.lowerBound)) }
            return status == SQLITE_OK ? data : nil
        }
    }
}

/// 数据库文件与其日志的状态；二者都未变化时无需重新读取。
struct SQLiteStamp: Equatable {
    var main: FileStamp
    var log: FileStamp?

    init?(_ path: String) {
        guard let main = FileStamp(path) else { return nil }
        self.main = main
        log = FileStamp(path + "-wal")
    }

    var modified: Date { max(main.modified, log?.modified ?? .distantPast) }
}
