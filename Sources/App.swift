import Combine
import ServiceManagement
import SwiftUI

#if !TESTING
@main
#endif
enum Main {
    @MainActor static func main() {
        let arguments = CommandLine.arguments
        if let done = UpdateInstaller.exchange(arguments) { exit(done ? 0 : 1) }
        if arguments.contains("--json") {
            CommandTools.printJSON()
        } else if arguments.contains("--import-cc-switch") {
            _ = SettingsStore() // 采用设置中的语言
            guard InstanceLock.acquire() else { return print(L("Sessions Helper 正在运行，请先退出，或在设置中导入")) }
            CommandTools.importCCSwitch()
        } else if let flag = arguments.firstIndex(of: "--add-phone"), arguments.count > flag + 1 {
            _ = SettingsStore()
            CommandTools.addPhone(to: arguments[flag + 1], minutes: arguments.count > flag + 2 ? Int(arguments[flag + 2]) ?? 10 : 10)
        } else if let flag = arguments.firstIndex(of: "--render"), arguments.count > flag + 1 {
            CommandTools.render(to: arguments[flag + 1], Set(arguments))
        } else {
            // 两份应用同时运行会互相覆盖设置，也会重复干预；后启动的直接退出。
            guard InstanceLock.acquire() else { return }
            // 待恢复的备份须在打开数据库之前换入。
            Backup(data: UsageStore.folder, folder: "").finishRestore()
            SessionHelperApp.main()
        }
    }
}

/// 保证同一时间只有一个进程使用数据文件夹。锁随进程退出自动释放。
enum InstanceLock {
    static func acquire() -> Bool {
        try? FileManager.default.createDirectory(atPath: UsageStore.folder, withIntermediateDirectories: true)
        let handle = open(UsageStore.folder + "/lock", O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
        // 文件夹不可写时不阻止启动，由后续步骤报告问题。
        return handle < 0 || flock(handle, LOCK_EX | LOCK_NB) == 0
    }
}

struct SessionHelperApp: App {
    @StateObject private var model = AppModel()

    var body: some Scene {
        MenuBarExtra {
            Themed(settings: model.settings, translucent: true) { PanelView(app: model, panel: model.panel, settings: model.settings) }
        } label: {
            MenuBarLabel(menu: model.menu)
        }
        .menuBarExtraStyle(.window)
        .commands {
            CommandGroup(before: .windowSize) { Button(L("关闭窗口")) { NSApp.keyWindow?.performClose(nil) }.keyboardShortcut("w") }
        }
    }
}

/// 应用的各个部分，及其相互连接。
@MainActor
final class AppModel: ObservableObject {
    let settings: SettingsStore
    let usage: UsageStore
    let panel: PanelModel
    let menu: MenuBarModel
    let notifier: Notifier
    let performance: PerformanceModel
    let backup: BackupModel
    let windows = Windows()
    let navigation: Navigation
    let live = LiveSessions()
    let phone: PhoneAccess
    let updates: UpdateModel
    private let phoneData: PhoneData
    private var pausedWatch: AnyCancellable?
    private var phoneWatch: AnyCancellable?

