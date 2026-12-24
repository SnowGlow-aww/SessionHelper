import AppKit
import UserNotifications

/// 以系统通知提醒用户。点按通知时在对应应用中打开该会话。
@MainActor
final class Notifier: NSObject, ObservableObject, UNUserNotificationCenterDelegate {
    /// 系统设置中禁止了通知
    @Published private(set) var denied = false

    /// 用户已允许通知；尚未作答时为假
    var authorized = false
    /// 系统已告知是否允许通知。启动后得知之前暂缓提醒，否则 Mac 上没有自选的声音
    private var known = false
    private var allowsSound = false
    private let tracker = AlertTracker()
    /// 只有以应用形式运行时才能使用通知；从命令行直接运行时没有。
    private let center = Bundle.main.bundleIdentifier == nil ? nil : UNUserNotificationCenter.current()
    private var asked = false
    /// 用户在通知中选择了对进程的操作：操作、进程、会话名、进程名
    var onProcessAction: ((Intervention.Kind, [ProcessKey], String, String) -> Void)?
    /// 点按通知后打开主窗口的某一页
    var onOpenPage: ((MainPage) -> Void)?
    /// 同时发给手机。即使 Mac 上未允许通知，也照常调用
    var onSend: ((WebPush.Message) -> Void)?
    /// 此刻能否送达手机
    var reachesPhone: () -> Bool = { false }
    /// 用户是否已离开 Mac、在前台的应用，测试时替换
    var isAway: () -> Bool = { Presence.isAway }
    var front: () -> String = { NSWorkspace.shared.frontmostApplication?.bundleIdentifier?.lowercased() ?? "" }

    private let settings: SettingsStore

    init(settings: SettingsStore) {
        self.settings = settings
        super.init()
        center?.delegate = self
        known = center == nil
        registerActions()
    }

    /// 按钮的文字由系统保存，语言改变后须重新登记
    private var registered: Language?
    private func registerActions() {
        guard registered != Language.current else { return }
        registered = Language.current
        let resume = UNNotificationAction(identifier: "resume", title: L("继续运行")), terminate = UNNotificationAction(identifier: "terminate", title: L("结束进程"), options: .destructive)
        center?.setNotificationCategories([UNNotificationCategory(identifier: "paused", actions: [resume, terminate], intentIdentifiers: [])])
    }

    func receive(_ snapshot: Snapshot, now: Date = Date()) {
        registerActions()
        if !asked {
            asked = true
            requestPermission()
            // 用户迟迟不作答时，不影响发往手机
            refreshPermission()
        }
        let quiet = AppSettings.inQuietHours(settings.value.alerts, at: now)
        let update = tracker.update(snapshot, settings: settings.value, now: now) { [self] in
            (authorized || known && reachesPhone()) && !quiet && !isWatched($0.tool)
        }
        update.resolved.forEach { held[$0] = nil }
        // 当时人还在 Mac 前、只在 Mac 上提醒的，离开后仍未处理的，补发到手机
        if !quiet, !held.isEmpty, reachesPhone() {
            held.values.forEach { onSend?($0) }
            held = [:]
        }
        if !update.resolved.isEmpty { center?.removeDeliveredNotifications(withIdentifiers: update.resolved.map { "action-\($0)" }) }
        for alert in update.alerts where !isWatched(alert.session.tool) { post(alert) }
    }

    /// 已在 Mac 上提醒、尚未送往手机的“需要操作”，键为会话
    private var held: [String: WebPush.Message] = [:]

    /// 对应应用在前台时不提醒。用户已离开而通知能送达手机时除外：离开前打开的应用仍在前台
    private func isWatched(_ tool: Tool) -> Bool { settings.value.alerts.skipWhenFrontmost && isFrontmost(tool) && !(isAway() && reachesPhone()) }

