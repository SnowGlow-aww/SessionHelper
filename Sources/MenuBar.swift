import SwiftUI

/// 菜单栏显示的内容。
@MainActor
final class MenuBarModel: ObservableObject {
    struct Values: Equatable {
        var waiting = 0, sessions = 0, agents = 0, workflows = 0, paused = 0
        var cpu: Double?, memory: UInt64?, gpu: Double?
        var cost: String?, tokens: String?
    }

    @Published private(set) var image = NSImage()
    @Published private(set) var description = "Sessions Helper"

    private let settings: SettingsStore
    private let usage: UsageStore
    private var values = Values()
    private var drawn: ([MenuBarImage.Part], AppSettings.MenuStyle, Language)?
    private var usageKey: String?
    private var usageTask: Task<Void, Never>?

    init(settings: SettingsStore, usage: UsageStore) {
        self.settings = settings
        self.usage = usage
        draw()
    }

    func receive(_ snapshot: Snapshot) {
        values.waiting = snapshot.waitingSessions
        values.sessions = snapshot.runningSessions
        values.agents = snapshot.agents.count
        values.workflows = snapshot.workflowCount
        refreshUsage()
        draw()
    }

    func receive(cpu: Double?, memory: UInt64, gpu: Double?) {
        values.cpu = cpu
        values.memory = memory
        values.gpu = gpu
        draw()
    }

    func receive(paused: Int) {
        values.paused = paused
        draw()
    }

    /// 今日用量仅在显示时查询，且只在数据、币种或日期变化后重新查询。
    private func refreshUsage() {
        guard settings.value.menuBar.items.contains(where: \.needsUsage), let client = usage.client else { return }
        let money = usage.settings.money
        let key = "\(usage.revision) \(money.currency.rawValue) \(money.rate) \(Calendar.current.startOfDay(for: Date())) \(Language.current.rawValue)"
        guard key != usageKey, usageTask == nil else { return }
        usageTask = Task { [weak self] in
            let summary = try? await client.summary(.today)
            guard let self else { return }
            self.usageTask = nil
            self.usageKey = key
            self.values.cost = summary.map { money.short($0.totalCost.value) }
            self.values.tokens = summary.map { UsageFormat.tokens($0.realTotalTokens) }
            self.draw()
        }
    }

    private func draw() {
        let options = settings.value.menuBar
        var parts: [MenuBarImage.Part] = [], words: [String] = []
        // 有进程被本应用暂停时始终标明，不受显示项目的设置影响。
        if values.paused > 0 {
            parts.append(.init(symbol: "pause.circle.fill", text: "\(values.paused)"))
            words.append(L("已暂停的进程 \(values.paused) 项"))
        }
        for item in options.items {
            guard let (text, zero) = content(of: item) else { continue }
            // 等待处理的数量为零时没有意义，始终不显示。
            if zero, options.hideZero || item == .waiting { continue }
            parts.append(.init(symbol: MenuBarImage.symbol(of: item, options), text: text))
            words.append("\(item.title) \(text)")
        }
        if parts.isEmpty { parts = [.init(symbol: "bubble.left", text: "")] }
        guard drawn.map({ $0.0 != parts || $0.1 != options.style || $0.2 != .current }) ?? true else { return }
        drawn = (parts, options.style, .current)
        image = MenuBarImage.draw(parts, style: options.style)
        description = words.isEmpty ? L("Sessions Helper：没有运行中的会话") : L("Sessions Helper：\(words.joined(separator: L("，")))")
    }

    private func content(of item: AppSettings.MenuItem) -> (text: String, zero: Bool)? {
        switch item {
        case .waiting: return ("\(values.waiting)", values.waiting == 0)
        case .sessions: return ("\(values.sessions)", values.sessions == 0)
        case .agents: return ("\(values.agents)", values.agents == 0)
        case .workflows: return ("\(values.workflows)", values.workflows == 0)
        case .cpu: return values.cpu.map { (PerformanceFormat.percent($0), $0 < 0.5) }
        case .memory: return values.memory.map { (PerformanceFormat.memory($0), $0 == 0) }
        case .gpu: return values.gpu.map { (PerformanceFormat.percent($0), $0 < 0.5) }
        case .todayCost: return values.cost.map { ($0, false) }
        case .todayTokens: return values.tokens.map { ($0, $0 == "0") }
        }
    }
}

struct MenuBarLabel: View {
    @ObservedObject var menu: MenuBarModel

    var body: some View {
        Image(nsImage: menu.image).accessibilityLabel(menu.description)
    }
}

enum MenuBarImage {
    struct Part: Equatable {
        var symbol: String
        var text: String
    }

    static func exists(_ symbol: String) -> Bool { NSImage(systemSymbolName: symbol, accessibilityDescription: nil) != nil }

    /// 自选的图标在本机系统中不存在时，沿用默认的。
    static func symbol(of item: AppSettings.MenuItem, _ options: AppSettings.MenuBar) -> String {
        options.symbols[item.rawValue].flatMap { exists($0) ? $0 : nil } ?? item.symbol
    }

    /// 绘制为模板图像，颜色由系统按菜单栏的深浅决定。
    static func draw(_ parts: [Part], style: AppSettings.MenuStyle) -> NSImage {
        let font = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .medium)
        let height: CGFloat = 18, iconGap: CGFloat = 3, partGap: CGFloat = 7
        let items: [(icon: NSImage?, text: NSAttributedString, width: CGFloat)] = parts.map { part in
            let shown = style == .iconAndValue || part.text.isEmpty
            let icon = shown && !part.symbol.isEmpty ? NSImage(systemSymbolName: part.symbol, accessibilityDescription: nil)?
                .withSymbolConfiguration(.init(pointSize: 12, weight: .medium)) : nil
            let text = NSAttributedString(string: part.text, attributes: [.font: font, .foregroundColor: NSColor.black])
            let gap = icon != nil && !part.text.isEmpty ? iconGap : 0
            return (icon, text, ceil(icon?.size.width ?? 0) + gap + ceil(text.size().width))
        }
        let width = items.reduce(0) { $0 + $1.width } + partGap * CGFloat(max(0, items.count - 1))
        let image = NSImage(size: NSSize(width: width, height: height), flipped: false) { _ in
            var x: CGFloat = 0
            for item in items {
                if let icon = item.icon {
                    icon.draw(in: NSRect(x: x, y: ((height - icon.size.height) / 2).rounded(), width: icon.size.width, height: icon.size.height))
                }
                let size = item.text.size()
                item.text.draw(at: NSPoint(x: x + item.width - ceil(size.width), y: ((height - size.height) / 2).rounded()))
                x += item.width + partGap
            }
            return true
        }
        image.isTemplate = true
        return image
    }
}
