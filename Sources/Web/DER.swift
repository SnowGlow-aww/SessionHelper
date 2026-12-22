import CommonCrypto
import CryptoKit
import Foundation

/// 证书与密钥所用的 DER 编码，仅含生成证书所需的部分。
enum DER {
    static func node(_ tag: UInt8, _ content: Data) -> Data {
        var out = Data([tag])
        if content.count < 128 { out.append(UInt8(content.count)) } else {
            let bytes = withUnsafeBytes(of: UInt32(content.count).bigEndian) { Array($0.drop { $0 == 0 }) }
            out.append(0x80 | UInt8(bytes.count)); out.append(contentsOf: bytes)
        }
        return out + content
    }
    static func sequence(_ parts: Data...) -> Data { node(0x30, parts.reduce(Data(), +)) }
    static func set(_ parts: Data...) -> Data { node(0x31, parts.reduce(Data(), +)) }
    static func octets(_ data: Data) -> Data { node(0x04, data) }
    static func bits(_ data: Data, unused: UInt8 = 0) -> Data { node(0x03, Data([unused]) + data) }
    static func text(_ value: String) -> Data { node(0x0c, Data(value.utf8)) }
    /// 上下文标记：constructed 为内含其他结构，否则为直接的内容
    static func tagged(_ number: UInt8, _ content: Data, constructed: Bool = true) -> Data { node((constructed ? 0xa0 : 0x80) | number, content) }
    static let null = Data([0x05, 0x00])
    static let yes = Data([0x01, 0x01, 0xff])

    static func integer(_ value: Int) -> Data { integer(withUnsafeBytes(of: Int64(value).bigEndian) { Data($0) }) }
    /// 无符号大整数
    static func integer(_ bytes: Data) -> Data {
        var trimmed = Data(bytes.drop { $0 == 0 })
        if trimmed.isEmpty { trimmed = Data([0]) }
        if trimmed[0] & 0x80 != 0 { trimmed.insert(0, at: 0) }
        return node(0x02, trimmed)
    }

    static func oid(_ text: String) -> Data {
        let parts = text.split(separator: ".").map { UInt64($0)! }
        var out = Data([UInt8(parts[0] * 40 + parts[1])])
        for part in parts.dropFirst(2) {
            var group = [UInt8(part & 0x7f)], rest = part >> 7
            while rest > 0 { group.insert(UInt8(rest & 0x7f) | 0x80, at: 0); rest >>= 7 }
            out.append(contentsOf: group)
        }
        return node(0x06, out)
    }

    /// 2050 年以前用 UTCTime，此后用 GeneralizedTime
    static func time(_ date: Date) -> Data {
        var calendar = Calendar(identifier: .gregorian); calendar.timeZone = TimeZone(identifier: "UTC")!
        let c = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date), year = c.year!
        let rest = String(format: "%02d%02d%02d%02d%02dZ", c.month!, c.day!, c.hour!, c.minute!, c.second!)
        return year < 2050 ? node(0x17, Data((String(format: "%02d", year % 100) + rest).utf8)) : node(0x18, Data((String(format: "%04d", year) + rest).utf8))
    }
}

/// 只供本机主机名使用的一套证书：一张根证书，与由它签发的服务器证书。
/// 根证书的私钥签发后即丢弃，且根证书限定只能用于该主机名；手机信任它，不会使其他网站的证书受到影响。
///
/// 苹果系统要求服务器证书的有效期不超过 825 天。为免到期后须在手机上重新信任，一次签发前后衔接的数张，共约十年。
struct LocalCertificate: Codable, Equatable {
    struct Leaf: Codable, Equatable {
        var data: Data
        var starts: Date
        var ends: Date
    }

    var host: String
    /// 早先签发的没有此项，当时应用名为 SessionHelper
    private var label: String?
    /// 证书在手机的信任设置中显示的名称
    var name: String { label ?? "SessionHelper \(host)" }
    var root: Data
    var leaves: [Leaf]
    /// 服务器证书的私钥（PKCS #8），各张共用
    var key: Data

    private static let day = 86400.0, count = 5, days = 800.0, overlap = 40.0

