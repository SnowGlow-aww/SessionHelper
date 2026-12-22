import SwiftUI

/// 点击后弹出说明的问号按钮。
struct SettingHelp: View {
    let title: String
    let text: String
    var body: some View { HelpTip(title: title) { Text(text) } }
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
