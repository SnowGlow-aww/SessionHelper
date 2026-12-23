import SwiftUI

/// 主窗口的各页：用量统计、模型定价，以及各组设置。
enum MainPage: String, CaseIterable, Identifiable {
    case usage, pricing
    case theme, menuBar, panel, sessions, alerts, performance, usageSettings, phone, backup, general

    var id: String { rawValue }
    static let tools: [MainPage] = [.usage, .pricing]
    static let settings: [MainPage] = allCases.filter { !tools.contains($0) }

    var title: String {
        switch self {
        case .usage: return L("用量统计")
        case .pricing: return L("模型定价")
        case .theme: return L("主题")
        case .menuBar: return L("菜单栏")
        case .panel: return L("面板")
        case .sessions: return L("会话")
        case .alerts: return L("提醒")
        case .performance: return L("性能与干预")
        case .usageSettings: return L("用量")
        case .phone: return L("手机访问")
        case .backup: return L("备份")
        case .general: return L("通用")
        }
    }

    var symbol: String {
        switch self {
        case .usage: return "chart.bar"
        case .pricing: return "tag"
        case .theme: return "paintpalette"
        case .menuBar: return "menubar.rectangle"
        case .panel: return "macwindow"
        case .sessions: return "bubble.left"
        case .alerts: return "bell"
        case .performance: return "gauge.with.dots.needle.67percent"
        case .usageSettings: return "slider.horizontal.3"
        case .phone: return "iphone"
        case .backup: return "icloud"
        case .general: return "gearshape"
        }
    }
}

/// 主窗口当前显示的页。
@MainActor
final class Navigation: ObservableObject {
    @Published var page: MainPage {
        didSet {
            guard page != oldValue else { return }
            notice = nil
            if remembers { UserDefaults.standard.set(page.rawValue, forKey: Self.key) }
        }
    }
    /// 用量页打开时只看的会话；nil 为全部
    @Published private(set) var session: String?
    /// 每次从面板打开某个会话时改变，使用量页重新建立
    @Published private(set) var request = 0
    /// 导出、导入设置与恢复默认之后的说明，离开该页即清除。语言随之改变时页面会重建，因此不存于页面之中
    @Published var notice: String?
    private let remembers: Bool
    private static let key = "windowPage"

    init(remembers: Bool) {
        self.remembers = remembers
        page = UserDefaults.standard.string(forKey: Self.key).flatMap(MainPage.init) ?? .usage
    }

    func open(_ page: MainPage, session: String? = nil) {
        if page == .usage, session != nil || self.session != nil { self.session = session; request += 1 }
        self.page = page
        notice = nil
    }
}

/// 主窗口：左为导航，右为当前页。
struct MainWindow: View {
    let app: AppModel
    @ObservedObject private var navigation: Navigation
    @ObservedObject private var settings: SettingsStore
    @StateObject private var usage: UsageModel
    @Environment(\.tones) private var tones

    init(app: AppModel) {
        self.app = app
        _usage = StateObject(wrappedValue: {
            let model = UsageModel(store: app.usage)
            model.selection = app.navigation.session
            return model
        }())
        navigation = app.navigation
        settings = app.settings
    }

    var body: some View {
        // 字号改变后，用量与定价页整体重建；设置页随设置更新，不重建，以免调整时回到页首
        let fonts = settings.value.panel.fonts
        HStack(spacing: 0) {
            Sidebar(page: $navigation.page, fonts: fonts)
            Group {
                switch navigation.page {
                case .usage:
                    UsageWindowView(model: usage, live: app.live, openSettings: { navigation.page = .usageSettings }, openPricing: { navigation.page = .pricing }).id(fonts)
                case .pricing: PricingView(store: app.usage).id(fonts)
                default: Page(title: navigation.page.title) {} content: { setting.frame(maxWidth: .infinity, maxHeight: .infinity) }
                }
            }
            // 内容再宽也不挤占侧栏
            .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity)
        }
        .onChange(of: navigation.request) { usage.selection = navigation.session }
        .background {
            // 左上角一抹极淡的主题色，使玻璃有所映照
            RadialGradient(colors: [tones.accent.opacity(0.16), tones.accent.opacity(0)], center: .topLeading, startRadius: 0, endRadius: 760)
        }
        .ignoresSafeArea()
    }

    @ViewBuilder private var setting: some View {
        switch navigation.page {
        case .theme: ThemeSettings(settings: settings)
        case .menuBar: MenuBarSettings(settings: settings)
        case .panel: PanelSettings(settings: settings)
        case .sessions: SessionSettings(settings: settings)
        case .alerts: AlertSettings(settings: settings, notifier: app.notifier)
        case .performance: WatchSettings(settings: settings, notifier: app.notifier)
        case .usageSettings: UsageSettingsView(store: app.usage) { navigation.page = .pricing }
        case .phone: PhoneSettings(settings: settings, phone: app.phone)
        case .backup: BackupSettings(settings: settings, backup: app.backup)
        case .general: GeneralSettings(settings: settings, navigation: navigation, updates: app.updates, usage: app.usage)
        case .usage, .pricing: EmptyView()
        }
    }
}