    init(host: String, now: Date = Date()) throws {
        let authority = P256.Signing.PrivateKey(), server = P256.Signing.PrivateKey()
        let start = now.addingTimeInterval(-Self.day), end = start.addingTimeInterval((Double(Self.count) * (Self.days - Self.overlap) + Self.overlap) * Self.day)
        let label = "Sessions Helper \(host)", issuer = Self.name(label), authorityID = Self.identifier(authority.publicKey), serverID = Self.identifier(server.publicKey)
        root = try Self.certificate(subject: issuer, issuer: issuer, key: authority.publicKey, signer: authority, from: start, to: end, extensions: [
            Self.item("2.5.29.19", critical: true, DER.sequence(DER.yes, DER.integer(0))),
            Self.item("2.5.29.15", critical: true, DER.bits(Data([0x06]), unused: 1)),
            Self.item("2.5.29.14", critical: false, DER.octets(authorityID)),
            // 只允许此主机名，不允许任何 IP 地址
            Self.item("2.5.29.30", critical: true, DER.sequence(
                DER.tagged(0, DER.sequence(DER.tagged(2, Data(host.utf8), constructed: false))),
                DER.tagged(1, DER.sequence(DER.tagged(7, Data(count: 8), constructed: false)) + DER.sequence(DER.tagged(7, Data(count: 32), constructed: false))))),
        ])
        leaves = try (0..<Self.count).map { index in
            let from = start.addingTimeInterval(Double(index) * (Self.days - Self.overlap) * Self.day), to = min(from.addingTimeInterval(Self.days * Self.day), end)
            return Leaf(data: try Self.certificate(subject: Self.name(host), issuer: issuer, key: server.publicKey, signer: authority, from: from, to: to, extensions: [
                Self.item("2.5.29.19", critical: true, DER.sequence()),
                Self.item("2.5.29.15", critical: true, DER.bits(Data([0x80]), unused: 7)),
                Self.item("2.5.29.37", critical: false, DER.sequence(DER.oid("1.3.6.1.5.5.7.3.1"))),
                Self.item("2.5.29.17", critical: false, DER.sequence(DER.tagged(2, Data(host.utf8), constructed: false))),
                Self.item("2.5.29.14", critical: false, DER.octets(serverID)),
                Self.item("2.5.29.35", critical: false, DER.sequence(DER.tagged(0, authorityID, constructed: false))),
            ]), starts: from, ends: to)
        }
        self.host = host
        self.label = label
        key = server.derRepresentation
    }

    /// 此时应使用的服务器证书：已生效的之中最新的一张。全部到期时为 nil
    func leaf(at date: Date = Date()) -> Leaf? { leaves.last { $0.starts.addingTimeInterval(Self.day) <= date || $0 == leaves[0] }.flatMap { $0.ends > date ? $0 : nil } }

    /// 根证书的 SHA-256 指纹，供在手机上核对
    var fingerprint: String { SHA256.hash(data: root).map { String(format: "%02X", $0) }.joined(separator: " ") }

    private static func name(_ common: String) -> Data { DER.sequence(DER.set(DER.sequence(DER.oid("2.5.4.3"), DER.text(common)))) }
    private static func identifier(_ key: P256.Signing.PublicKey) -> Data { Data(Insecure.SHA1.hash(data: key.x963Representation)) }
    private static func item(_ oid: String, critical: Bool, _ value: Data) -> Data { DER.sequence(DER.oid(oid), critical ? DER.yes : Data(), DER.octets(value)) }

    private static func certificate(subject: Data, issuer: Data, key: P256.Signing.PublicKey, signer: P256.Signing.PrivateKey, from: Date, to: Date, extensions: [Data]) throws -> Data {
        let algorithm = DER.sequence(DER.oid("1.2.840.10045.4.3.2"))
        var serial = Data(SymmetricKey(size: .init(bitCount: 128)).withUnsafeBytes { Data($0) }); serial[0] = serial[0] & 0x7f | 0x01
        let body = DER.sequence(DER.tagged(0, DER.integer(2)), DER.integer(serial), algorithm, issuer, DER.sequence(DER.time(from), DER.time(to)), subject,
                                key.derRepresentation, DER.tagged(3, DER.node(0x30, extensions.reduce(Data(), +))))
        return DER.sequence(body, algorithm, DER.bits(try signer.signature(for: body).derRepresentation))
    }

    // MARK: 供系统使用

    /// 系统的 TLS 只接受 SecIdentity，而它只能自 PKCS #12 导入。口令随机生成，只在内存中使用一次；不写入钥匙串。
    func identity(at date: Date = Date()) throws -> SecIdentity {
        guard let leaf = leaf(at: date) else { throw Failure(text: L("证书已到期")) }
        let password = UUID().uuidString
        var items: CFArray?
        let options = [kSecImportExportPassphrase: password, kSecImportToMemoryOnly: true] as [CFString: Any]
        let status = SecPKCS12Import(try PKCS12.pack(certificates: [leaf.data, root], key: key, password: password) as CFData, options as CFDictionary, &items)
        guard status == errSecSuccess, let first = (items as? [[CFString: Any]])?.first, let identity = first[kSecImportItemIdentity] else {
            throw Failure(text: L("证书无法载入（\(status)）"))
        }
        return identity as! SecIdentity
    }

