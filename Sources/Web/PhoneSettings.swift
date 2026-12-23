import CoreImage.CIFilterBuiltins
import SwiftUI

/// 手机访问的设置：开关、已添加的手机与选项。
struct PhoneSettings: View {
    @ObservedObject var settings: SettingsStore
    @ObservedObject var phone: PhoneAccess
    @State private var adding = false
    @State private var copied = false
    @Environment(\.tones) private var tones

    var body: some View {
        let options = $settings.value.phone, enabled = settings.value.phone.enabled
        ThemedForm {
            Section {
                Toggle(L("允许手机访问"), isOn: options.enabled)
                if enabled {
                    LabeledContent(L("地址")) {
                        HStack(spacing: 8) {
                            state
                            Text(phone.address).monospacedDigit().textSelection(.enabled).lineLimit(1).truncationMode(.middle)
                            Button(copied ? L("已复制") : L("复制")) {
                                NSPasteboard.general.clearContents()
                                NSPasteboard.general.setString(phone.address, forType: .string)
                                copied = true
                            }
                            .controlSize(.small)
                        }
                    }
                }
                if phone.damaged { Label(L("原有的记录已损坏，手机须重新添加并重新信任证书。原文件保留为 phone.json.damaged。"), systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting) }
                if let reason = phone.unsaved { Label(L("更改未能保存：\(reason)。移除的手机在重新启动后可能恢复访问。"), systemImage: "exclamationmark.triangle.fill").foregroundStyle(tones.waiting) }
            } footer: {
                note(L("连接同一局域网的手机可用浏览器查看会话、性能与用量，并修改设置。连接以 HTTPS 加密，用通行密钥登录。首次开启时，系统可能询问是否允许接受传入的网络连接，请选择“允许”。"))
            }
            if enabled {
                Section(L("手机")) {
                    ForEach(phone.devices) { DeviceRow(device: $0, phone: phone) }
                    HStack {
                        if phone.devices.isEmpty { Text(L("尚未添加手机")).foregroundStyle(.muted) }
                        Spacer()
                        Button(L("添加手机…")) { adding = true }.disabled(phone.status != .running)
                    }
                }
            }
            if enabled {
                Section(L("通知")) {
                    LabeledContent { Select(title: L("发送到手机"), selection: options.notify, width: 150, choices: AppSettings.PhoneNotify.allCases.map { Choice(value: $0, title: $0.title) }) } label: {
                        Text(L("发送到手机"))
                        Text(L("Mac 上的通知同时发到手机，不在同一局域网也能收到。离开指屏幕已锁定，或五分钟没有键盘与鼠标操作。"))
                    }
                    note(L("须先在手机的页面中允许通知；iPhone 须从主屏幕打开页面。内容加密后经 Apple 或 Google 的推送服务转交，对方无法读取。"))
                }
            }
            Section(L("选项")) {
                Toggle(isOn: options.canChange) {
                    Text(L("允许手机修改设置"))
                    Text(L("关闭后，手机只能查看。"))
                }
                NumberRow(title: L("端口"), note: L("添加手机时，下载证书的网页使用其后的一个端口。"), value: options.port, range: 1024...65534, unit: "")
                NumberRow(title: L("登录有效期"), note: L("登录后在此期间不需再次验证。"), value: options.loginDays, range: 1...365, unit: L("天"))
                LabeledContent { Button(L("退出所有手机的登录")) { phone.signOutAll() }.disabled(phone.devices.isEmpty) } label: {
                    Text(L("登录"))
                    Text(L("退出后不再发送通知，重新登录后恢复。"))
                }
            }
        }
        .sheet(isPresented: $adding, onDismiss: phone.endPairing) { AddPhoneView(phone: phone) }
        .task(id: copied) { if copied, (try? await Task.sleep(for: .seconds(2))) != nil { copied = false } }
    }

    @ViewBuilder private var state: some View {
        switch phone.status {
        case .running: Circle().fill(tones.running).frame(width: 8, height: 8).accessibilityLabel(L("已开启"))
        case .starting: ProgressView().controlSize(.mini)
        case .failed(let reason): Label(reason, systemImage: "exclamationmark.triangle.fill").font(Layout.font(11)).foregroundStyle(tones.waiting)
        case .off: EmptyView()
        }
    }

    private func note(_ text: String) -> some View { Text(text).font(Layout.font(11)).foregroundStyle(.muted).frame(maxWidth: .infinity, alignment: .leading) }
}

