import AppKit

/// 手机上的设置页：把各项设置列为可直接绘制的清单，并按清单核对、写回所作的更改。
///
/// 清单之外的一律不接受。不提供的有：手机访问自身的设置（以免手机把自己锁在外面）、文件夹位置，以及恢复备份、重建用量等操作。
@MainActor
struct PhoneForm {
    let settings: SettingsStore
    let usage: UsageStore

    enum Kind {
        case toggle
        case number(ClosedRange<Int>, step: Int = 1, unit: String, zero: String? = nil)
        case choice([(value: String, title: String)])
        /// 1 美元折合多少，可带小数
        case rate(unit: String)
        /// 可选择、可调整顺序的项目
        case order([(value: String, title: String)], minimum: Int = 0, maximum: Int? = nil)
        /// 每行一个的名称
        case names
        /// 当日零点起的分钟数
        case time
        /// 颜色；空为采用 fallback
        case color(fallback: String)
        case theme
        /// 工具图标：app、builtin、custom，或图片的 data: 地址
        case icon(String)
    }

    struct Item {
        var path: String
        var title: String
        var note: String?
        var kind: Kind
        var value: Any
        var enabled = true
        /// nil 为按路径写入；另有含义的项自行处理
        var write: ((Any) -> Bool)?
    }

    struct Group { var title: String?; var note: String?; var items: [Item] }
    struct Section { var id: String; var title: String; var summary: String; var groups: [Group] }

    // MARK: 清单