    private func isFrontmost(_ tool: Tool) -> Bool {
        let front = self.front()
        switch tool {
        case .claude: return front.contains("claude")
        case .codex: return front.contains("codex") || front.contains("com.openai")
        case .antigravity: return front.contains("antigravity")
        // 有桌面版的；其余只在终端中运行，无从判断，照常提醒
        case .opencode, .dsh: return front.contains(tool == .dsh ? "deepseek" : "opencode")
        case .ftai: return front.contains("ftai")
        case .pi, .grokbuild: return false
        }
    }

    func requestPermission() {
        center?.requestAuthorization(options: [.alert, .sound]) { [weak self] granted, _ in
            Task { @MainActor in
                self?.denied = !granted
                self?.authorized = granted
                self?.refreshPermission()
            }
        }
    }

    /// 用户可能在系统设置中改过，打开设置窗口时重新核对。
    func refreshPermission() {
        center?.getNotificationSettings { [weak self] settings in
            let denied = settings.authorizationStatus == .denied, sound = settings.soundSetting == .enabled
            Task { @MainActor in
                self?.denied = denied
                self?.known = true
                self?.authorized = settings.authorizationStatus == .authorized || settings.authorizationStatus == .provisional
                self?.allowsSound = sound
            }
        }
    }

    static func openSystemSettings() {
        let id = Bundle.main.bundleIdentifier ?? ""
        if let url = URL(string: "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=\(id)") { NSWorkspace.shared.open(url) }
    }

    private func post(_ alert: SessionAlert) {
        let content = UNMutableNotificationContent()
        content.title = alert.session.name
        let identifier: String
        switch alert.kind {
        case .needsAction:
            content.body = L("\(alert.session.waitingReason)，请前往 \(alert.session.tool.name) 处理。")
            identifier = "action-\(alert.session.id)"
        case .finished(let duration):
            content.body = L("运行已结束，历时 \(Elapsed.text(from: Date(timeIntervalSinceNow: -duration), to: Date()))。")
            identifier = "finished-\(alert.session.id)"
        case .exited(let duration):
            content.body = L("会话已退出，运行历时 \(Elapsed.text(from: Date(timeIntervalSinceNow: -duration), to: Date()))。")
            identifier = "finished-\(alert.session.id)"
        case .workflowFinished(let name, let count):
            content.body = L("workflow “\(name)” 已结束，共 \(count) 个代理。")
            identifier = "workflow-\(alert.session.id)-\(name)"
        case .limited(let count):
            content.body = L("\(count) 个代理因请求出错停下，多为达到用量上限。")
            identifier = "limited-\(alert.session.id)"
        case .quiet(let agent):
            content.body = L("代理“\(agent)”已超过 \(settings.value.sessions.quietMinutes) 分钟没有新输出。")
            identifier = "quiet-\(alert.session.id)-\(agent)"
        }
        content.threadIdentifier = alert.session.id
        if let link = alert.session.link { content.userInfo = ["link": link.absoluteString] }
        let options = settings.value.alerts
        send(content, identifier, sound: alert.kind == .needsAction ? options.waitingSound : options.finishedSound)
    }

    func backupFailed(_ message: String) {
        let content = UNMutableNotificationContent()
        content.title = L("自动备份失败")
        content.body = message
        send(content, "backup", sound: settings.value.alerts.performanceSound)
    }

    /// 新版本可用或已更新。免打扰时段内不发，返回假，留待以后；用户刚刚要求的更新没有进行时照发，只是 Mac 上不出声。
    func post(_ notice: UpdateModel.Notice) -> Bool {
        let quiet = AppSettings.inQuietHours(settings.value.alerts, at: Date()), content = UNMutableNotificationContent(), name = "Sessions Helper "
        if case .stopped = notice {} else if quiet { return false }
        content.userInfo = ["page": MainPage.general.rawValue]
        switch notice {
        case .updated(let version):
            content.title = L("已更新到 \(version)")
            content.body = L("更新内容见“设置 › 通用”。")
        case .available(let version, let manual):
            content.title = L("\(name + version) 可用")
            content.body = manual ? L("点按前往下载页。") : L("可在“设置 › 通用”中更新。")
            if manual { content.userInfo = ["link": UpdateFeed.page.absoluteString] }
        case .stopped(let version, let reason):
            content.title = name + version
            content.body = L("未能更新：\(reason.text)")
        }
        send(content, "update", sound: quiet ? "" : settings.value.alerts.finishedSound, always: true)
        return true
    }