private struct Sidebar: View {
    @Binding var page: MainPage
    /// 仅用于在字号改变时重新排版
    var fonts: AppSettings.Fonts
    @Namespace private var space
    @Environment(\.tones) private var tones

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 8) {
                Image(nsImage: NSApplication.shared.applicationIconImage).resizable().frame(width: 20, height: 20).accessibilityHidden(true)
                Text("Sessions Helper").font(Layout.font(13, .semibold)).lineLimit(1)
            }
            // 窗口的关闭等按钮在其上方
            .padding(.leading, 8).padding(.top, 48).padding(.bottom, 14)
            // 窗口较矮或字号较大时可滚动
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(MainPage.tools) { row($0) }
                    Text(L("设置")).font(Layout.font(11)).foregroundStyle(.muted).padding(.leading, 10).padding(.top, 20).padding(.bottom, 5)
                    ForEach(MainPage.settings) { row($0) }
                }
                .slide(page, among: MainPage.allCases, in: space) { tones.inner.fill(tones.selection) }
            }
            .scrollBounceBehavior(.basedOnSize).scrollIndicators(.never)
            if let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
                Text(L("版本 \(version)")).font(Layout.font(11)).foregroundStyle(.faint).padding(.leading, 10)
            }
        }
        .padding(.horizontal, 10).padding(.bottom, 14)
        // 英文以“Performance & Actions”为准，其中的边距不随字号变化
        .frame(width: Language.current == .chinese ? Layout.size(160) : 66 + Layout.size(154))
        .frame(maxHeight: .infinity)
        .contentShape(Rectangle())
        .gesture(WindowDragGesture())
        .glass(RoundedRectangle(cornerRadius: tones.corner + 4, style: .continuous), tones)
        .padding(.leading, 10).padding(.vertical, 10)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(L("导航"))
    }

    private func row(_ item: MainPage) -> some View {
        let chosen = item == page
        return Button { page = item } label: {
            HStack(spacing: 9) {
                Image(systemName: item.symbol).font(Layout.font(12)).foregroundStyle(chosen ? AnyShapeStyle(tones.text) : AnyShapeStyle(.muted)).frame(width: Layout.size(17))
                Text(item.title).font(Layout.font(12, chosen ? .semibold : .medium)).lineLimit(1)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10).frame(height: Layout.size(28))
            .slideAnchor(item, in: space)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}

/// 主窗口。只在用户点选时打开；关闭即释放内容。
@MainActor
final class Windows: NSObject, NSWindowDelegate {
    /// 不超出屏幕
    private static func fitted(_ width: CGFloat, _ height: CGFloat) -> NSSize {
        let screen = NSScreen.main?.visibleFrame.size ?? NSSize(width: 1440, height: 860)
        return NSSize(width: min(width, screen.width - 40), height: min(height, screen.height - 40))
    }

    static var size: NSSize { fitted(1240, 880) }
    static var minimum: NSSize { fitted(900, 560) }

    private var window: NSWindow?
    /// 主窗口开着，包括已最小化的
    var isOpen: Bool { window != nil }
    var isShown: Bool { window?.isVisible == true && window?.isMiniaturized == false }

    static func make(_ content: some View) -> NSWindow {
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                              backing: .buffered, defer: true)
        window.title = "Sessions Helper"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        // 空的工具栏：使窗口圆角更大，关闭等按钮也随之内移，落在侧栏之内
        window.toolbar = NSToolbar(identifier: "main")
        window.toolbarStyle = .unified
        window.contentMinSize = minimum
        let host = NSHostingController(rootView: content)
        host.sizingOptions = []
        window.contentViewController = host
        window.setContentSize(size)
        return window
    }

    /// 正在显示弹窗：此时不可更换其下的页面，以免丢失弹窗中未保存的内容。测试时替换
    static var hasSheet: () -> Bool = { NSApplication.shared.windows.contains { $0.attachedSheet != nil } }

    func show(@ViewBuilder content: () -> some View) {
        let window = window ?? {
            let window = Self.make(content())
            window.delegate = self
            window.center()
            window.setFrameAutosaveName("SessionHelper.main")
            self.window = window
            return window
        }()
        NSApplication.shared.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }

    func windowWillClose(_ notification: Notification) {
        window?.contentViewController = nil
        window = nil
    }
}