    init() {
        navigation = Navigation(remembers: true)
        settings = SettingsStore()
        usage = UsageStore()
        panel = PanelModel()
        menu = MenuBarModel(settings: settings, usage: usage)
        notifier = Notifier(settings: settings)
        performance = PerformanceModel(settings: settings, notifier: notifier)
        backup = BackupModel(settings: settings, usage: usage)
        backup.onFailure = { [weak notifier] in notifier?.backupFailed($0) }
        performance.onSample = { [weak menu] in menu?.receive(cpu: $0, memory: $1, gpu: $2) }
        phoneData = PhoneData(settings: settings, store: usage, monitor: performance)
        phone = PhoneAccess(settings: settings, data: phoneData, path: UsageStore.folder + "/phone.json", pages: PhoneAccess.pages)
        updates = UpdateModel(settings: settings, current: Self.version ?? "", installer: UpdateInstaller(app: Bundle.main.bundleURL.resolvingSymlinksInPath().path), path: UsageStore.folder + "/update.json")
        pausedWatch = performance.$paused.map(\.count).removeDuplicates().sink { [weak menu] in menu?.receive(paused: $0) }
        phone.onAdded = { [weak notifier] in notifier?.phoneAdded($0.name) }
        notifier.onSend = { [weak phone] in phone?.send($0) }
        notifier.reachesPhone = { [weak phone] in phone?.reaches ?? false }
        PhoneRequest.listen(settings: settings, phone: phone)
        updates.notify = { [weak notifier] in notifier?.post($0) ?? false }
        updates.surroundings = { [weak self] in self?.surroundings ?? .init(occupied: true) }
        notifier.onOpenPage = { [weak self] in self?.openSettings($0) }
        // 直接运行编译出的可执行文件时，没有可以更换的应用
        if Bundle.main.bundleIdentifier != nil { updates.start() }
        // 设置改变后才读取新值，延后一拍
        phoneWatch = settings.$value.map(\.phone).removeDuplicates().receive(on: RunLoop.main).sink { [weak phone] _ in phone?.apply() }
        Task { [weak self] in
            let worker = ScanWorker()
            while !Task.isCancelled {
                guard let current = self?.settings.value else { return }
                let latest = await worker.scan(current)
                guard let self else { return }
                self.menu.receive(latest)
                self.panel.receive(latest)
                self.live.receive(latest)
                self.phoneData.receive(latest)
                self.phone.check()
                self.notifier.receive(latest)
                self.performance.receive(latest)
                let seconds = self.settings.value.panel.refreshSeconds
                try? await Task.sleep(for: .seconds(seconds), tolerance: .milliseconds(min(500, seconds * 100)))
            }
        }
    }

    static var version: String? { Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String }

    /// 更新须重新启动应用，据此判断此刻是否合适。
    var surroundings: UpdateModel.Surroundings {
        // 结束进程后，最多等待十五秒再强制结束，其间不可退出
        let ending = performance.interventions.prefix(20).contains { $0.kind == .terminate && abs($0.date.timeIntervalSinceNow) < 20 }
        let blocked = Windows.hasSheet() || NSApplication.shared.modalWindow != nil
        return .init(occupied: panel.visible || windows.isOpen || blocked || phone.pairing != nil, blocked: blocked,
                     paused: performance.paused.reduce(0) { $0 + $1.keys.count }, working: backup.working || usage.working > 0 || ending, showing: windows.isShown && navigation.page == .general)
    }

    /// 截图与测试：固定内容，不读取本机数据，也不启动任何定时任务。
    init(demo sessions: () -> Snapshot, expandAll: Bool, language: Language.Choice = .system, update: Release? = nil) {
        navigation = Navigation(remembers: false)
        settings = SettingsStore(defaults: nil)
        // 虚构的内容随语言而定，须先定下语言
        settings.value.appearance.language = language
        Language.application = language.resolve()
        let snapshot = sessions()
        // 截图用于公开的说明，不采用本机换过的图标
        settings.value.appearance.icons = Dictionary(uniqueKeysWithValues: ToolIcons.desktop.keys.map { ($0, ToolIcons.builtIn) })
        usage = UsageStore(client: UsageClient(backend: DemoBackend()))
        panel = PanelModel(fixed: snapshot, expandAll: expandAll)
        menu = MenuBarModel(settings: settings, usage: usage)
        notifier = Notifier(settings: settings)
        performance = DemoPerformance.model(settings)
        backup = BackupModel(settings: settings, usage: usage, automatic: false)
        phoneData = PhoneData(settings: settings, store: usage, monitor: performance)
        phone = PhoneAccess(settings: settings, data: phoneData, path: nil, pages: PhoneAccess.pages, loopback: true)
        updates = UpdateModel(settings: settings, current: Self.version ?? "1.1.0", available: update)
        phoneData.receive(snapshot)
        menu.receive(snapshot)
        live.receive(snapshot)
    }
}

/// 面板显示的内容。面板关闭后 SwiftUI 仍会响应数据变化并重新排版，因此关闭期间不发布任何更新。
@MainActor
final class PanelModel: ObservableObject {
    @Published private(set) var snapshot = Snapshot()
    @Published private(set) var now = Date()
    @Published private(set) var loaded = false
    @Published private(set) var expanded: Set<String> = []
    @Published private(set) var visible = false
    @Published var performanceHeight: CGFloat = 0
    /// 会话列表内容的高度
    @Published var listHeight: CGFloat = 0
    /// 整个面板的高度
    var panelHeight: CGFloat = 0
    private var shownListHeight: CGFloat = 0