    /// 每次添加都告知，以便发现并非本人所为的；免打扰时段内也不例外，只是 Mac 上不出声
    func phoneAdded(_ name: String) {
        let content = UNMutableNotificationContent()
        content.title = L("已添加手机：\(name)")
        content.body = settings.value.phone.canChange ? L("它可以查看会话、性能与用量，并修改设置。如非本人操作，请在“设置 › 手机访问”中移除。") : L("它可以查看会话、性能与用量。如非本人操作，请在“设置 › 手机访问”中移除。")
        send(content, "phone", sound: AppSettings.inQuietHours(settings.value.alerts, at: Date()) ? "" : settings.value.alerts.performanceSound, always: true)
    }

    // MARK: 性能

    func post(_ notice: Watchdog.Notice) {
        let content = UNMutableNotificationContent()
        let memory = PerformanceFormat.memory
        let identifier: String
        switch notice.finding {
        case .leak(let from, let to, let span, let exhausted):
            content.title = L("疑似内存泄漏")
            let name = notice.process ?? L("进程"), minutes = Int((span / 60).rounded())
            if let exhausted, exhausted < 3600 {
                content.body = L("\(name) 的内存在 \(minutes) 分钟内由 \(memory(from)) 增至 \(memory(to))，仍在增长，约 \(max(1, Int(exhausted / 60))) 分钟后用尽可用内存。")
            } else {
                content.body = L("\(name) 的内存在 \(minutes) 分钟内由 \(memory(from)) 增至 \(memory(to))，仍在增长。")
            }
            identifier = "leak-\(notice.root ?? 0)-\(notice.process ?? "")"
        case .leftovers(let count, let used):
            content.title = L("残留进程占用内存")
            content.body = L("\(notice.process ?? L("进程")) 共 \(count) 个进程已闲置 \(settings.value.watch.leftoverMinutes) 分钟以上，占用 \(memory(used))。")
            identifier = "leftover-\(notice.root ?? 0)-\(notice.process ?? "")"
        case .limit(let total, let limit):
            content.title = L("会话内存超过上限")
            content.body = L("全部会话共占用 \(memory(total))，上限为 \(memory(limit))。")
            identifier = "limit"
        case .sessionLimit(let used, let limit):
            content.title = L("会话内存超过上限")
            content.body = L("该会话共占用 \(memory(used))，上限为 \(memory(limit))。")
            identifier = "session-limit-\(notice.root ?? 0)"
        case .shortage(let free, let swap):
            content.title = L("系统内存不足")
            content.body = L("内存压力持续偏高，目前为 \(min(max(100 - free, 0), 100))%，已使用交换空间 \(memory(swap))。")
            identifier = "shortage"
        case .spinning(let percent, let span):
            content.title = L("进程疑似空转")
            content.body = L("启动 \(notice.process ?? L("进程")) 的命令已经结束，但它仍占用处理器 \(Int(percent))%，且 \(Int(span / 60)) 分钟内没有写入文件，可能已陷入循环。")
            identifier = "spinning-\(notice.root ?? 0)-\(notice.process ?? "")"
        case .gpu(let percent, let span):
            content.title = L("图形处理器持续占满")
            content.body = L("会话占用图形处理器 \(Int(percent))%，已持续 \(Int(span / 60)) 分钟。")
            identifier = "gpu"
        case .elsewhere:
            content.title = L("系统内存仍然不足")
            content.body = L("已处理占用最多的进程，内存仍然告急。其余会话进程没有增长，暂不处理；请检查会话以外的程序，或结束已暂停的进程。")
            identifier = "elsewhere"
        }
        if let session = notice.session { content.subtitle = session }
        var urgent = false
        switch notice.finding {
        case .shortage, .elsewhere: urgent = true
        default: break
        }
        send(content, identifier, sound: settings.value.alerts.performanceSound, urgent: urgent)
    }

