import Foundation
@testable import SessionHelper

/// 手机上的设置页：清单、核对与写回。
@MainActor
func phoneFormTests() {
    let settings = SettingsStore(defaults: nil), usage = UsageStore(client: UsageClient(backend: DemoBackend()))
    let form = PhoneForm(settings: settings, usage: usage)
    func items() -> [PhoneForm.Item] { form.sections().flatMap(\.groups).flatMap(\.items) }
    func change(_ path: String, _ value: Any) -> PhoneForm.Problem? {
        // 与实际一致：数值先经 JSON 往返，真假与数字的类型才与手机传来的相同
        let sent = try! JSONSerialization.jsonObject(with: JSONSerialization.data(withJSONObject: ["value": value])) as! [String: Any]
        do { try form.change(path, to: sent["value"]!); return nil } catch { return error as? PhoneForm.Problem }
    }

    check(JSONSerialization.isValidJSONObject(form.json()) && items().count > 80, "设置清单可以写成 JSON")
    check(Set(items().map(\.path)).count == items().count, "各项的路径不重复")

    // 每一项都能写回，且只影响自身
    var failed: [String] = [], loose: [String] = []
    settings.value.watch.sessionLimitGB = 8; settings.value.alerts.quietHours = true; usage.settings.currency = .CNY
    for item in items() where item.enabled {
        let fresh = settings.value, stats = usage.settings
        var good: [Any] = [], bad: [Any] = ["不存在的值", 1e300, ["a": 1]]
        switch item.kind {
        case .toggle: good = [!(item.value as! Bool)]; bad += [0, 1, NSNull()]
        case .number(let range, _, _, _): good = [range.lowerBound, range.upperBound]; bad += [range.lowerBound - 1, range.upperBound + 1, 12.5, true]
        case .rate: good = [7.1]; bad += [0, -1, true]
        case .choice(let options): good = options.map(\.value).filter { $0 != "custom" }; bad += [1, true]
        case .order(let options, let minimum, let maximum):
            good = [Array(options.map(\.value).reversed().prefix(maximum ?? 99))]; bad += [[options[0].value, options[0].value], ["无"], maximum.map { _ in options.map(\.value) } ?? ["无"]]
            if minimum == 0 { good.append([String]()) } else { bad.append([String]()) }
        case .names: good = [["甲", "乙 丙"], [String]()]; bad += [[1], Array(repeating: "x", count: 201)]
        case .time: good = [0, 1439]; bad += [-1, 1440, true]
        case .color: good = ["#123456", NSNull()]; bad += [12]
        case .theme: good = Theme.builtIn.map(\.id)
        case .icon: good = ["app", "builtin"]; bad += ["data:image/png;base64,AAAA", 3]
        }
        for value in good where change(item.path, value) != nil { failed.append("\(item.path)=\(value)") }
        (settings.value, usage.settings) = (fresh, stats)
        for value in bad where change(item.path, value) == nil { loose.append("\(item.path)=\(value)") }
        if settings.value != fresh || usage.settings != stats { loose.append("\(item.path) 被无效的值改动") }
        (settings.value, usage.settings) = (fresh, stats)
    }
    check(failed.isEmpty, "各项的有效取值均能写入 \(failed.prefix(6))")
    check(loose.isEmpty, "无效的取值一律拒绝 \(loose.prefix(6))")

    check(change("alerts.waitingDelay", 45) == nil && settings.value.alerts.waitingDelay == 45, "数值写入对应的设置")
    check(change("watch.preset", "full") == nil && AppSettings.Preset.current(settings.value.watch) == .full, "自动干预的快捷设置")
    check(change("panel.textSize", "large") == nil && settings.value.panel.fonts == AppSettings.TextSize.large.fonts, "文字大小的快捷设置")
    check(change("panel.openingPage", "usage") == nil && settings.value.panel.openingPage == .usage && change("panel.openingPage", "") == nil && settings.value.panel.openingPage == nil, "打开面板时显示的页面")
    check(change("usage.rate", 7.25) == nil && usage.settings.exchangeRates["CNY"] == 7.25, "手动汇率写入当前币种")
    check(change("sessions.hidden", ["  ", "演示"]) == nil && settings.value.sessions.hidden == ["演示"], "空白的名称不保存")
    check(change("appearance.accent", "#aabbcc") == nil && settings.value.appearance.accent?.lowercased() == "#aabbcc" && change("appearance.accent", NSNull()) == nil && settings.value.appearance.accent == nil, "强调色可以恢复为主题自带")

    // 图片：重新绘制后保存，过大或不是图片的拒绝
    let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
    check(change("appearance.icons.claude", "data:image/png;base64," + dot) == nil && settings.value.appearance.icons["claude"].flatMap { Data(base64Encoded: $0) } != nil, "自选图片写入设置")
    check(change("appearance.icons.other", "builtin") == .unknown && settings.value.appearance.icons["other"] == nil, "不能写入清单之外的图标")

    // 清单之外与不可更改的
    for path in ["phone.enabled", "phone.port", "phone.canChange", "tools.claudeFolder", "backups.folder", "appearance.themes", "", ".", "alerts", "watch..leak"] { check(change(path, true) == .unknown, "不接受 \(path.isEmpty ? "空路径" : path)") }
    settings.value.watch.leak = .ignore
    check(change("watch.leakMinutes", 9) == .disabled, "停用的项目不可更改")
    settings.value.phone.canChange = false
    check(change("alerts.waitingDelay", 5) == .locked && form.json()["canChange"] as? Bool == false, "Mac 上关闭后，手机不能修改")
}

/// 手机上可选的时间范围，含自定义的起止时间。
func phoneRangeTests() {
    let now = Date(timeIntervalSince1970: 1_797_960_000)
    func range(_ query: [String: String]) -> UsageRange? { PhoneData.range(query, now: now) }
    check(range([:]) == .today && range(["range": "twoWeeks"]) == .twoWeeks && range(["range": "day"]) == .day && range(["range": "别的"]) == nil, "手机上的预设范围与 Mac 一致")
    let from = now.addingTimeInterval(-3 * 86400), to = now.addingTimeInterval(-86400)
    func text(_ date: Date) -> String { String(Int(date.timeIntervalSince1970)) }
    check(range(["range": "custom", "from": text(from), "to": text(to)]) == .custom(start: from, end: to, liveEnd: false), "自定义起止时间")
    check(range(["range": "custom", "from": text(from)]) == .custom(start: from, end: now, liveEnd: true), "没有结束时间时直到现在")
    for bad in [["from": text(to), "to": text(from)], ["to": text(to)], ["from": "昨天"], ["from": "-5"], ["from": "nan"], ["from": "1e300"], ["from": text(now.addingTimeInterval(60))]] {
        check(range(bad.merging(["range": "custom"]) { $1 }) == nil, "拒绝无效的起止时间 \(bad)")
    }
}
