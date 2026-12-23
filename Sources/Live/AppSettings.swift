import Foundation

/// 全部可自定义的选项（用量统计的选项见 UsageSettings）。
/// 逐项读取：缺少或无法识别的项采用默认值，不影响其他项，因此可以安全地导入旧版本或手工修改过的文件。
struct AppSettings: Codable, Equatable {
    // MARK: 手机访问

    /// Mac 上的通知何时同时发到手机
    enum PhoneNotify: String, Codable, CaseIterable {
        case always, away, off
        var title: String { self == .always ? L("始终") : self == .away ? L("仅在离开 Mac 时") : L("关闭", "状态") }
    }

    struct Phone: Codable, Equatable {
        /// 向局域网开放手机页面
        var enabled = false
        var port = 8443
        /// 登录后多少天内不需再次验证
        var loginDays = 30
        /// 允许已登录的手机修改设置
        var canChange = true
        /// 离开指屏幕已锁定，或五分钟没有键盘与鼠标操作
        var notify = PhoneNotify.always
    }

    // MARK: 外观

    enum AppearanceMode: String, Codable, CaseIterable {
        case system, light, dark
        var title: String { self == .system ? L("跟随系统") : self == .light ? L("浅色") : L("深色") }
    }

    struct Appearance: Codable, Equatable {
        /// 界面语言
        var language = Language.Choice.system
        var mode = AppearanceMode.system
        var theme = Theme.standard
        /// 强调色；nil 为采用主题自带的
        var accent: String?
        /// 自定义主题
        var themes: [Theme] = []
        /// 侧栏、顶栏与面板使用液态玻璃（macOS 26 及以上）
        var glass = true
        /// 玻璃之下底色的浓度（%）：越低越通透
        var tint = 45
        /// 工具图标，键为图标名称：builtin 为内置图标，其他为 base64 的图片；未列出的取自桌面应用，未安装时用内置图标
        var icons: [String: String] = [:]

        var all: [Theme] { Theme.builtIn + themes }
        var selected: Theme { all.first { $0.id == theme } ?? Theme.builtIn[0] }
        /// 应用强调色之后的主题
        var current: Theme {
            var result = selected
            if let accent, Colors.rgb(accent) != nil {
                result.light = result.light.accented(accent, dark: false)
                result.dark = result.dark.accented(accent, dark: true)
            }
            return result
        }
    }

    // MARK: 菜单栏

    enum MenuItem: String, Codable, CaseIterable, Identifiable {
        case waiting, sessions, agents, workflows, cpu, memory, gpu, todayCost, todayTokens

        var id: String { rawValue }
        var title: String {
            switch self {
            case .waiting: return L("等待处理的会话")
            case .sessions: return L("运行中的会话")
            case .agents: return L("运行中的代理")
            case .workflows: return L("运行中的 workflow")
            case .cpu: return L("会话占用的 CPU")
            case .memory: return L("会话占用的内存")
            case .gpu: return L("会话占用的 GPU")
            case .todayCost: return L("今日费用")
            case .todayTokens: return L("今日 Token")
            }
        }
        var symbol: String {
            switch self {
            case .waiting: return "exclamationmark.bubble.fill"
            case .sessions: return "bubble.left"
            case .agents: return "arrow.triangle.branch"
            case .workflows: return "square.stack.3d.up"
            case .cpu: return "cpu"
            case .memory: return "memorychip"
            case .gpu: return "cube"
            case .todayCost: return ""
            case .todayTokens: return "sum"
            }
        }
        var needsSampling: Bool { self == .cpu || self == .memory || self == .gpu }
        var needsUsage: Bool { self == .todayCost || self == .todayTokens }
    }

    enum MenuStyle: String, Codable, CaseIterable { case iconAndValue, valueOnly }

    struct MenuBar: Codable, Equatable {
        /// 显示的项目，按此顺序排列
        var items: [MenuItem] = [.waiting, .sessions, .agents]
        var style = MenuStyle.iconAndValue
        /// 数量为零的项目不显示；全部为零时保留一个图标
        var hideZero = true
        /// 自选的 SF Symbols 图标名称，键为项目；未列出的使用默认图标
        var symbols: [String: String] = [:]
    }

    // MARK: 面板