private struct DeviceRow: View {
    var device: PhoneAccess.Device
    var phone: PhoneAccess
    @State private var name = ""
    @FocusState private var focused: Bool
    @Environment(\.tones) private var tones

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: device.name.contains("iPad") ? "ipad" : device.name.contains("Mac") || device.name.contains("电脑") || device.name.contains("PC") /* 不译 */ ? "laptopcomputer" : "iphone").font(Layout.font(15)).foregroundStyle(.muted).frame(width: Layout.size(20))
            VStack(alignment: .leading, spacing: 1) {
                TextField(L("名称"), text: $name).textFieldStyle(.plain).font(Layout.font(12, .medium)).labelsHidden().focused($focused)
                    .onSubmit(commit).onChange(of: focused) { if !focused { commit() } }.accessibilityLabel(L("手机名称"))
                Text(device.host == phone.host ? used + " · " + (device.receives ? L("接收通知") : L("未开启通知")) : L("登记时本机名为 \(device.host)，改回后可继续使用，否则需重新添加"))
                    .font(Layout.font(11)).foregroundStyle(device.host == phone.host ? AnyShapeStyle(.muted) : AnyShapeStyle(tones.waiting))
            }
            Spacer()
            Button(L("移除")) { phone.remove(device) }.controlSize(.small).help(L("移除后，该手机须重新添加才能访问"))
        }
        .onAppear { name = device.name }
        .onDisappear(perform: commit)
        .onChange(of: device.name) { name = device.name }
    }

    private var used: String {
        guard let date = device.lastUsed else { return L("从未登录") }
        return L("上次登录：\(date.formatted(Date.FormatStyle(date: .abbreviated, time: .shortened, locale: Language.current.locale)))")
    }

    private func commit() {
        let text = name.trimmingCharacters(in: .whitespaces)
        if name.isEmpty || text.isEmpty { name = device.name } else if text != device.name { phone.rename(device, to: text) }
    }
}

/// 添加手机：先信任证书，再登记通行密钥。证书经网页下载时可能被途中调包，因此核对指纹之后才给出第二步的二维码。
struct AddPhoneView: View {
    @ObservedObject var phone: PhoneAccess
    @State private var system = System.iphone
    @Environment(\.dismiss) private var dismiss
    @Environment(\.tones) private var tones

