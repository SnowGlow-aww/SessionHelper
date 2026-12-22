import SwiftUI

/// 点击后弹出说明的问号按钮。
struct SettingHelp: View {
    let title: String
    let text: String
    @State private var shown = false

    var body: some View {
        Button { shown.toggle() } label: { Image(systemName: "questionmark.circle") }
            .buttonStyle(.borderless)
            .foregroundStyle(.muted)
            .accessibilityLabel(title)
            .popover(isPresented: $shown, arrowEdge: .bottom) {
                HelpContent(title: title, text: text)
            }
    }
}

struct HelpContent: View {
    let title: String
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(Layout.font(13, .semibold))
            Text(text).fixedSize(horizontal: false, vertical: true)
        }
        .padding(14)
        .frame(width: Layout.size(280), alignment: .leading)
    }
}

/// 操作结果，显示在对应的设置旁边。
struct SettingNotice: Equatable {
    enum Tone { case success, warning, failure }
    var tone: Tone
    var text: String

    static func success(_ text: String) -> Self { .init(tone: .success, text: text) }
    static func warning(_ text: String) -> Self { .init(tone: .warning, text: text) }
    static func failure(_ text: String) -> Self { .init(tone: .failure, text: text) }
}

struct NoticeText: View {
    @Environment(\.tones) private var tones
    let notice: SettingNotice

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 5) {
            Image(systemName: symbol).foregroundStyle(color)
            Text(notice.text)
                .foregroundStyle(notice.tone == .failure ? AnyShapeStyle(.red) : AnyShapeStyle(.muted))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
        .font(Layout.font(12))
        .accessibilityElement(children: .combine)
    }

    private var symbol: String {
        switch notice.tone {
        case .success: return "checkmark.circle.fill"
        case .warning: return "exclamationmark.triangle.fill"
        case .failure: return "exclamationmark.circle.fill"
        }
    }

    private var color: Color {
        switch notice.tone {
        case .success: return tones.running
        case .warning: return tones.waiting
        case .failure: return .red
        }
    }
}

/// 设置项下方的说明文字。
struct SettingCaption: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text).font(Layout.font(12)).foregroundStyle(.muted).fixedSize(horizontal: false, vertical: true)
    }
}

/// 进行中时在标题前显示进度指示的按钮。
struct BusyButton: View {
    let title: String
    let busy: Bool
    let action: () -> Void

    init(_ title: String, busy: Bool, action: @escaping () -> Void) {
        self.title = title
        self.busy = busy
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                if busy { ProgressView().controlSize(.mini) }
                Text(title)
            }
        }
        .disabled(busy)
    }
}

/// 系统的搜索框：自带清除按钮；输入法确认候选词时按下的回车键不会触发 onSubmit。
struct SearchBox: NSViewRepresentable {
    @Binding var text: String
    let prompt: String
    var onSubmit: () -> Void = {}

    final class Coordinator: NSObject, NSSearchFieldDelegate {
        var box: SearchBox
        init(_ box: SearchBox) { self.box = box }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? NSSearchField else { return }
            box.text = field.stringValue
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            guard selector == #selector(NSResponder.insertNewline(_:)) else { return false }
            control.window?.makeFirstResponder(nil)
            box.onSubmit()
            return true
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSSearchField {
        let field = NSSearchField()
        field.delegate = context.coordinator
        // 与同一行的按钮、输入框外形一致
        field.bezelStyle = .squareBezel
        field.placeholderString = prompt
        field.setAccessibilityLabel(prompt)
        field.setContentHuggingPriority(.defaultLow, for: .horizontal)
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return field
    }

    func updateNSView(_ field: NSSearchField, context: Context) {
        context.coordinator.box = self
        if field.stringValue != text { field.stringValue = text }
    }
}

/// 以表单方式打开时补上标题与“完成”按钮；放在独立窗口中时，两者由窗口提供。
struct SheetFrame<Content: View>: View {
    let title: String
    @State private var shown = false
    @ViewBuilder let content: Content
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            if shown {
                Text(title).font(Layout.font(13, .semibold)).padding(.top, 14).padding(.bottom, 2)
            }
            content
            if shown {
                Rule()
                HStack {
                    Spacer()
                    Button("完成") { dismiss() }.keyboardShortcut(.defaultAction)
                }
                .padding(12)
            }
        }
        .background(SheetProbe { if $0, !shown { shown = true } })
    }
}

/// 判断视图是否位于表单中。SwiftUI 的 isPresented 在普通窗口中同样为真，不能用来区分。
private struct SheetProbe: NSViewRepresentable {
    let found: (Bool) -> Void

    final class Probe: NSView {
        var found: ((Bool) -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            NotificationCenter.default.removeObserver(self)
            guard let window else { return }
            NotificationCenter.default.addObserver(self, selector: #selector(check), name: NSWindow.didBecomeKeyNotification, object: window)
            // 视图加入窗口时表单尚未开始显示，延后一拍再判断
            DispatchQueue.main.async { [weak self] in self?.check() }
        }

        @objc private func check() { found?(window?.isSheet == true) }
    }

    func makeNSView(context: Context) -> Probe {
        let view = Probe()
        view.found = found
        return view
    }

    func updateNSView(_ view: Probe, context: Context) { view.found = found }
}
