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
            print(L("请求 \(result.requests)，每日合计 \(result.dailyRollups)，价格 \(result.pricing)，日志进度 \(result.syncedFiles)"))
            if let settings = CCSwitchSettings(path: CCSwitchSettings.file) {
                let current = UserDefaults.standard.data(forKey: UsageStore.key).flatMap { try? JSONDecoder().decode(UsageSettings.self, from: $0) } ?? UsageSettings()
                UserDefaults.standard.set(try JSONEncoder().encode(settings.merged(into: current)), forKey: UsageStore.key)
                print(L("已采用 CC Switch 的显示设置"))
            }
        } catch {
            print(L("导入失败：\(error.localizedDescription)"))
        }
    }

    /// --add-phone <文件夹> [分钟]：请正在运行的应用开启手机访问并准备添加手机，把证书与二维码存入该文件夹。二维码默认十分钟内有效。
    @MainActor
    static func addPhone(to folder: String, minutes: Int) {
        guard !InstanceLock.acquire() else { return print(L("Sessions Helper 没有运行，请先打开")) }
        let request = PhoneRequest.send(minutes: min(max(minutes, 1), 1440))
        guard let answer = request else { return print(L("没有收到应答，请重试")) }
        if let problem = answer.problem { return print(L("无法开启：\(problem)")) }
        NSApplication.shared.setActivationPolicy(.prohibited)
        let renderer = ImageRenderer(content: PhoneCard(answer: answer))
        renderer.scale = 2
        do {
            try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
            try answer.certificate.write(to: URL(fileURLWithPath: folder + "/Sessions Helper.cer"))
            guard let image = renderer.cgImage, let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else { return print(L("二维码绘制失败")) }
            try data.write(to: URL(fileURLWithPath: folder + "/添加手机.png")) // 不译
            print(L("已存入 \(folder)"))
            print(L("登记：\(answer.pairing)"))
        } catch { print(L("写入失败：\(error.localizedDescription)")) }
    }

    /// --render <文件>：把面板与菜单栏图标绘制为 PNG。窗口从不显示。
    ///   --demo 使用虚构的会话（用量一律使用虚构数据）；--dark 深色；--expand 展开 workflow；--window 绘制主窗口；--update 设置中显示有新版本。
    /// 页面以 -panelPage、-windowPage 指定；主题以 --theme=、--accent= 指定，文字大小以 --text= 指定，语言以 --language= 指定（zh-Hans、en）。
    @MainActor
    static func render(to path: String, _ options: Set<String>) {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let dark = options.contains("--dark")
        let language = options.first { $0.hasPrefix("--language=") }.flatMap { Language.Choice(rawValue: String($0.dropFirst(11))) } ?? .system
        let update = options.contains("--update") ? Release(version: "1.2.0", url: UpdateFeed.page, sha256: "", size: 0, notes: ["zh-Hans": ["新增一项功能，说明较长时在此换行，以便核对排版是否整齐，行首的圆点仍与第一行对齐。", "修正若干问题。"], "en": ["Adds a feature, described at some length so that the line wraps and the bullet can be checked against the first line of the text.", "Fixes several problems."]]) : nil // 不译
        let app = AppModel(demo: { options.contains("--demo") ? DemoSessions.snapshot() : Scanner().scan() }, expandAll: options.contains("--expand"), language: language, update: update)
        // 玻璃由系统合成，离屏绘制时画不出来
        app.settings.value.appearance.glass = false
        if let theme = options.first(where: { $0.hasPrefix("--theme=") }) { app.settings.value.appearance.theme = String(theme.dropFirst(8)) }
        if let accent = options.first(where: { $0.hasPrefix("--accent=") }) { app.settings.value.appearance.accent = String(accent.dropFirst(9)) }
        if let size = options.first(where: { $0.hasPrefix("--text=") }).flatMap({ AppSettings.TextSize(rawValue: String($0.dropFirst(7))) }) { app.settings.value.panel.fonts = size.fonts }
        if options.contains("--window") {
            if options.contains("--session") { app.navigation.open(.usage, session: DemoBackend.sessions[0].id) }
            draw(Themed(settings: app.settings, rebuilds: false) { MainWindow(app: app) }.frame(width: Windows.size.width, height: options.contains("--tall") ? 1900 : Windows.size.height), to: path, dark: dark)
        } else {
            draw(VStack(spacing: 0) {
                HStack { Spacer(); Image(nsImage: app.menu.image).padding(6) }.background(.quaternary)
                Themed(settings: app.settings, translucent: true) { PanelView(app: app, panel: app.panel, settings: app.settings) }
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
