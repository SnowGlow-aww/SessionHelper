import SwiftUI
@testable import SessionHelper

/// 更换语言或字号时，面板与窗口的内容整体重建。窗口从不显示，只对外称已显示。
@MainActor
func panelTests() async {
    final class Unseen: NSWindow { override var isVisible: Bool { true } }
    func host(_ content: some View) -> NSWindow {
        let window = Unseen(contentRect: NSRect(x: -20000, y: -20000, width: 480, height: 800), styleMask: .borderless, backing: .buffered, defer: true)
        window.contentView = NSHostingView(rootView: content)
        return window
    }
    func settle(_ window: NSWindow) async { for _ in 0..<5 { window.contentView?.layoutSubtreeIfNeeded(); try? await Task.sleep(for: .milliseconds(40)) } }

    let app = AppModel(demo: { DemoSessions.snapshot() }, expandAll: false, language: .chinese), panel = app.panel
    let window = host(Themed(settings: app.settings, translucent: true) { PanelView(app: app, panel: panel, settings: app.settings) })
    await settle(window)
    var states = [panel.visible]
    app.settings.value.appearance.language = .english; await settle(window); states.append(panel.visible)
    app.settings.value.panel.fonts.body += 2; await settle(window); states.append(panel.visible)
    panel.receive(Snapshot())
    states.append(panel.snapshot.sessions.isEmpty)
    // 更新须等候的各种情形。虚构的数据中有一个已暂停的进程
    let sheet = Windows.hasSheet
    Windows.hasSheet = { false }
    var around = [app.surroundings]
    window.contentView = nil; await settle(window); around.append(app.surroundings)
    Windows.hasSheet = { true }; around.append(app.surroundings); Windows.hasSheet = sheet
    app.usage.working = 1; around.append(app.surroundings); app.usage.working = 0
    app.backup.working = true; around.append(app.surroundings); app.backup.working = false
    app.phone.beginPairing(); around.append(app.surroundings); app.phone.endPairing()
    let expected: [UpdateModel.Surroundings] = [.init(occupied: true, paused: 1), .init(paused: 1), .init(occupied: true, blocked: true, paused: 1), .init(paused: 1, working: true), .init(paused: 1, working: true), .init(occupied: true, paused: 1)]
    check(around == expected && !UpdateModel.Surroundings(paused: 1).isQuiet && UpdateModel.Surroundings().isQuiet, "开着面板、弹窗或添加手机的页面，有已暂停的进程，以及正在备份或处理用量时，不自动更新 \(around)")
    check(states == [true, true, true, true] && !panel.visible, "更换语言或字号后，面板仍随数据更新；离开窗口后停止 \(states)")

    await scrollerTests(host, settle)

    // 主窗口：有弹窗时，弹窗关闭之后才换用新的语言
    struct Mark: View { var built: () -> Void; var body: some View { Color.clear.onAppear(perform: built) } }
    let settings = SettingsStore(defaults: nil), sheets = Windows.hasSheet
    settings.value.appearance.language = .chinese
    var built = 0, counts: [Int] = [], hasSheet = false
    Windows.hasSheet = { hasSheet }
    let main = host(Themed(settings: settings, rebuilds: false) { Mark { built += 1 } })
    await settle(main); counts.append(built)
    settings.value.appearance.language = .english; await settle(main); counts.append(built)
    hasSheet = true
    settings.value.appearance.language = .chinese; await settle(main); counts.append(built)
    hasSheet = false
    NotificationCenter.default.post(name: NSWindow.didEndSheetNotification, object: main); await settle(main); counts.append(built)
    settings.value.appearance.mode = .dark; await settle(main); counts.append(built)
    check(counts == [1, 2, 2, 3, 3], "更换语言时重建窗口的内容，有弹窗时延后 \(counts)")
    Windows.hasSheet = sheets
    Language.application = .chinese

    let navigation = Navigation(remembers: false)
    navigation.open(.general)
    navigation.notice = "已导入"
    let kept = navigation.notice
    navigation.page = .theme
    check(kept != nil && navigation.notice == nil, "设置文件的操作结果在离开该页后清除")
}

/// 面板的细滑块。窗口不显示时 SwiftUI 不处理拖动，因此只核对换算与排版。
@MainActor
private func scrollerTests(_ host: (AnyView) -> NSWindow, _ settle: (NSWindow) async -> Void) async {
    let short = ScrollExtent(content: 100, visible: 100), long = ScrollExtent(offset: 9900, content: 10000, visible: 100), extent = ScrollExtent(offset: -50, content: 400, visible: 200)
    check(short.thumb(in: 92) == nil && long.thumb(in: 92).map { $0 == (64, 28) } == true && extent.thumb(in: 192).map { $0 == (0, 96) } == true,
          "内容没有超出时没有滑块；内容很长时滑块不短于 28；滚动过头时停在一端")
    let reached = [extent.offset(from: 0, dragged: 48, in: 192), extent.offset(from: 100, dragged: 24, in: 192), extent.offset(from: 100, dragged: 500, in: 192), extent.offset(from: 100, dragged: -500, in: 192), short.offset(from: 0, dragged: 48, in: 92)]
    check(reached == [100, 150, 200, 0, 0], "拖动滑块时内容按比例滚动，到两端为止 \(reached)")

    let app = AppModel(demo: { DemoSessions.snapshot() }, expandAll: true, language: .chinese)
    app.settings.value.panel.maximumHeight = 240
    let window = host(AnyView(Themed(settings: app.settings, translucent: true) { PanelView(app: app, panel: app.panel, settings: app.settings) }))
    for _ in 0..<3 { await settle(window) }
    func lists(_ view: NSView) -> [NSScrollView] { (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap(lists) }
    guard let list = lists(window.contentView!).first, let content = list.documentView else { return check(false, "面板中有可滚动的列表") }
    // 接有鼠标时，系统改用占去宽度的传统样式
    list.scrollerStyle = .legacy; await settle(window)
    check(!list.hasVerticalScroller && content.frame.width == list.frame.width && content.frame.height > list.frame.height, "列表不显示系统的滚动条，内容占满宽度 \(content.frame.size) \(list.frame.size)")
}