    func sections() -> [Section] {
        let value = settings.value, plain = Self.object(value)
        func at(_ path: String) -> Any { Self.find(plain, path) ?? NSNull() }
        func toggle(_ path: String, _ title: String, _ note: String? = nil, if enabled: Bool = true) -> Item { Item(path: path, title: title, note: note, kind: .toggle, value: at(path), enabled: enabled) }
        func number(_ path: String, _ title: String, _ range: ClosedRange<Int>, step: Int = 1, _ unit: String, zero: String? = nil, note: String? = nil, if enabled: Bool = true) -> Item {
            Item(path: path, title: title, note: note, kind: .number(range, step: step, unit: unit, zero: zero), value: at(path), enabled: enabled)
        }
        func choice<T: RawRepresentable>(_ path: String, _ title: String, _ options: [T], _ name: (T) -> String, note: String? = nil, if enabled: Bool = true) -> Item where T.RawValue == String {
            Item(path: path, title: title, note: note, kind: .choice(options.map { ($0.rawValue, name($0)) }), value: at(path), enabled: enabled)
        }
        func names(_ path: String, _ title: String, _ note: String) -> Item { Item(path: path, title: title, note: note, kind: .names, value: at(path)) }
        func sound(_ path: String, _ title: String = L("提示音")) -> Item {
            Item(path: path, title: title, kind: .choice([("default", L("系统默认")), ("", L("无"))] + Notifier.systemSounds.map { ($0, $0) }), value: at(path))
        }
        func response(_ path: String, _ options: [AppSettings.Response], _ title: String = L("处理方式"), if enabled: Bool = true) -> Item { choice(path, title, options, \.title, if: enabled) }

        let look = value.appearance, bar = value.menuBar, panel = value.panel, sessions = value.sessions, alerts = value.alerts, watch = value.watch, backups = value.backups, stats = usage.settings
        let device = PhoneAccess.device
        let glass: Bool = { if #available(macOS 26, *) { return true } else { return false } }()

        let appearance = Section(id: "appearance", title: L("外观"), summary: L("\(look.selected.title)，\(look.mode.title)"), groups: [
            Group(items: [choice("appearance.language", L("语言"), Language.Choice.allCases, \.title), choice("appearance.mode", L("明暗"), AppSettings.AppearanceMode.allCases, \.title)] + (glass ? [
                toggle("appearance.glass", L("\(device) 上使用液态玻璃")),
                number("appearance.tint", L("玻璃的底色浓度"), 0...100, step: 5, "%", note: L("数值越低越通透，越高文字越清晰。"), if: look.glass),
            ] : [])),
            Group(title: L("主题"), note: L("手机页面与 \(device) 使用同一主题。新建与修改自定义主题须在 \(device) 上进行。"), items: [
                Item(path: "appearance.theme", title: L("主题"), kind: .theme, value: look.selected.id),
                Item(path: "appearance.accent", title: L("强调色"), kind: .color(fallback: look.selected.light.accent), value: look.accent as Any? ?? NSNull()),
            ]),
            Group(title: L("工具图标"), items: CoreSource.listed().map { tool in
                let key = ToolIcons.key(tool.rawValue), current = look.icons[key]
                return Item(path: "appearance.icons.\(key)", title: tool.name, kind: .icon(key), value: current == nil ? "app" : current == ToolIcons.builtIn ? ToolIcons.builtIn : "custom") { setIcon(key, $0) }
            }),
        ])

        let menuBar = Section(id: "menuBar", title: L("菜单栏"), summary: bar.items.isEmpty ? L("未显示项目") : L("显示 \(bar.items.count) 项"), groups: [
            Group(title: L("显示的项目与顺序"), note: L("“等待处理的会话”仅在有会话等待时出现。"), items: [
                Item(path: "menuBar.items", title: L("项目"), kind: .order(AppSettings.MenuItem.allCases.map { ($0.rawValue, $0.title) }), value: at("menuBar.items")),
            ]),
            Group(items: [
                choice("menuBar.style", L("样式"), AppSettings.MenuStyle.allCases) { $0 == .iconAndValue ? L("图标与数值") : L("仅数值") },
                toggle("menuBar.hideZero", L("数量为零时隐藏该项目")),
            ]),
        ])

        let size = AppSettings.TextSize.allCases.first { $0.fonts == panel.fonts }
        let panelPage = Section(id: "panel", title: L("面板"), summary: L("文字\(size?.title ?? L("自定义"))，每 \(panel.refreshSeconds) 秒刷新"), groups: [
            Group(title: L("显示的页面与顺序"), items: [
                Item(path: "panel.pages", title: L("页面"), kind: .order(AppSettings.Page.allCases.map { ($0.rawValue, $0.title) }, minimum: 1), value: at("panel.pages")),
                Item(path: "panel.openingPage", title: L("打开面板时显示"), kind: .choice([("", L("上次所在的页面"))] + panel.pages.map { ($0.rawValue, $0.title) }), value: panel.openingPage.flatMap { panel.pages.contains($0) ? $0.rawValue : nil } ?? "") {
                    guard let text = $0 as? String else { return false }
                    settings.value.panel.openingPage = AppSettings.Page(rawValue: text)
                    return true
                },
            ]),
            Group(items: [toggle("sessions.showToday", L("标题旁显示今日用量"))]),
            Group(title: L("文字"), items: [
                Item(path: "panel.textSize", title: L("文字大小"), kind: .choice(AppSettings.TextSize.allCases.map { ($0.rawValue, $0.title) } + (size == nil ? [("custom", L("自定义"))] : [])), value: size?.rawValue ?? "custom") {
                    guard let next = ($0 as? String).flatMap(AppSettings.TextSize.init) else { return ($0 as? String) == "custom" }
                    settings.value.panel.fonts = next.fonts
                    return true
                },
                number("panel.fonts.body", L("正文"), 11...26, L("点")), number("panel.fonts.note", L("标签与说明"), 10...24, L("点")), number("panel.fonts.figure", L("合计数值"), 13...40, L("点")),
            ]),
            Group(title: L("尺寸与刷新"), items: [
                number("panel.width", L("面板宽度"), 420...1200, step: 20, L("点")), number("panel.maximumHeight", L("列表最大高度"), 240...1600, step: 40, L("点")), number("panel.refreshSeconds", L("会话刷新间隔"), 1...60, L("秒")),
            ]),
        ])

        let sessionPage = Section(id: "sessions", title: L("会话"), summary: sessions.showIdle ? L("按\(sessions.order.title)排序") : L("按\(sessions.order.title)排序，不显示空闲"), groups: [
            Group(title: L("列表"), items: [
                choice("sessions.order", L("排序依据"), AppSettings.SessionOrder.allCases, \.title),
                toggle("sessions.showIdle", L("显示空闲的会话")), toggle("sessions.expandWorkflows", L("默认展开 workflow")), toggle("sessions.openOnClick", L("点按会话时在对应应用中打开")),
                number("sessions.quietMinutes", L("标明没有新输出的代理"), 0...1440, L("分钟"), zero: L("不标明"), note: L("超过此时长没有新输出时标明。")),
            ]),
            Group(title: L("显示的内容"), items: [
                toggle("sessions.showSummary", L("代理合计")), toggle("sessions.showModel", L("模型")), toggle("sessions.showEffort", L("effort")), toggle("sessions.showTime", L("时长与状态")),
                toggle("sessions.showTags", L("Ultracode 与工具标签")), toggle("sessions.showCommands", L("后台命令数")), toggle("sessions.showCloud", L("派出的云端会话")),
            ]),
            Group(items: [names("sessions.hidden", L("隐藏的会话"), L("每行一个。名称包含所填文字的会话不显示、不计数，也不提醒。"))]),
            Group(title: L("工具"), items: [toggle("tools.claude", Tool.claude.name), toggle("tools.codex", Tool.codex.name), toggle("tools.antigravity", Tool.antigravity.name)] + CoreSource.found().map { toggle("tools.\($0.rawValue)", $0.name) }),
        ])

        let kinds = [(alerts.question, L("提问")), (alerts.permission, L("授权")), (alerts.finished, L("运行结束")), (alerts.workflowFinished, L("workflow 结束")), (alerts.limited, L("受限")), (alerts.quiet, L("无输出"))].filter(\.0).map(\.1)
        let alertPage = Section(id: "alerts", title: L("提醒"), summary: kinds.isEmpty ? L("已全部关闭") : kinds.joined(separator: L("、")), groups: [
            Group(title: L("需要操作"), items: [
                toggle("alerts.question", L("会话提问时")), toggle("alerts.permission", L("会话请求授权时")),
                number("alerts.waitingDelay", L("等待多久后提醒"), 0...600, L("秒"), zero: L("立即")), number("alerts.repeatMinutes", L("未处理时再次提醒"), 0...1440, L("分钟"), zero: L("不重复")),
                sound("alerts.waitingSound"),
            ]),
            Group(title: L("运行情况"), items: [
                toggle("alerts.finished", L("会话运行结束时"), L("回复、代理与后台命令全部结束。正在监听端口的服务不计在内。")),
                toggle("alerts.finishedIgnoresCommands", L("回复结束即提醒，不等待后台命令"), if: alerts.finished),
                number("alerts.minimumRunMinutes", L("运行多久以上才提醒"), 0...1440, L("分钟"), zero: L("不限"), if: alerts.finished),
                toggle("alerts.workflowFinished", L("workflow 结束时")), toggle("alerts.limited", L("代理受限停下时"), L("多为达到用量上限。")),
                toggle("alerts.quiet", L("代理长时间没有新输出时"), sessions.quietMinutes == 0 ? L("“会话”页设为不标明，因此不会提醒。") : L("时长在“会话”页设定，目前为 \(sessions.quietMinutes) 分钟。"), if: sessions.quietMinutes > 0),
                sound("alerts.finishedSound"),
            ]),
            Group(items: [sound("alerts.performanceSound", L("性能预警与干预的提示音"))]),
            Group(title: L("免打扰"), items: [
                toggle("alerts.skipWhenFrontmost", L("对应应用在前台时不提醒")), toggle("alerts.quietHours", L("按时段免打扰")),
            ] + (alerts.quietHours ? [
                Item(path: "alerts.quietFrom", title: L("开始"), kind: .time, value: alerts.quietFrom), Item(path: "alerts.quietTo", title: L("结束"), kind: .time, value: alerts.quietTo),
                toggle("alerts.urgentInQuietHours", L("内存告急与自动干预仍然通知")),
            ] : []) + [names("alerts.muted", L("静音的会话"), L("每行一个。名称包含所填文字的会话不发出提醒。"))]),
        ])

        let preset = AppSettings.Preset.current(watch), act: [AppSettings.Response] = [.ignore, .notify, .pause, .terminate], busy: [AppSettings.Response] = [.ignore, .notify, .lowerPriority, .pause, .terminate]
        let watchPage = Section(id: "watch", title: L("性能与干预"), summary: watch.totalLimitGB > 0 ? L("\(preset?.title ?? L("自定义"))，上限 \(watch.totalLimitGB) GB") : preset?.title ?? L("自定义"), groups: [
            Group(note: L("会改写以下各项的处理方式；也可逐项调整。结束进程会丢失其未保存的结果。"), items: [
                Item(path: "watch.preset", title: L("自动干预"), kind: .choice(AppSettings.Preset.allCases.map { ("\($0)", $0.title) } + (preset == nil ? [("custom", L("自定义"))] : [])), value: preset.map { "\($0)" } ?? "custom") { next in
                    guard let text = next as? String else { return false }
                    guard let preset = AppSettings.Preset.allCases.first(where: { "\($0)" == text }) else { return text == "custom" }
                    preset.apply(to: &settings.value.watch)
                    return true
                },
            ]),
            Group(title: L("内存持续增长（疑似泄漏）"), items: [
                response("watch.leak", act),
                number("watch.leakMinutes", L("观察时长"), 1...240, L("分钟"), if: watch.leak != .ignore), number("watch.leakGrowthMB", L("增长超过"), 64...1_048_576, step: 256, "MB", if: watch.leak != .ignore),
                number("watch.leakGrowthPercent", L("且增幅超过"), 0...1000, step: 10, "%", if: watch.leak != .ignore),
                toggle("watch.leakOnlyWhenTight", L("仅在必要时干预"), L("系统内存吃紧、超过上限，或即将用尽时才干预；关闭后，一经发现即干预。"), if: watch.leak != .ignore),
            ] + (watch.leakOnlyWhenTight ? [number("watch.leakExhaustMinutes", L("预计多久内用尽时视为必要"), 1...1440, L("分钟"), if: watch.leak != .ignore)] : [])),
            Group(title: L("残留进程"), items: [
                response("watch.leftover", act),
                number("watch.leftoverMinutes", L("闲置超过"), 1...1440, L("分钟"), note: L("父进程已退出，且几乎不占用 CPU 与 GPU。正在监听端口的服务除外。"), if: watch.leftover != .ignore),
                number("watch.leftoverMB", L("同名进程合计占用超过"), 16...1_048_576, step: 256, "MB", if: watch.leftover != .ignore),
                toggle("watch.leftoverOnlyWhenTight", L("仅在内存吃紧或超过上限时干预"), if: watch.leftover != .ignore),
            ]),
            Group(title: L("内存上限"), note: L("本机内存为 \(ProcessInfo.processInfo.physicalMemory >> 30) GB。合计超过上限时，按上面两节的设置处理残留进程与持续增长的进程。"), items: [
                number("watch.totalLimitGB", L("全部会话合计"), 0...2048, "GB", zero: L("不限")), number("watch.sessionLimitGB", L("单个会话"), 0...2048, "GB", zero: L("不限")),
                response("watch.sessionLimit", [.notify, .pause, .terminate], L("单个会话超过上限时"), if: watch.sessionLimitGB > 0),
            ]),
            Group(title: L("系统内存告急"), items: [
                response("watch.shortage", act), number("watch.criticalMinimumMB", L("只处理占用超过此值的进程"), 64...1_048_576, step: 512, "MB", if: watch.shortage.intervenes),
            ]),
            Group(title: L("处理器持续占满"), items: [
                response("watch.cpu", busy), number("watch.cpuPercent", L("会话占用全部核心的比例超过"), 10...100, step: 5, "%", if: watch.cpu != .ignore), number("watch.cpuMinutes", L("持续"), 1...240, L("分钟"), if: watch.cpu != .ignore),
            ]),
            Group(title: L("图形处理器持续占满"), items: [
                response("watch.gpu", busy), number("watch.gpuPercent", L("占用超过"), 10...100, step: 5, "%", if: watch.gpu != .ignore), number("watch.gpuMinutes", L("持续"), 1...240, L("分钟"), if: watch.gpu != .ignore),
            ]),
            Group(title: L("限制与例外"), items: [
                number("watch.graceSeconds", L("结束前的等待时间"), 0...300, step: 5, L("秒"), zero: L("立即"), note: L("其间进程处于暂停状态，可选择继续运行。")),
                number("watch.maximumPauses", L("半小时内最多暂停"), 0...100, L("次")), number("watch.maximumTerminations", L("半小时内最多结束"), 0...100, L("次")),
                names("watch.protectedProcesses", L("不干预的进程"), L("每行一个。名称包含所填文字的进程只提醒、不干预。")), names("watch.protectedSessions", L("不干预的会话"), L("每行一个。名称包含所填文字的会话只提醒、不干预。")),
            ]),
            Group(title: L("采样与记录"), items: [
                number("watch.sampleSeconds", L("采样间隔"), 1...300, L("秒")), number("watch.openSampleSeconds", L("性能页打开时的采样间隔"), 1...60, L("秒")), number("watch.logCount", L("性能页保留的干预记录"), 10...10_000, step: 10, L("条", "记录")),
            ]),
        ])

        func setUsage<T>(_ path: WritableKeyPath<UsageSettings, T>, _ read: @escaping (Any) -> T?) -> (Any) -> Bool {
            { given in
                guard let next = read(given) else { return false }
                usage.settings[keyPath: path] = next
                return true
            }
        }
        func usageNumber(_ name: String, _ title: String, _ path: WritableKeyPath<UsageSettings, Int>, _ range: ClosedRange<Int>, step: Int, _ unit: String, note: String? = nil) -> Item {
            Item(path: "usage.\(name)", title: title, note: note, kind: .number(range, step: step, unit: unit), value: stats[keyPath: path], write: setUsage(path) { $0 as? Int })
        }
        let usagePage = Section(id: "usage", title: L("用量"), summary: L("\(stats.currency.rawValue)，明细保留 \(stats.retainDays) 天"), groups: [
            Group(title: L("数据来源"), items: [Item(path: "usage.autoSync", title: L("自动扫描会话日志"), kind: .toggle, value: stats.autoSync, write: setUsage(\.autoSync) { $0 as? Bool })]
                + (stats.autoSync ? [usageNumber("refreshInterval", L("用量窗口打开时的扫描间隔"), \.refreshInterval, 5...3600, step: 5, L("秒")), usageNumber("backgroundMinutes", L("其他时候的扫描间隔"), \.backgroundMinutes, 1...1440, step: 5, L("分钟"))] : [])
                + [usageNumber("retainDays", L("请求明细保留"), \.retainDays, 1...3650, step: 10, L("天"), note: L("更早的请求只保留每日合计，费用与用量统计不受影响。缩短后，较早的明细随即清除。"))]),
            Group(title: L("显示"), items: [
                Item(path: "usage.currency", title: L("币种"), kind: .choice(DisplayCurrency.allCases.map { ($0.rawValue, $0.settingLabel) }), value: stats.currency.rawValue, write: setUsage(\.currency) { ($0 as? String).flatMap(DisplayCurrency.init) }),
                Item(path: "usage.rateSource", title: L("汇率来源"), kind: .choice(RateSource.allCases.map { ($0.rawValue, $0.settingLabel) }), value: stats.rateSource.rawValue, enabled: stats.currency != .USD, write: setUsage(\.rateSource) { ($0 as? String).flatMap(RateSource.init) }),
            ] + (stats.currency != .USD && stats.rateSource == .manual ? [
                Item(path: "usage.rate", title: L("1 美元折合"), kind: .rate(unit: stats.currency.rawValue), value: stats.rate(for: stats.currency)) {
                    guard let next = $0 as? Double else { return false }
                    usage.settings.exchangeRates[usage.settings.currency.rawValue] = next
                    return true
                },
            ] : []) + [
                Item(path: "usage.todayItems", title: L("面板今日用量"), note: L("显示在菜单栏面板的标题旁，最多选择 \(TodayItem.limit) 项；全部取消时不显示。"), kind: .order(TodayItem.allCases.map { ($0.rawValue, $0.settingLabel) }, maximum: TodayItem.limit), value: stats.todayItems.map(\.rawValue), write: setUsage(\.todayItems) { ($0 as? [String])?.compactMap(TodayItem.init) }),
                Item(path: "usage.trendChart", title: L("趋势图样式"), kind: .choice(TrendChartType.allCases.map { ($0.rawValue, $0.settingLabel) }), value: stats.trendChart.rawValue, write: setUsage(\.trendChart) { ($0 as? String).flatMap(TrendChartType.init) }),
            ]),
        ])

        let backupPage = Section(id: "backups", title: L("备份"), summary: backups.schedule == .off ? L("未开启自动备份") : backups.schedule.title, groups: [
            Group(items: [choice("backups.schedule", L("自动备份"), AppSettings.BackupSchedule.allCases, \.title), number("backups.keep", L("保留最近"), 1...365, L("份"), note: L("更早的备份将被删除，仅限本机建立的。"))]),
            Group(title: L("备份的内容"), items: [toggle("backups.settings", L("设置")), toggle("backups.usage", L("用量数据与模型定价")), toggle("backups.history", L("干预记录"))]),
        ])
        return [appearance, menuBar, panelPage, sessionPage, alertPage, watchPage, usagePage, backupPage]
    }

    func json() -> [String: Any] {
        ["canChange": settings.value.phone.canChange, "sections": sections().map { section in
            ["id": section.id, "title": section.title, "summary": section.summary, "groups": section.groups.map { group in
                ["title": group.title as Any? ?? NSNull(), "note": group.note as Any? ?? NSNull(), "items": group.items.map(describe)] as [String: Any]
            }] as [String: Any]
        }]
    }

    private func describe(_ item: Item) -> [String: Any] {
        var result: [String: Any] = ["path": item.path, "title": item.title, "value": item.value, "enabled": item.enabled]
        result["note"] = item.note
        func list(_ options: [(value: String, title: String)]) -> [[String: String]] { options.map { ["value": $0.value, "title": $0.title] } }
        switch item.kind {
        case .toggle: result["kind"] = "toggle"
        case .number(let range, let step, let unit, let zero):
            result.merge(["kind": "number", "min": range.lowerBound, "max": range.upperBound, "step": step, "unit": unitLabel(unit, item.value as? Int ?? 0)]) { $1 }
            result["zero"] = zero
        case .choice(let options): result.merge(["kind": "choice", "options": list(options)]) { $1 }
        case .rate(let unit): result.merge(["kind": "rate", "unit": unit]) { $1 }
        case .order(let options, let minimum, let maximum):
            result.merge(["kind": "order", "options": list(options), "minimum": minimum]) { $1 }
            result["maximum"] = maximum
        case .names: result["kind"] = "names"
        case .time: result["kind"] = "time"
        case .color(let fallback): result.merge(["kind": "color", "fallback": fallback]) { $1 }
        case .icon(let key):
            result.merge(["kind": "icon", "tool": key, "look": ToolIcons.look(key, settings.value.appearance.icons), "options": list([("app", ToolIcons.hasDesktopApp(key) ? L("桌面应用的图标") : L("桌面应用（未安装）")), (ToolIcons.builtIn, L("内置图标")), ("custom", L("自选图片"))])]) { $1 }
        case .theme:
            func side(_ p: Palette) -> [String: String] { ["ground": p.ground, "surface": p.surface, "text": p.text, "secondary": p.secondary, "accent": p.accent].mapValues(Self.css) }
            result.merge(["kind": "theme", "options": settings.value.appearance.all.map { ["value": $0.id, "title": $0.title, "light": side($0.light), "dark": side($0.dark)] as [String: Any] }]) { $1 }
        }
        return result
    }

    /// 主题可自由填写，交给网页之前一律重新生成
    private static func css(_ hex: String) -> String {
        let c = Colors.components(hex) ?? (0.5, 0.5, 0.5, 1)
        return Colors.hex((c.r, c.g, c.b), alpha: c.a)
    }

    // MARK: 写回

    enum Problem: LocalizedError {
        case locked, unknown, disabled, value
        var errorDescription: String? {
            switch self {
            case .locked: return L("\(PhoneAccess.device) 上已关闭“允许手机修改设置”")
            case .unknown: return L("没有此项设置，请刷新页面后再试")
            case .disabled: return L("此项目前不可更改")
            case .value: return L("填写的内容无效")
            }
        }
    }

    func change(_ path: String, to given: Any) throws {
        guard settings.value.phone.canChange else { throw Problem.locked }
        guard let item = sections().flatMap(\.groups).flatMap(\.items).first(where: { $0.path == path }) else { throw Problem.unknown }
        guard item.enabled else { throw Problem.disabled }
        guard let value = Self.accept(given, item.kind, settings.value.appearance) else { throw Problem.value }
        if let write = item.write {
            guard write(value) else { throw Problem.value }
            return
        }
        var plain = Self.object(settings.value)
        guard Self.set(&plain, path.split(separator: ".").map(String.init)[...], value), let data = try? JSONSerialization.data(withJSONObject: plain), var next = try? JSONDecoder().decode(AppSettings.self, from: data) else { throw Problem.value }
        next.clamp()
        settings.value = next
    }

    /// 核对类型与取值；返回可写入的值。JSON 中的真假与数字须分清，不互相代替。
    private static func accept(_ given: Any, _ kind: Kind, _ appearance: AppSettings.Appearance) -> Any? {
        let number = given as? NSNumber, isBool = number.map { CFGetTypeID($0) == CFBooleanGetTypeID() } ?? false
        func integer(_ range: ClosedRange<Int>) -> Int? {
            guard let number, !isBool, number.doubleValue == number.doubleValue.rounded(), range.contains(Int(clamping: number.int64Value)), abs(number.doubleValue) < 1e15 else { return nil }
            return number.intValue
        }
        switch kind {
        case .toggle: return isBool ? number?.boolValue : nil
        case .number(let range, _, _, _): return integer(range)
        case .time: return integer(0...1439)
        case .choice(let options): return (given as? String).flatMap { text in options.contains { $0.value == text } ? text : nil }
        case .rate:
            guard let number, !isBool, number.doubleValue.isFinite, number.doubleValue > 0, number.doubleValue < 1e9 else { return nil }
            return number.doubleValue
        case .order(let options, let minimum, let maximum):
            guard let list = given as? [String], list.count >= minimum, list.count <= maximum ?? .max, Set(list).count == list.count, list.allSatisfy({ item in options.contains { $0.value == item } }) else { return nil }
            return list
        case .names:
            guard let list = given as? [String], list.count <= 200, list.allSatisfy({ $0.count <= 200 }) else { return nil }
            return list.filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
        case .color:
            if given is NSNull { return given }
            return (given as? String).flatMap { Colors.components($0) }.map { Colors.hex(($0.r, $0.g, $0.b), alpha: $0.a) }
        case .theme: return (given as? String).flatMap { id in appearance.all.contains { $0.id == id } ? id : nil }
        case .icon: return given as? String
        }
    }

    /// 图片由手机缩小后传来；在此重新绘制，不保留原文件。
    private func setIcon(_ key: String, _ given: Any) -> Bool {
        guard let text = given as? String else { return false }
        if text == "app" { settings.value.appearance.icons[key] = nil; return true }
        if text == ToolIcons.builtIn { settings.value.appearance.icons[key] = text; return true }
        guard let comma = text.firstIndex(of: ","), text.hasPrefix("data:image/"), let data = Data(base64Encoded: String(text[text.index(after: comma)...])),
              let source = CGImageSourceCreateWithData(data as CFData, nil), let size = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = size[kCGImagePropertyPixelWidth] as? Int, let height = size[kCGImagePropertyPixelHeight] as? Int, (1...2048).contains(width), (1...2048).contains(height),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil), let picture = ToolIcons.trimmed(NSImage(cgImage: image, size: NSSize(width: width, height: height))) else { return false }
        settings.value.appearance.icons[key] = picture.png.base64EncodedString()
        return true
    }

    private static func object(_ value: AppSettings) -> [String: Any] { (try? JSONEncoder().encode(value)).flatMap(Files.json) ?? [:] }

    private static func find(_ object: [String: Any], _ path: String) -> Any? {
        path.split(separator: ".").reduce(object as Any?) { ($0 as? [String: Any])?[String($1)] }
    }

    private static func set(_ object: inout [String: Any], _ path: ArraySlice<String>, _ value: Any) -> Bool {
        guard let key = path.first else { return false }
        if path.count == 1 { object[key] = value; return true }
        guard var inner = object[key] as? [String: Any], set(&inner, path.dropFirst(), value) else { return false }
        object[key] = inner
        return true
    }
}
