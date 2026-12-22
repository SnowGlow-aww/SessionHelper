import Foundation

/// 读取数据库二进制字段中的 protobuf 内容，只取指定编号的字段，不需要完整的消息定义。
/// 遇到无法识别的内容即停止，此前读到的字段仍然有效。
struct Protobuf {
    private enum Value {
        case integer(UInt64)
        case bytes(Data)
    }

    private let data: Data

    init(_ data: Data) { self.data = data }

    /// 以下各方法的参数为逐级进入的字段编号。
    func message(_ path: Int...) -> Protobuf? { descend(path[...]) }

    func integer(_ path: Int...) -> Int? {
        guard let field = path.last, case .integer(let value)? = descend(path.dropLast())?.last(field) else { return nil }
        return Int(truncatingIfNeeded: value)
    }

    func string(_ path: Int...) -> String? {
        guard let field = path.last, case .bytes(let value)? = descend(path.dropLast())?.last(field),
              let text = String(data: value, encoding: .utf8), !text.isEmpty else { return nil }
        return text
    }

    /// google.protobuf.Timestamp
    func date(_ path: Int...) -> Date? {
        guard let time = descend(path[...]), let seconds = time.integer(1), seconds > 0 else { return nil }
        return Date(timeIntervalSince1970: Double(seconds) + Double(time.integer(2) ?? 0) / 1e9)
    }

    func count(_ field: Int) -> Int {
        var count = 0
        walk { number, _ in if number == field { count += 1 } }
        return count
    }

    private func descend(_ path: ArraySlice<Int>) -> Protobuf? {
        var current = self
        for field in path {
            guard case .bytes(let inner)? = current.last(field) else { return nil }
            current = Protobuf(inner)
        }
        return current
    }

    /// 同一字段重复出现时，以最后一次为准。
    private func last(_ field: Int) -> Value? {
        var found: Value?
        walk { number, value in if number == field { found = value } }
        return found
    }

    private func walk(_ visit: (Int, Value) -> Void) {
        var at = data.startIndex
        while at < data.endIndex, let key = Self.varint(data, &at), key >> 3 > 0 {
            let number = Int(key >> 3)
            switch key & 7 {
            case 0:
                guard let value = Self.varint(data, &at) else { return }
                visit(number, .integer(value))
            case 1, 5:
                let size = key & 7 == 1 ? 8 : 4
                guard data.endIndex - at >= size else { return }
                at += size
            case 2:
                guard let size = Self.varint(data, &at), size <= UInt64(data.endIndex - at) else { return }
                visit(number, .bytes(data[at..<(at + Int(size))]))
                at += Int(size)
            default: return
            }
        }
    }

    static func varint(_ data: Data, _ at: inout Data.Index) -> UInt64? {
        var value: UInt64 = 0
        var shift: UInt64 = 0
        while at < data.endIndex, shift < 64 {
            let byte = data[at]
            at += 1
            value |= UInt64(byte & 0x7F) << shift
            if byte < 0x80 { return value }
            shift += 7
        }
        return nil
    }
}