    enum Page: String, Codable, CaseIterable, Identifiable {
        case sessions, performance, usage
        var id: String { rawValue }
        var title: String {
            switch self {
            case .sessions: return L("会话")
            case .performance: return L("性能")
            case .usage: return L("用量")
            }
        }
        var symbol: String {
            switch self {
            case .sessions: return "bubble.left.and.bubble.right"
            case .performance: return "gauge.with.dots.needle.50percent"
            case .usage: return "chart.bar"
            }
        }
    }

    enum SessionOrder: String, Codable, CaseIterable {
        case state, name, agents, recent
        var title: String {
            switch self {
            case .state: return L("状态")
            case .name: return L("名称")
            case .agents: return L("代理数")
            case .recent: return L("最近变化")
            }
        }
    }

    /// 文字的字号（点）。只影响文字，以及随文字而定的列宽与行高；图标、面板与窗口的大小不变。
    struct Fonts: Codable, Hashable {
        /// 名称、数值列等
        var body = 15
        /// 标签、说明等
        var note = 13
        /// 合计一类的大号数字
        var figure = 20
    }

    /// 字号的快捷设置；各项另行修改后为“自定义”。
    enum TextSize: String, CaseIterable {
        case small, standard, large, huge
        var title: String { self == .small ? L("小") : self == .standard ? L("标准") : self == .large ? L("大") : L("特大") }
        var fonts: Fonts {
            switch self {
            case .small: return Fonts(body: 13, note: 11, figure: 17)
            case .standard: return Fonts()
            case .large: return Fonts(body: 17, note: 15, figure: 23)
            case .huge: return Fonts(body: 20, note: 17, figure: 27)
            }
        }
    }

    struct Panel: Codable, Equatable {
        var pages: [Page] = [.sessions, .performance, .usage]
        /// 打开面板时显示的页；nil 为上次所在的页
        var openingPage: Page?
        var width = 560
        var maximumHeight = 620
        var fonts = Fonts()
        var refreshSeconds = 2
    }

    struct Sessions: Codable, Equatable {
        var order = SessionOrder.state
        var showIdle = true
        var showSummary = true
        var showToday = true
        var showModel = true
        var showEffort = true
        var showTime = true
        var showTags = true
        var showCommands = true
        var showCloud = true
        var expandWorkflows = false
        /// 代理超过此时长没有新输出时标明（分钟）；0 为不标明
        var quietMinutes = 10
        var openOnClick = true
        /// 名称包含其中任一文字的会话不显示、不计数、不提醒
        var hidden: [String] = []
    }

    struct Tools: Codable, Equatable {
        var claude = true
        var codex = true
        var antigravity = true
        var gemini = true
        var grokbuild = true
        var opencode = true
        var pi = true
        var mcode = true
        var kimi = true
        var dsh = true
        var omp = true
        var copilot = true
        var workbuddy = true
        var codebuddy = true
        var zcode = true
        var qoder = true
        /// Claude Code 的数据目录；为空时使用默认位置。其他工具的目录由正在运行的进程得出，无需设置。
        var claudeFolder = ""

        /// 各工具的开关
        static func isOn(_ tool: Tool) -> WritableKeyPath<Tools, Bool> {
            switch tool {
            case .claude: return \.claude
            case .codex: return \.codex
            case .antigravity: return \.antigravity
            case .gemini: return \.gemini
            case .grokbuild: return \.grokbuild
            case .opencode: return \.opencode
            case .pi: return \.pi
            case .mcode: return \.mcode
            case .kimi: return \.kimi
            case .dsh: return \.dsh
            case .omp: return \.omp
            case .copilot: return \.copilot
            case .workbuddy: return \.workbuddy
            case .codebuddy: return \.codebuddy
            case .zcode: return \.zcode
            case .qoder: return \.qoder
            }
        }
    }

    // MARK: 提醒

    struct Alerts: Codable, Equatable {
        var question = true
        var permission = true
        /// 等待达到此时长才提醒（秒）
        var waitingDelay = 2
        /// 仍未处理时每隔多久再次提醒（分钟）；0 为不重复
        var repeatMinutes = 0
        var finished = true
        /// 运行达到此时长，结束时才提醒（分钟）；0 为不限
        var minimumRunMinutes = 1
        /// 回复与代理结束即视为结束，不等待后台命令
        var finishedIgnoresCommands = false
        var workflowFinished = false
        /// 代理因用量上限等请求错误停下时
        var limited = true
        /// 代理超过 sessions.quietMinutes 没有新输出时
        var quiet = false
        /// 对应应用在前台时不提醒
        var skipWhenFrontmost = false
        var waitingSound = "default"
        var finishedSound = "default"
        var performanceSound = "default"
        var quietHours = false
        /// 当日零点起的分钟数
        var quietFrom = 23 * 60
        var quietTo = 8 * 60
        /// 免打扰期间，内存告急与自动干预仍然通知
        var urgentInQuietHours = true
        /// 名称包含其中任一文字的会话不提醒
        var muted: [String] = []
    }