    struct Failure: LocalizedError {
        var text: String
        var errorDescription: String? { text }
    }
}

/// 将证书与私钥打包为 PKCS #12（RFC 7292）。
enum PKCS12 {
    static func pack(certificates: [Data], key: Data, password: String) throws -> Data {
        let data = DER.oid("1.2.840.113549.1.7.1"), localID = Data(Insecure.SHA1.hash(data: certificates[0]))
        let marks = DER.set(DER.sequence(DER.oid("1.2.840.113549.1.9.21"), DER.set(DER.octets(localID))))
        func content(_ bags: Data) -> Data { DER.sequence(data, DER.tagged(0, DER.octets(DER.node(0x30, bags)))) }

        let certificateBags = certificates.enumerated().reduce(Data()) { bags, item in
            let value = DER.sequence(DER.oid("1.2.840.113549.1.9.22.1"), DER.tagged(0, DER.octets(item.element)))
            return bags + DER.sequence(DER.oid("1.2.840.113549.1.12.10.1.3"), DER.tagged(0, value), item.offset == 0 ? marks : Data())
        }
        let salt = random(8), rounds = 2048
        let secret = try encrypt(key, key: derive(password, salt, rounds, purpose: 1, count: 24), iv: derive(password, salt, rounds, purpose: 2, count: 8))
        let shrouded = DER.sequence(DER.sequence(DER.oid("1.2.840.113549.1.12.1.3"), DER.sequence(DER.octets(salt), DER.integer(rounds))), DER.octets(secret))
        let keyBag = DER.sequence(DER.oid("1.2.840.113549.1.12.10.1.2"), DER.tagged(0, shrouded), marks)

        let safe = DER.sequence(content(certificateBags), content(keyBag)), macSalt = random(8)
        let mac = HMAC<Insecure.SHA1>.authenticationCode(for: safe, using: SymmetricKey(data: derive(password, macSalt, rounds, purpose: 3, count: 20)))
        return DER.sequence(DER.integer(3), DER.sequence(data, DER.tagged(0, DER.octets(safe))),
                            DER.sequence(DER.sequence(DER.sequence(DER.oid("1.3.14.3.2.26"), DER.null), DER.octets(Data(mac))), DER.octets(macSalt), DER.integer(rounds)))
    }

    static func random(_ count: Int) -> Data { SymmetricKey(size: .init(bitCount: count * 8)).withUnsafeBytes { Data($0) } }

    /// RFC 7292 附录 B.2
    private static func derive(_ password: String, _ salt: Data, _ rounds: Int, purpose: UInt8, count: Int) -> Data {
        let block = 64
        let secret = Data(password.utf16.flatMap { [UInt8($0 >> 8), UInt8($0 & 0xff)] }) + Data([0, 0])
        func fill(_ source: Data) -> [UInt8] { let size = block * ((source.count + block - 1) / block); return (0..<size).map { source[source.startIndex + $0 % source.count] } }
        var input = fill(salt) + fill(secret), out = Data()
        while out.count < count {
            var hash = Data(Insecure.SHA1.hash(data: Data(repeating: purpose, count: block) + Data(input)))
            for _ in 1..<rounds { hash = Data(Insecure.SHA1.hash(data: hash)) }
            out += hash
            let add = (0..<block).map { hash[$0 % hash.count] }
            for start in stride(from: 0, to: input.count, by: block) {
                var carry = 1
                for index in stride(from: block - 1, through: 0, by: -1) {
                    carry += Int(input[start + index]) + Int(add[index])
                    input[start + index] = UInt8(carry & 0xff)
                    carry >>= 8
                }
            }
        }
        return out.prefix(count)
    }

    private static func encrypt(_ plain: Data, key: Data, iv: Data) throws -> Data {
        var out = Data(count: plain.count + kCCBlockSize3DES), written = 0
        let capacity = out.count
        let status = out.withUnsafeMutableBytes { o in plain.withUnsafeBytes { p in key.withUnsafeBytes { k in iv.withUnsafeBytes { v in
            CCCrypt(CCOperation(kCCEncrypt), CCAlgorithm(kCCAlgorithm3DES), CCOptions(kCCOptionPKCS7Padding), k.baseAddress, kCCKeySize3DES, v.baseAddress, p.baseAddress, plain.count, o.baseAddress, capacity, &written)
        } } } }
        guard status == kCCSuccess else { throw LocalCertificate.Failure(text: L("私钥无法打包（\(status)）")) }
        return out.prefix(written)
    }
}
