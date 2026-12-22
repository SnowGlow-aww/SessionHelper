import CryptoKit
import Foundation

extension Data {
    var base64URL: String { base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "") }
    init?(base64URL text: String) {
        var value = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        value += String(repeating: "=", count: (4 - value.count % 4) % 4)
        self.init(base64Encoded: value)
    }
}

/// 通行密钥（WebAuthn）的注册与登录核验。只接受 ES256，手机与各家密码管理器均支持；不要求也不检查设备的出厂证明。
enum Passkeys {
    struct Credential: Codable, Equatable {
        var id: Data
        /// 公钥：未压缩的 P-256 坐标（x 与 y 相连，各 32 字节）
        var key: Data
        var counter: UInt32
        /// 已由系统同步到其他设备
        var synced: Bool
    }

    enum Problem: LocalizedError, Equatable {
        case malformed, challenge, origin, relyingParty, notVerified, unsupportedKey, signature, counter
        var errorDescription: String? {
            switch self {
            case .malformed: return L("通行密钥的数据无效")
            case .challenge: return L("本次请求已过期，请重试")
            case .origin: return L("网址与本机不符")
            case .relyingParty: return L("通行密钥不属于本机")
            case .notVerified: return L("未通过面容、指纹或密码验证")
            case .unsupportedKey: return L("不支持此通行密钥的类型")
            case .signature: return L("通行密钥的签名无效")
            case .counter: return L("通行密钥可能已被复制，已拒绝登录")
            }
        }
    }

    /// 注册：核对来源与口令后，取出公钥。
    static func register(clientData: Data, attestation: Data, challenge: Data, origin: String, host: String) throws -> Credential {
        try check(clientData, type: "webauthn.create", challenge: challenge, origin: origin)
        var reader = CBOR(attestation)
        guard case .map(let object)? = try? reader.read(), case .bytes(let raw)? = object[.text("authData")] else { throw Problem.malformed }
        let data = try Authenticator(raw, host: host)
        guard let attested = data.attested else { throw Problem.malformed }
        return attested
    }

    /// 登录：返回更新后的计数。
    static func verify(_ credential: Credential, clientData: Data, authenticatorData: Data, signature: Data, challenge: Data, origin: String, host: String) throws -> UInt32 {
        try check(clientData, type: "webauthn.get", challenge: challenge, origin: origin)
        let data = try Authenticator(authenticatorData, host: host)
        guard let key = try? P256.Signing.PublicKey(rawRepresentation: credential.key), let signature = try? P256.Signing.ECDSASignature(derRepresentation: signature),
              key.isValidSignature(signature, for: authenticatorData + Data(SHA256.hash(data: clientData))) else { throw Problem.signature }
        // 同步的通行密钥计数恒为零；否则每次使用必须增加
        guard data.counter == 0 && credential.counter == 0 || data.counter > credential.counter else { throw Problem.counter }
        return data.counter
    }

    private static func check(_ clientData: Data, type: String, challenge: Data, origin: String) throws {
        guard let object = try? JSONSerialization.jsonObject(with: clientData) as? [String: Any], object["type"] as? String == type else { throw Problem.malformed }
        guard let given = (object["challenge"] as? String).flatMap(Data.init(base64URL:)), given == challenge else { throw Problem.challenge }
        guard object["origin"] as? String == origin, object["crossOrigin"] as? Bool != true else { throw Problem.origin }
    }

    /// 验证器数据：所属主机、标志、计数，注册时另含公钥
    private struct Authenticator {
        var counter: UInt32
        var attested: Credential?

        init(_ raw: Data, host: String) throws {
            let bytes = [UInt8](raw)
            guard bytes.count >= 37 else { throw Problem.malformed }
            guard Data(bytes[0..<32]) == Data(SHA256.hash(data: Data(host.utf8))) else { throw Problem.relyingParty }
            let flags = bytes[32]
            // 须有人在场（0x01）并已验证身份（0x04）
            guard flags & 0x05 == 0x05 else { throw Problem.notVerified }
            counter = bytes[33..<37].reduce(0) { $0 << 8 | UInt32($1) }
            guard flags & 0x40 != 0 else { return }
            guard bytes.count >= 55 else { throw Problem.malformed }
            let length = Int(bytes[53]) << 8 | Int(bytes[54])
            guard length > 0, length <= 1023, bytes.count > 55 + length else { throw Problem.malformed }
            var reader = CBOR(Data(bytes[(55 + length)...]))
            guard case .map(let key)? = try? reader.read() else { throw Problem.malformed }
            guard key[.integer(1)] == .integer(2), key[.integer(3)] == .integer(-7), key[.integer(-1)] == .integer(1),
                  case .bytes(let x)? = key[.integer(-2)], case .bytes(let y)? = key[.integer(-3)], x.count == 32, y.count == 32,
                  (try? P256.Signing.PublicKey(rawRepresentation: x + y)) != nil else { throw Problem.unsupportedKey }
            attested = Credential(id: Data(bytes[55..<(55 + length)]), key: x + y, counter: counter, synced: flags & 0x10 != 0)
        }
    }
}

/// CBOR 的读取，仅含通行密钥用到的类型。数据来自网络，长度与嵌套深度都须核对。
struct CBOR {
    indirect enum Value: Hashable {
        case integer(Int), bytes(Data), text(String), array([Value]), map([Value: Value]), simple(UInt8)
    }
    struct Malformed: Error {}

    private let bytes: [UInt8]
    private var at = 0
    init(_ data: Data) { bytes = [UInt8](data) }

    mutating func read(depth: Int = 0) throws -> Value {
        guard depth < 8, at < bytes.count else { throw Malformed() }
        let head = bytes[at], major = head >> 5
        at += 1
        let argument = try length(head & 0x1f)
        switch major {
        case 0: return .integer(argument)
        case 1: return .integer(-1 - argument)
        case 2: return .bytes(Data(try take(argument)))
        case 3:
            guard let text = String(bytes: try take(argument), encoding: .utf8) else { throw Malformed() }
            return .text(text)
        case 4:
            guard argument <= bytes.count - at else { throw Malformed() }
            return .array(try (0..<argument).map { _ in try read(depth: depth + 1) })
        case 5:
            guard argument <= bytes.count - at else { throw Malformed() }
            var map: [Value: Value] = [:]
            for _ in 0..<argument {
                let key = try read(depth: depth + 1)
                guard map.updateValue(try read(depth: depth + 1), forKey: key) == nil else { throw Malformed() }
            }
            return .map(map)
        case 7: return .simple(head & 0x1f)
        default: throw Malformed()
        }
    }

    private mutating func length(_ info: UInt8) throws -> Int {
        guard info >= 24 else { return Int(info) }
        guard info <= 27 else { throw Malformed() }
        let value = try take(1 << (info - 24)).reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
        guard value <= UInt64(Int32.max) else { throw Malformed() }
        return Int(value)
    }

    private mutating func take(_ count: Int) throws -> ArraySlice<UInt8> {
        guard count >= 0, count <= bytes.count - at else { throw Malformed() }
        defer { at += count }
        return bytes[at..<(at + count)]
    }
}
