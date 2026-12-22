import SwiftUI

/// 用量统计、设置与定价窗口。只在用户点选时打开；关闭即释放内容。
@MainActor
final class Windows: NSObject, NSWindowDelegate {
    enum Kind: String {
        case usage, settings, pricing

        var title: String {
            switch self {
            case .usage: return "用量统计"
            case .settings: return "设置"
            case .pricing: return "模型定价"
            }
        }

        /// 不超出屏幕
        private func fitted(_ width: CGFloat, _ height: CGFloat) -> NSSize {
            let screen = NSScreen.main?.visibleFrame.size ?? NSSize(width: 1440, height: 860)
            return NSSize(width: min(width, screen.width - 40), height: min(height, screen.height - 40))
        }

        var size: NSSize {
            switch self {
            case .usage: return fitted(1220, 870)
            case .settings: return fitted(880, 730)
            case .pricing: return fitted(900, 710)
            }
        }

        var minimum: NSSize {
            switch self {
            case .usage: return fitted(960, 600)
            case .settings: return fitted(760, 480)
            case .pricing: return fitted(760, 480)
            }
        }
    }

    private var open: [Kind: NSWindow] = [:]

    func show<Content: View>(_ kind: Kind, replacing: Bool = false, @ViewBuilder content: () -> Content) {
        if replacing, let window = open[kind] {
            let host = NSHostingController(rootView: content())
            host.sizingOptions = []
            let frame = window.frame
            window.contentViewController = host
            window.setFrame(frame, display: true)
        }
        let window = open[kind] ?? {
            let window = NSWindow(contentRect: NSRect(origin: .zero, size: kind.size), styleMask: [.titled, .closable, .miniaturizable, .resizable],
                                  backing: .buffered, defer: true)
            window.title = kind.title
            window.isReleasedWhenClosed = false
            window.contentMinSize = kind.minimum
            window.delegate = self
            let host = NSHostingController(rootView: content())
            host.sizingOptions = []
            window.contentViewController = host
            window.setContentSize(kind.size)
            window.center()
            window.setFrameAutosaveName("SessionHelper.\(kind.rawValue)")
            open[kind] = window
            return window
        }()
        NSApplication.shared.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }

    func windowWillClose(_ notification: Notification) {
        guard let window = notification.object as? NSWindow, let kind = open.first(where: { $0.value === window })?.key else { return }
        open[kind] = nil
        window.contentViewController = nil
    }
}