    private enum System: Hashable { case iphone, android }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(L("添加手机")).font(Layout.font(15, .semibold))
                Spacer()
                Segments(label: L("手机系统"), items: [.init(value: System.iphone, title: "iPhone"), .init(value: System.android, title: "Android")], selection: $system)
            }
            .padding(.horizontal, 24).padding(.top, 20).padding(.bottom, 16)
            if let device = phone.justAdded {
                VStack(spacing: 10) {
                    Image(systemName: "checkmark.circle.fill").font(.system(size: 44)).foregroundStyle(tones.running)
                    Text(L("已添加 \(device.name)")).font(Layout.font(15, .semibold))
                    Text(L("今后在手机上打开 \(phone.address)，用通行密钥登录即可。")).foregroundStyle(.muted).textSelection(.enabled)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                HStack(alignment: .top, spacing: 14) {
                    step(1, L("信任证书"), L("每部手机只需一次")) { certificate }
                    step(2, L("登记通行密钥"), L("完成第一步后进行")) { passkey }
                }
                .padding(.horizontal, 24)
            }
            Spacer(minLength: 0)
            HStack {
                if phone.justAdded == nil { Text(L("手机须与本机连接同一局域网。")).font(Layout.font(11)).foregroundStyle(.muted) }
                Spacer()
                Button(phone.justAdded == nil ? L("关闭") : L("完成")) { dismiss() }.keyboardShortcut(.defaultAction).buttonStyle(PrimaryButtonStyle())
            }
            .padding(.horizontal, 24).padding(.vertical, 16)
        }
        .font(Layout.font(12))
        .frame(width: Layout.size(660), height: Layout.size(560))
        .background(tones.ground)
        .onAppear(perform: phone.prepareToAdd)
    }

    private func step(_ number: Int, _ title: String, _ note: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 9) {
                Text("\(number)").font(.system(size: Layout.points(12), weight: .semibold, design: .rounded)).frame(width: 24, height: 24).background(Circle().fill(tones.selection))
                VStack(alignment: .leading, spacing: 0) {
                    Text(title).font(Layout.font(13, .semibold))
                    Text(note).font(Layout.font(11)).foregroundStyle(.muted)
                }
            }
            content()
        }
        .padding(16)
        .frame(maxWidth: .infinity, minHeight: Layout.size(436), alignment: .topLeading)
        .card(tones)
    }

    private var downloads: Bool { phone.offering == .running }

    private var certificate: some View {
        VStack(alignment: .leading, spacing: 10) {
            if downloads {
                QRCode(text: phone.certificateAddress, size: 132)
            } else {
                HStack(spacing: 8) {
                    if system == .iphone { Button(L("隔空投送…"), action: airdrop) }
                    Button(L("扫码下载")) { phone.offerCertificate() }.disabled(phone.offering == .starting)
                }
                if case .failed(let reason) = phone.offering { Label(reason, systemImage: "exclamationmark.triangle.fill").font(Layout.font(11)).foregroundStyle(tones.waiting) }
            }
            VStack(alignment: .leading, spacing: 5) {
                ForEach(Array(steps.enumerated()), id: \.offset) { Text("\($0.offset + 1). \($0.element)") }
            }
            .font(Layout.font(11)).fixedSize(horizontal: false, vertical: true)
            if downloads, let certificate = phone.certificate {
                VStack(alignment: .leading, spacing: 3) {
                    Text(L("SHA-256 指纹")).font(Layout.font(11, .medium))
                    Text(certificate.fingerprint).font(.system(size: Layout.points(10), design: .monospaced)).foregroundStyle(.muted).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                }
                .padding(10).frame(maxWidth: .infinity, alignment: .leading).background(tones.inner.fill(tones.fill))
            }
        }
    }

    private var steps: [String] {
        let name = phone.certificate?.name ?? ""
        switch system {
        case .iphone where downloads:
            return [L("用手机相机扫码，下载证书。"), L("前往“设置 › 通用 › VPN 与设备管理”，打开该描述文件，在“更多详细信息”中查看证书。"), L("核对手机上显示的 SHA-256 指纹与下方一致，再安装；不一致时请勿信任，立即删除。"),
                    L("前往“设置 › 通用 › 关于本机 › 证书信任设置”，打开“\(name)”的开关。")]
        case .iphone:
            return [L("在手机上接收证书，提示“已下载描述文件”。"), L("前往“设置 › 通用 › VPN 与设备管理”，打开该描述文件并安装。"), L("前往“设置 › 通用 › 关于本机 › 证书信任设置”，打开“\(name)”的开关。")]
        case .android:
            return [downloads ? L("用手机相机扫码，下载证书。") : L("点按“扫码下载”，用手机扫码取得证书。"), L("在“设置”中搜索“CA 证书”，选择安装，并选取下载的文件。"),
                    L("在“设置”中搜索“用户凭据”，打开“\(name)”，核对手机上显示的 SHA-256 指纹与下方一致；不一致时请勿信任，立即删除。")]
        }
    }

    private var passkey: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let address = phone.pairingAddress, let pairing = phone.pairing {
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    let left = Int(pairing.expires.timeIntervalSince(context.date))
                    if left > 0 {
                        VStack(alignment: .leading, spacing: 10) {
                            QRCode(text: address)
                            Text(L("用手机相机扫码，按提示创建通行密钥，以后凭面容或指纹登录。")).foregroundStyle(.muted).fixedSize(horizontal: false, vertical: true)
                            Text(L("二维码只能使用一次，\(String(format: "%d:%02d", left / 60, left % 60)) 后失效")).font(Layout.font(11)).monospacedDigit().foregroundStyle(.muted)
                        }
                    } else {
                        Text(L("二维码已失效。")).foregroundStyle(.muted)
                        Button(L("重新生成")) { phone.beginPairing() }
                    }
                }
            } else {
                Text(downloads ? L("请确认手机上显示的指纹与左侧一致，并已信任证书。") : L("请确认已在手机上信任证书。")).foregroundStyle(.muted).fixedSize(horizontal: false, vertical: true)
                Button(downloads ? L("指纹一致，下一步") : L("已信任，下一步")) { phone.beginPairing() }
            }
        }
    }

    private func airdrop() {
        guard let certificate = phone.certificate else { return }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("Sessions Helper.cer")
        guard (try? certificate.root.write(to: file)) != nil, let service = NSSharingService(named: .sendViaAirDrop), service.canPerform(withItems: [file]) else { return phone.offerCertificate() }
        phone.stopOffering()
        service.perform(withItems: [file])
    }
}

/// 二维码：始终为白底深色，深色外观下手机也能识别。
struct QRCode: View {
    var text: String
    var size: CGFloat = 168

    var body: some View {
        Group {
            if let image = Self.image(text) { Image(decorative: image, scale: 1).resizable().interpolation(.none).frame(width: size, height: size) }
        }
        .padding(12)
        .background(.white, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .frame(maxWidth: .infinity)
        .accessibilityLabel(L("二维码"))
    }

    private static func image(_ text: String) -> CGImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        return filter.outputImage.flatMap { CIContext().createCGImage($0, from: $0.extent) }
    }
}