    // MARK: 性能

    /// 出现某种异常时的处理。
    enum Response: String, Codable, CaseIterable {
        case ignore, notify, lowerPriority, pause, terminate
        var title: String {
            switch self {
            case .ignore: return L("不处理")
            case .notify: return L("仅提醒")
            case .lowerPriority: return L("提醒并降低优先级")
            case .pause: return L("提醒并暂停")
            case .terminate: return L("提醒并结束进程")
            }
        }
        var intervenes: Bool { self == .lowerPriority || self == .pause || self == .terminate }
    }

    struct Watch: Codable, Equatable {
        /// 后台采样间隔（秒）
        var sampleSeconds = 10
        /// 性能页打开时的采样间隔（秒）
        var openSampleSeconds = 1

        // 持续增长
        var leak = Response.notify
        var leakGrowthMB = 1024
        /// 相对增幅（百分比），与上一项须同时满足
        var leakGrowthPercent = 50
        var leakMinutes = 5
        /// 仅在内存吃紧、超过上限，或预计在 leakExhaustMinutes 分钟内用尽时干预；为假则一经发现即干预
        var leakOnlyWhenTight = true
        var leakExhaustMinutes = 15

        // 残留进程
        var leftover = Response.notify
        var leftoverMinutes = 10
        var leftoverMB = 1024
        var leftoverOnlyWhenTight = true

        // 上限
        /// 全部会话合计的内存上限（GB）；0 为不限
        var totalLimitGB = 0
        /// 单个会话的内存上限（GB）；0 为不限
        var sessionLimitGB = 0
        /// 单个会话超过上限时，对其中占用最多的命令的处理
        var sessionLimit = Response.notify

        // 系统内存
        var shortage = Response.notify
        /// 系统内存告急时，占用不足此值的进程不处理（MB）
        var criticalMinimumMB = 4096

        // 处理器与图形处理器
        var cpu = Response.notify
        var cpuPercent = 85
        var cpuMinutes = 5
        var gpu = Response.ignore
        var gpuPercent = 90
        var gpuMinutes = 10

        // 限制
        /// 结束进程前先暂停并等待，其间可在通知中选择继续运行（秒）；0 为立即结束
        var graceSeconds = 10
        /// 半小时内自动暂停、结束的次数上限
        var maximumPauses = 5
        var maximumTerminations = 5
        /// 名称包含其中任一文字的进程不干预
        var protectedProcesses: [String] = []
        /// 名称包含其中任一文字的会话不干预
        var protectedSessions: [String] = []
        var logCount = 200

        func response(to cause: Watchdog.Cause) -> Response {
            switch cause {
            case .leak: return leak
            case .leftover: return leftover
            case .shortage: return shortage
            case .sessionLimit: return sessionLimit
            case .cpu: return cpu
            case .gpu: return gpu
            }
        }
    }

    // MARK: 备份

    enum BackupSchedule: String, Codable, CaseIterable {
        case off, hourly, daily, weekly
        var title: String {
            switch self {
            // 键中的空插入用以区别于按钮的“关闭”（Close）
            case .off: return L("关闭", "状态")
            case .hourly: return L("每小时")
            case .daily: return L("每天")
            case .weekly: return L("每周")
            }
        }
        var interval: TimeInterval? {
            switch self {
            case .off: return nil
            case .hourly: return 3600
            case .daily: return 86400
            case .weekly: return 604_800
            }
        }
    }

    struct Backups: Codable, Equatable {
        var schedule = BackupSchedule.off
        /// 存放位置；为空时为 iCloud 云盘中的 SessionHelper 文件夹
        var folder = ""
        var keep = 10
        var settings = true
        var usage = true
        var history = true
    }

    /// 干预程度的快捷设置；各项另行修改后为“自定义”。
    enum Preset: String, CaseIterable {
        case notify, pause, full

