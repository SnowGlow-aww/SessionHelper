import SwiftUI

/// 由命令行请求正在运行的应用添加手机。请求经系统的分布式通知传递，其中没有机密；应答写入数据文件夹，仅本用户可读，取走即删。
struct PhoneRequest: Codable {
    var problem: String?
    var address = ""
    var pairing = ""
    var download = ""
    var fingerprint = ""
    /// 证书在手机上显示的名称
    var name = ""
    var certificate = Data()
    var expires = Date()

    private static let name = Notification.Name("com.amia.sessionhelper.add-phone")
    private static func path(_ id: UUID) -> String { UsageStore.folder + "/phone-request-\(id.uuidString).json" }

    @MainActor
    static func listen(settings: SettingsStore, phone: PhoneAccess) {
        DistributedNotificationCenter.default().addObserver(forName: name, object: nil, queue: .main) { note in
            guard let id = (note.userInfo?["id"] as? String).flatMap(UUID.init), let minutes = (note.userInfo?["minutes"] as? String).flatMap(Int.init) else { return }
            Task { @MainActor in
                if !settings.value.phone.enabled { settings.value.phone.enabled = true }
                phone.apply()
                for _ in 0..<60 where phone.status == .starting { try? await Task.sleep(for: .milliseconds(100)) }
                var answer = PhoneRequest()
                if phone.status == .running, let certificate = phone.certificate {
                    phone.beginUnattended(minutes: min(max(minutes, 1), 1440))
                    for _ in 0..<30 where phone.offering == .starting { try? await Task.sleep(for: .milliseconds(100)) }
                    answer.address = phone.address
                    answer.pairing = phone.pairingAddress ?? ""
                    answer.download = phone.offering == .running ? phone.certificateAddress : ""
                    answer.fingerprint = certificate.fingerprint
                    answer.name = certificate.name
                    answer.certificate = certificate.root
                    answer.expires = phone.pairing?.expires ?? Date()
                } else if case .failed(let reason) = phone.status { answer.problem = reason } else { answer.problem = L("未能启动") }
                guard let data = try? JSONEncoder().encode(answer) else { return }
                let final = path(id), partial = final + ".partial"
                FileManager.default.createFile(atPath: partial, contents: data, attributes: [.posixPermissions: 0o600])
                _ = Darwin.rename(partial, final)
                // 无人取走时也不久留
                try? await Task.sleep(for: .seconds(30))
                try? FileManager.default.removeItem(atPath: final)
            }
        }
    }

    static func send(minutes: Int) -> PhoneRequest? {
        let id = UUID(), file = path(id)
        DistributedNotificationCenter.default().postNotificationName(name, object: nil, userInfo: ["id": id.uuidString, "minutes": String(minutes)], deliverImmediately: true)
        for _ in 0..<150 {
            if let data = FileManager.default.contents(atPath: file) {
                try? FileManager.default.removeItem(atPath: file)
                return try? JSONDecoder().decode(PhoneRequest.self, from: data)
            }
            RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        }
        return nil
    }
}

/// 添加手机的图：两个二维码与步骤，用于不在 Mac 前的情形。始终为浅色。
struct PhoneCard: View {
    var answer: PhoneRequest

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            VStack(alignment: .leading, spacing: 4) {
                Text(L("添加手机")).font(.system(size: 26, weight: .semibold))
                Text(L("手机须与 Mac 连接同一局域网。\(answer.expires.formatted(Date.FormatStyle(date: .abbreviated, time: .shortened, locale: Language.current.locale))) 前有效，第二个二维码只能使用一次。")).foregroundStyle(.secondary)
            }
            HStack(alignment: .top, spacing: 18) {
                step("1", L("信任证书"), answer.download, [L("用相机扫码，下载证书（已收到证书文件的，直接打开即可）。"), L("设置 › 通用 › VPN 与设备管理：打开描述文件，在“更多详细信息”中核对指纹，与下方一致再安装。"), L("设置 › 通用 › 关于本机 › 证书信任设置：打开“\(answer.name)”。")])
                step("2", L("登记通行密钥"), answer.pairing, [L("完成第一步后，用相机扫码。"), L("点“创建通行密钥”，用面容或指纹确认。"), L("以后打开 \(answer.address) 登录即可。")])
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(L("证书的 SHA-256 指纹")).font(.system(size: 13, weight: .medium))
                Text(answer.fingerprint).font(.system(size: 13, design: .monospaced)).foregroundStyle(.secondary)
            }
        }
        .font(.system(size: 14))
        .foregroundStyle(Color(white: 0.1))
        .padding(28)
        .frame(width: 760, alignment: .leading)
        .background(Color(red: 0.93, green: 0.94, blue: 0.957))
        .environment(\.colorScheme, .light)
    }

    private func step(_ number: String, _ title: String, _ code: String, _ lines: [String]) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("\(number)  \(title)").font(.system(size: 18, weight: .semibold))
            if !code.isEmpty { QRCode(text: code, size: 240) }
            ForEach(Array(lines.enumerated()), id: \.offset) { Text("\($0.offset + 1). \($0.element)").fixedSize(horizontal: false, vertical: true) }
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(.white, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
    }
}