    func post(_ item: Intervention) {
        let content = UNMutableNotificationContent()
        content.title = PerformanceFormat.title(item)
        content.body = L("\(item.reason)。涉及内存 \(PerformanceFormat.memory(item.memory))。")
        if item.kind == .pause { content.categoryIdentifier = "paused" }
        content.userInfo = ["pids": item.pids.map(Int.init), "starts": item.starts.map { NSNumber(value: $0) }, "session": item.session, "process": item.process]
        send(content, "intervention-\(item.id)", sound: settings.value.alerts.performanceSound, urgent: true)
    }

    /// 暂停没有生效。
    func slipped(_ item: PauseList.Item) {
        let content = UNMutableNotificationContent()
        content.title = L("未能暂停 \(item.process) · \(item.session)")
        content.body = L("该进程暂停后随即又继续运行，之后不再尝试暂停。\(item.reason)。")
        send(content, "paused-\(item.id)", sound: settings.value.alerts.performanceSound)
    }

    /// 提醒用户有进程仍处于暂停状态。
    func remind(_ item: PauseList.Item, _ text: String) {
        let content = UNMutableNotificationContent()
        content.title = L("\(item.process) 已暂停 · \(item.session)")
        content.body = text
        content.categoryIdentifier = "paused"
        content.userInfo = ["pids": item.keys.map { Int($0.pid) }, "starts": item.keys.map { NSNumber(value: $0.started) }, "session": item.session, "process": item.process]
        send(content, "paused-\(item.id)", sound: settings.value.alerts.performanceSound)
    }

    private func send(_ content: UNMutableNotificationContent, _ identifier: String, sound: String, urgent: Bool = false, always: Bool = false) {
        let options = settings.value.alerts
        if !always, AppSettings.inQuietHours(options, at: Date()), !(urgent && options.urgentInQuietHours) { return }
        let session = content.threadIdentifier.isEmpty ? nil : content.threadIdentifier
        let message = WebPush.Message(title: content.title, subtitle: content.subtitle, body: content.body, tag: identifier, session: session)
        if let session, identifier.hasPrefix("action-"), !reachesPhone() { held[session] = message }
        onSend?(message)
        if sound == "default" { content.sound = .default }
        center?.add(UNNotificationRequest(identifier: identifier, content: content, trigger: nil))
        if sound != "default", authorized, allowsSound { Self.play(sound) }
    }

    /// 系统通知只能使用应用自带的声音；选用系统提示音时由本应用播放。
    static func play(_ sound: String) {
        guard !sound.isEmpty else { return }
        NSSound(named: sound)?.play()
    }

    static let systemSounds: [String] = Files.names(in: "/System/Library/Sounds").filter { $0.hasSuffix(".aiff") }.map { String($0.dropLast(5)) }.sorted()

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        [.banner, .list, .sound]
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        if let kind = ["resume": Intervention.Kind.resume, "terminate": .terminate][response.actionIdentifier],
           let pids = info["pids"] as? [Int], let starts = info["starts"] as? [NSNumber] {
            let keys = zip(pids, starts).map { ProcessKey(pid: Int32($0), started: $1.uint64Value) }
            let session = info["session"] as? String ?? "", process = info["process"] as? String ?? ""
            await MainActor.run { onProcessAction?(kind, keys, session, process) }
            return
        }
        guard response.actionIdentifier == UNNotificationDefaultActionIdentifier else { return }
        if let page = (info["page"] as? String).flatMap(MainPage.init) { return await MainActor.run { onOpenPage?(page) } }
        guard let text = info["link"] as? String, let url = URL(string: text) else { return }
        await MainActor.run { _ = NSWorkspace.shared.open(url) }
    }
}