        var title: String {
            switch self {
            case .notify: return L("仅提醒")
            case .pause: return L("自动暂停")
            case .full: return L("全自动")
            }
        }

        func apply(to watch: inout Watch) {
            switch self {
            case .notify: (watch.leak, watch.leftover, watch.sessionLimit, watch.shortage, watch.cpu) = (.notify, .notify, .notify, .notify, .notify)
            case .pause: (watch.leak, watch.leftover, watch.sessionLimit, watch.shortage, watch.cpu) = (.pause, .notify, .pause, .pause, .lowerPriority)
            case .full: (watch.leak, watch.leftover, watch.sessionLimit, watch.shortage, watch.cpu) = (.pause, .terminate, .pause, .terminate, .lowerPriority)
            }
        }

        static func current(_ watch: Watch) -> Preset? {
            allCases.first { preset in
                var copy = watch
                preset.apply(to: &copy)
                return copy == watch
            }
        }
    }

    var appearance = Appearance()
    var menuBar = MenuBar()
    var panel = Panel()
    var sessions = Sessions()
    var tools = Tools()
    var alerts = Alerts()
    var watch = Watch()
    var backups = Backups()
    var phone = Phone()

    init() {}
}

extension AppSettings {
    /// 导入的设置可能来自另一台电脑或其他系统，其中的文件夹在本机未必存在：数据文件夹改用默认位置，否则会话一个也找不到；备份文件夹仍用现在的。
    /// 与现在相同的不必核对，所在的磁盘可能只是没有接上。返回须告知用户的各项。
    mutating func adapt(replacing present: AppSettings) -> [String] {
        func isMissing(_ folder: String, _ current: String) -> Bool {
            let path = (folder as NSString).expandingTildeInPath
            var isFolder: ObjCBool = false
            return !folder.isEmpty && folder != current && !(path.hasPrefix("/") && FileManager.default.fileExists(atPath: path, isDirectory: &isFolder) && isFolder.boolValue)
        }
        var notes: [String] = []
        if isMissing(tools.claudeFolder, present.tools.claudeFolder) {
            notes.append(L("Claude Code 的数据文件夹“\(tools.claudeFolder)”在本机不存在，已改用默认位置"))
            tools.claudeFolder = ""
        }
        if isMissing(backups.folder, present.backups.folder) {
            notes.append(L("备份文件夹“\(backups.folder)”在本机不存在，仍用现在的位置"))
            backups.folder = present.backups.folder
        }
        return notes
    }

    /// 以默认值为底，逐项覆盖；类型不符或取值不在范围内的项保留默认值。
    static func merge(_ data: Data) -> AppSettings? {
        guard var given = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let base = (try? JSONSerialization.jsonObject(with: JSONEncoder().encode(AppSettings()))) as? [String: Any] else { return nil }
        var current = base
        var result = AppSettings()
        // 早先的版本以“文字大小”统一缩放，面板默认宽度也较窄。
        if var panel = given["panel"] as? [String: Any], panel["fonts"] == nil, let size = (panel["textSize"] as? String).flatMap(TextSize.init) {
            panel["fonts"] = ["body": size.fonts.body, "note": size.fonts.note, "figure": size.fonts.figure]
            if panel["width"] as? Int == 480 { panel["width"] = AppSettings().panel.width }
            given["panel"] = panel
        }
        for (section, value) in given {
            guard let entries = value as? [String: Any], let existing = current[section] as? [String: Any] else { continue }
            for (key, given) in entries {
                // 列表逐个元素读取：一个元素无法识别时，其余的仍然保留。
                let entry = section == "appearance" && key == "themes" ? Self.themes(given) : key == "items" || key == "pages" ? Self.known(given, key)
                    : key == "icons" || key == "symbols" ? (given as? [String: Any])?.compactMapValues { $0 as? String } ?? given : given
                var section_ = current[section] as? [String: Any] ?? existing
                section_[key] = entry
                var attempt = current
                attempt[section] = section_
                if let data = try? JSONSerialization.data(withJSONObject: attempt), let decoded = try? JSONDecoder().decode(AppSettings.self, from: data) {
                    current = attempt
                    result = decoded
                }
            }
        }
        result.clamp()
        return result
    }