    /// 列表显示的高度：不超过上限，且整个面板不超出屏幕。列表以外部分的高度由上一次排版得出。
    func visibleHeight(of content: CGFloat, limit: Int) -> CGFloat {
        let screen = (window?.screen ?? NSScreen.main)?.visibleFrame.height ?? 900
        let others = panelHeight > shownListHeight && shownListHeight > 0 ? panelHeight - shownListHeight : 260
        shownListHeight = max(120, min(max(content, 40), CGFloat(limit), screen - others - 12))
        if content < 120 { shownListHeight = max(content, 40) }
        return shownListHeight
    }

    private var latest: Snapshot?
    private var clock: Timer?
    private weak var window: NSWindow?
    private weak var probe: NSView?
    private var observers: [NSObjectProtocol] = []

    init() {}

    init(fixed: Snapshot, expandAll: Bool) {
        snapshot = fixed
        loaded = true
        if expandAll { expanded = Set(fixed.sessions.flatMap(\.workflows).map(\.id)) }
    }

    func toggle(_ id: String) {
        if expanded.remove(id) == nil { expanded.insert(id) }
    }

    func receive(_ snapshot: Snapshot) {
        latest = snapshot
        refresh()
    }

    /// view 为面板中的探针，进入或离开窗口时调用。面板重建时新的先进入、旧的后离开，因此以最近进入的为准。
    func attach(_ view: NSView) {
        if view.window != nil { probe = view }
        guard probe === view else { return }
        let window = view.window
        guard window !== self.window else { return }
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        self.window = window
        guard let window else { return refresh() }
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification, NSWindow.didChangeOcclusionStateNotification] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.refresh() }
            })
        }
        refresh()
    }

    /// 面板可见时发布最新内容并每秒更新时长；不可见时停止。
    private func refresh() {
        let shown = window?.isVisible == true
        if visible != shown { visible = shown }
        guard shown else {
            clock?.invalidate()
            clock = nil
            return
        }
        if let latest {
            if snapshot != latest { snapshot = latest }
            if !loaded { loaded = true }
        }
        now = Date()
        if clock == nil {
            let timer = Timer(timeInterval: 1, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated { self?.refresh() }
            }
            timer.tolerance = 0.1
            RunLoop.main.add(timer, forMode: .common)
            clock = timer
        }
    }
}

/// 置于面板之中，进入或离开窗口时告知。
struct WindowReader: NSViewRepresentable {
    var moved: (NSView) -> Void

    final class Probe: NSView {
        var moved: ((NSView) -> Void)?
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            moved?(self)
        }
    }

    func makeNSView(context: Context) -> Probe {
        let view = Probe()
        view.moved = moved
        return view
    }

    func updateNSView(_ view: Probe, context: Context) {}
}

private actor ScanWorker {
    private let scanner = Scanner()
    func scan(_ settings: AppSettings) -> Snapshot { scanner.scan(settings: settings) }
}

@MainActor
final class LoginItem: ObservableObject {
    @Published private(set) var enabled = false
    @Published private var problem: Problem?

    private enum Problem { case approval, failed(String) }

    var message: String? {
        switch problem {
        case .approval: return L("请在系统设置中允许此登录项")
        case .failed(let reason): return L("设置失败：\(reason)")
        case nil: return nil
        }
    }

    func refresh() {
        let status = SMAppService.mainApp.status
        enabled = status == .enabled
        problem = status == .requiresApproval ? .approval : nil
    }

    func set(_ on: Bool) {
        do {
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            refresh()
        } catch {
            refresh()
            // 用户曾在系统设置中关闭此项：只能在那里重新允许。
            if SMAppService.mainApp.status == .requiresApproval {
                SMAppService.openSystemSettingsLoginItems()
            } else {
                problem = .failed(error.localizedDescription)
            }
        }
    }
}
