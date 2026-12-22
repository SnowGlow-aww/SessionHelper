import SwiftUI

/// 供核对与测试使用的命令行功能，不显示任何窗口。
enum CommandTools {
    /// --json：输出一次扫描结果。
    static func printJSON() {
        func agent(_ a: AgentInfo) -> [String: Any] {
            ["id": a.id, "title": a.title, "model": a.use.model ?? "", "effort": a.use.effort ?? "",
             "phase": a.phase ?? "", "depth": a.depth, "started": a.startedAt?.timeIntervalSince1970 ?? 0]
        }
        let scanner = Scanner()
        let clock = ContinuousClock()
        var snapshot = Snapshot()
        let first = clock.measure { snapshot = scanner.scan() }
        let second = clock.measure { snapshot = scanner.scan() }
        let sessions: [[String: Any]] = snapshot.sessions.map { s in
            ["id": s.id, "tool": s.tool.rawValue, "name": s.name, "state": s.state.label, "model": s.use.model ?? "", "effort": s.use.effort ?? "",
             "ultracode": s.ultracode, "commands": s.commands, "agents": s.agents.map(agent),
             "workflows": s.workflows.map { w in
                 ["id": w.id, "name": w.name, "finished": w.finished, "failed": w.failed, "running": w.running.map(agent)] as [String: Any]
             }]
        }
        let output: [String: Any] = ["sessions": sessions, "runningSessions": snapshot.runningSessions, "waitingSessions": snapshot.waitingSessions,
                                     "runningAgents": snapshot.agents.count, "firstScan": "\(first)", "nextScan": "\(second)"]
        let data = try? JSONSerialization.data(withJSONObject: output, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
        FileHandle.standardOutput.write(data ?? Data())
        print()
    }

    /// --import-cc-switch：导入 CC Switch 的用量记录、模型价格与显示设置，与设置中的导入相同。请先退出应用。
    static func importCCSwitch() {
        do {
            try FileManager.default.createDirectory(atPath: UsageStore.folder, withIntermediateDirectories: true)
            let backend = try CoreBackend(database: UsageStore.folder + "/usage.db")
            let result = try JSONDecoder().decode(ImportResult.self, from: backend.call("import_cc_switch", ["path": CCSwitchSettings.database]))
            print("请求 \(result.requests)，每日合计 \(result.dailyRollups)，价格 \(result.pricing)，日志进度 \(result.syncedFiles)")
            if let settings = CCSwitchSettings(path: CCSwitchSettings.file) {
                let current = UserDefaults.standard.data(forKey: UsageStore.key).flatMap { try? JSONDecoder().decode(UsageSettings.self, from: $0) } ?? UsageSettings()
                UserDefaults.standard.set(try JSONEncoder().encode(settings.merged(into: current)), forKey: UsageStore.key)
                print("已采用 CC Switch 的显示设置")
            }
        } catch {
            print("导入失败：\(error.localizedDescription)")
        }
    }

    /// --render <文件>：把面板与菜单栏图标绘制为 PNG。窗口从不显示。
    ///   --demo 使用虚构的会话（用量一律使用虚构数据）；--dark 深色；--expand 展开 workflow；--settings 绘制设置窗口；--usage 绘制用量窗口。
    /// 页面以 -panelPage、-settingsPage 指定；主题以 --theme=、--accent= 指定，文字大小以 --text= 指定。
    @MainActor
    static func render(to path: String, _ options: Set<String>) {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let dark = options.contains("--dark")
        let app = AppModel(demo: options.contains("--demo") ? DemoSessions.snapshot() : Scanner().scan(), expandAll: options.contains("--expand"))
        if let theme = options.first(where: { $0.hasPrefix("--theme=") }) { app.settings.value.appearance.theme = String(theme.dropFirst(8)) }
        if let accent = options.first(where: { $0.hasPrefix("--accent=") }) { app.settings.value.appearance.accent = String(accent.dropFirst(9)) }
        if let size = options.first(where: { $0.hasPrefix("--text=") }).flatMap({ AppSettings.TextSize(rawValue: String($0.dropFirst(7))) }) { app.settings.value.panel.fonts = size.fonts }
        if options.contains("--settings") {
            draw(Themed(settings: app.settings) { SettingsView(app: app) }.frame(width: Windows.Kind.settings.size.width, height: 1700), to: path, dark: dark)
        } else if options.contains("--usage") {
            draw(Themed(settings: app.settings) { UsageWindowView(store: app.usage, live: app.live, selection: options.contains("--session") ? DemoBackend.sessions[0].id : nil, openSettings: {}, openPricing: {}) }.frame(width: Windows.Kind.usage.size.width, height: Windows.Kind.usage.size.height), to: path, dark: dark)
        } else {
            draw(VStack(spacing: 0) {
                HStack { Spacer(); Image(nsImage: app.menu.image).padding(6) }.background(.quaternary)
                Themed(settings: app.settings) { PanelView(app: app, panel: app.panel, settings: app.settings) }
            }.fixedSize(), to: path, dark: dark)
        }
    }

    @MainActor
    private static func draw(_ content: some View, to path: String, dark: Bool) {
        let host = NSHostingView(rootView: content.background(Color(nsColor: .windowBackgroundColor)).environment(\.colorScheme, dark ? .dark : .light))
        let window = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: 480, height: 800), styleMask: .borderless, backing: .buffered, defer: true)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        // 查询为异步，内容高度也随之变化，多排几次。
        for _ in 0..<12 {
            host.setFrameSize(host.fittingSize)
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        }
        guard let bitmap = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return }
        host.cacheDisplay(in: host.bounds, to: bitmap)
        try? bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
    }
}