    /// 缺少的颜色取自默认主题。
    private static func themes(_ given: Any) -> Any {
        guard let list = given as? [Any], let base = (try? JSONSerialization.jsonObject(with: JSONEncoder().encode(Theme.builtIn[0]))) as? [String: Any] else { return given }
        return list.compactMap { element -> [String: Any]? in
            guard let theme = element as? [String: Any], theme["id"] is String, theme["name"] is String else { return nil }
            var whole = base.merging(theme) { $1 }
            for side in ["light", "dark"] {
                let colors = (theme[side] as? [String: Any] ?? [:]).filter { ($0.value as? String).map { Colors.components($0) != nil } ?? false }
                whole[side] = (base[side] as? [String: Any] ?? [:]).merging(colors) { $1 }
            }
            if !(whole["corner"] is Int) { whole["corner"] = base["corner"] }
            return whole
        }
    }

    private static func known(_ given: Any, _ key: String) -> Any {
        guard let list = given as? [Any] else { return given }
        return list.compactMap { $0 as? String }.filter { key == "items" ? MenuItem(rawValue: $0) != nil : Page(rawValue: $0) != nil }
    }

    /// 将数值限制在合理范围内。
    mutating func clamp() {
        func limit(_ value: inout Int, _ range: ClosedRange<Int>) { value = min(max(value, range.lowerBound), range.upperBound) }
        limit(&panel.width, 420...1200)
        limit(&appearance.tint, 0...100)
        limit(&phone.port, 1024...65534)
        limit(&phone.loginDays, 1...365)
        limit(&panel.fonts.body, 11...26)
        limit(&panel.fonts.note, 10...24)
        limit(&panel.fonts.figure, 13...40)
        limit(&panel.maximumHeight, 240...1600)
        limit(&panel.refreshSeconds, 1...60)
        limit(&sessions.quietMinutes, 0...1440)
        limit(&alerts.waitingDelay, 0...600)
        limit(&alerts.repeatMinutes, 0...1440)
        limit(&alerts.minimumRunMinutes, 0...1440)
        limit(&alerts.quietFrom, 0...1439)
        limit(&alerts.quietTo, 0...1439)
        limit(&watch.sampleSeconds, 1...300)
        limit(&watch.openSampleSeconds, 1...60)
        limit(&watch.leakGrowthMB, 64...1_048_576)
        limit(&watch.leakGrowthPercent, 0...1000)
        limit(&watch.leakMinutes, 1...240)
        limit(&watch.leakExhaustMinutes, 1...1440)
        limit(&watch.leftoverMinutes, 1...1440)
        limit(&watch.leftoverMB, 16...1_048_576)
        limit(&watch.totalLimitGB, 0...2048)
        limit(&watch.sessionLimitGB, 0...2048)
        limit(&watch.criticalMinimumMB, 64...1_048_576)
        limit(&watch.cpuPercent, 10...100)
        limit(&watch.cpuMinutes, 1...240)
        limit(&watch.gpuPercent, 10...100)
        limit(&watch.gpuMinutes, 1...240)
        limit(&watch.graceSeconds, 0...300)
        limit(&watch.maximumPauses, 0...100)
        limit(&watch.maximumTerminations, 0...100)
        limit(&watch.logCount, 10...10_000)
        limit(&backups.keep, 1...365)
        menuBar.items = menuBar.items.unique()
        panel.pages = panel.pages.unique()
        if panel.pages.isEmpty { panel.pages = [.sessions] }
    }

    static func matches(_ name: String, _ patterns: [String]) -> Bool {
        patterns.contains { !$0.trimmingCharacters(in: .whitespaces).isEmpty && name.localizedCaseInsensitiveContains($0.trimmingCharacters(in: .whitespaces)) }
    }

    /// 是否处于免打扰时段；起止时间可以跨越零点。
    static func inQuietHours(_ alerts: Alerts, at date: Date, calendar: Calendar = .current) -> Bool {
        guard alerts.quietHours, alerts.quietFrom != alerts.quietTo else { return false }
        let c = calendar.dateComponents([.hour, .minute], from: date)
        let minute = (c.hour ?? 0) * 60 + (c.minute ?? 0)
        return alerts.quietFrom < alerts.quietTo ? minute >= alerts.quietFrom && minute < alerts.quietTo : minute >= alerts.quietFrom || minute < alerts.quietTo
    }
}

extension Array where Element: Hashable {
    /// 去除重复，保留先出现的。
    func unique() -> [Element] {
        var seen: Set<Element> = []
        return filter { seen.insert($0).inserted }
    }
}
