import Foundation
@testable import SessionHelper

func testUsageBuckets() {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(identifier: "Asia/Singapore")!
    calendar.firstWeekday = 2
    func at(_ y: Int, _ m: Int, _ d: Int, _ h: Int = 0) -> Int { Int(calendar.date(from: DateComponents(year: y, month: m, day: d, hour: h))!.timeIntervalSince1970) }
    func slice(_ bucket: String, _ model: String, _ cost: String) -> UsageSlice {
        UsageSlice(bucket: bucket, appType: "claude", model: model, reasoningEffort: nil, requestCount: 1, totalTokens: 10, freshInputTokens: 1, outputTokens: 1, cacheReadTokens: 8, cacheCreationTokens: 0, totalCost: Money(cost))
    }
    func make(_ slices: [UsageSlice], _ start: Int, _ end: Int) -> [UsageModel.Bar] { UsageBuckets.make(slices, groups: ["a", UsageModel.others], metric: .cost, start: start, end: end, calendar: calendar) }

    let day = make([slice("2026-12-22T09", "a", "2"), slice("2026-12-22T09", "b", "1")], at(2026, 12, 22), at(2026, 12, 22, 12))
    check(day.count == 13 && day[9].values == [2, 1] && day[8].total == 0, "一天以内按小时，空的小时同样列出；未单独着色的模型合为其他")
    let week = make([slice("2026-12-16", "a", "1"), slice("2026-12-22", "a", "3")], at(2026, 12, 16), at(2026, 12, 22, 12))
    check(week.count == 7 && week[0].total == 1 && week[6].total == 3 && week[6].label == "今天", "一周按天")
    let half = make([slice("2026-06-01", "a", "1"), slice("2026-12-22", "a", "3")], 0, at(2026, 12, 22, 12))
    check(half.count == 30 && half.first?.total == 1 && half.last?.total == 3, "全部从最早的记录算起，半年按周：\(half.count)")
    let years = make([slice("2024-01-15", "a", "1"), slice("2026-12-22", "a", "3")], 0, at(2026, 12, 22, 12))
    check(years.count == 36 && years.first?.title == "2024 年 1 月", "更长按月")
    check(make([], 0, 10).isEmpty, "没有用量时没有柱")
    check(day[9].ratio(.hitRate) == 16.0 / 18 && day[8].ratio(.hitRate) == nil && day[9].label == "09:00", "各时段的缓存命中率由该时段合计得出；没有输入的时段为空")

    check(UsageAxis.ticks(.tokens, values: [374_137_612, 520_000_000]) == [0, 300_000_000, 600_000_000], "刻度取整数")
    check(UsageAxis.ticks(.hitRate, values: [0.955, nil, 0.98]) == [0.9, 0.95, 1] && UsageAxis.ticks(.cost, values: [nil, 0]) == [0], "命中率从最低值之下开始；没有数据时只有零")
    func timing(_ day: String, _ output: Int, _ ms: Int, _ first: Int?, _ samples: Int) -> UsageTiming {
        UsageTiming(level: "bucket", key: [day], speedOutputTokens: output, speedDurationMs: ms, firstTokenMs: first, firstTokenSamples: first == nil ? 0 : samples, durationMs: 10_000, durationSamples: samples, estimated: true)
    }
    let timed = UsageBuckets.make([slice("2026-10-05", "a", "1"), slice("2026-12-22", "a", "1")], groups: ["a"], metric: .speed, start: at(2026, 10, 5), end: at(2026, 12, 22, 12),
                                  timings: [timing("2026-10-05", 1000, 20_000, 1000, 1), timing("2026-10-07", 3000, 20_000, 3000, 3)], calendar: calendar)
    check(timed[0].ratio(.speed) == 100 && timed[0].ratio(.firstToken) == 2.5 && timed[0].ratio(.duration) == 10 && timed[1].ratio(.speed) == nil, "按周合并时，速度由总量得出，等待时间按次数加权")
    let money = MoneyFormat()
    check(UsageMetric.speed.text(62.4, money) == "62 tok/s" && UsageMetric.firstToken.text(1.94, money) == "1.9 秒" && UsageMetric.duration.text(125, money) == "2 分 5 秒", "速度与时间的写法")
    check([600_000_000, 1_500_000_000, 20_000, 0].map { UsageAxis.label($0, .tokens, money) } == ["600M", "1.5B", "20K", "0"], "刻度的单位与指标一致：\([600_000_000, 1_500_000_000, 20_000, 0].map { UsageAxis.label($0, .tokens, money) })")
    check(PricingRules.isFree("glm-5.3-flash-free") && PricingRules.isFree("opencode/Mimo-V2.5-Free") && !PricingRules.isFree("freeform-1"), "免费渠道不算没有价格")

    let range = UsageRange.week, span = range.resolve(now: Date(timeIntervalSince1970: TimeInterval(at(2026, 12, 22, 12))), calendar: calendar)
    let before = range.previous(start: span.start, end: span.end)!
    check(before.start == at(2026, 12, 9) && before.end == at(2026, 12, 15, 12), "与上一个 7 天的同一时刻相比")
    check(UsageRange.all.previous(start: 0, end: 1) == nil && UsageRange(key: "month") == .month && UsageRange(key: "x") == nil, "全部没有可比的时段；保存的范围可读回")

    Language.$override.withValue(.english) {
        let week = make([slice("2026-12-16", "a", "1"), slice("2026-12-22", "a", "3")], at(2026, 12, 16), at(2026, 12, 22, 12))
        let hours = make([slice("2026-12-22T09", "a", "2")], at(2026, 12, 22), at(2026, 12, 22, 12))
        let half = make([slice("2026-06-01", "a", "1"), slice("2026-12-22", "a", "3")], 0, at(2026, 12, 22, 12))
        let years = make([slice("2024-01-15", "a", "1"), slice("2026-12-22", "a", "3")], 0, at(2026, 12, 22, 12))
        let titles = [week[0].title, week[6].label, hours[9].title, half[0].title, years[0].label, years[0].title]
        check(titles == ["Wed, Dec 16", "Today", "Dec 22, 09:00", "Week of Jun 1", "Jan", "Jan 2024"], "英文的日期：\(titles)")
        check(UsageMetric.firstToken.text(1.94, money) == "1.9 s" && UsageMetric.duration.text(125, money) == "2 min 5 s" && UsageAxis.label(120, .duration, money) == "2 min", "英文的时间")
        let now = Date()
        check([10, 300, 7200, 86_400, 200_000].map { UsageFormat.ago(now.addingTimeInterval(-$0), now: now) } == ["Just now", "5 min ago", "2 hr ago", "1 day ago", "2 days ago"], "英文的相对时间")
        check(L("\(UsageFormat.integer(1)) 次请求") == "1 request" && L("\(UsageFormat.integer(1200)) 次请求") == "1,200 requests", "英文的单复数")
    }
    Language.$override.withValue(.chinese) { check(UsageDates.label(Date(timeIntervalSince1970: TimeInterval(at(2026, 12, 22))), .day, today: .distantPast, calendar).1 == "12 月 22 日 周二", "中文的日期") }
}

func testThemes() {
    for theme in Theme.builtIn {
        for (name, palette, dark) in [("浅色", theme.light, false), ("深色", theme.dark, true)] {
            let grounds = [palette.ground, palette.surface].compactMap(Colors.rgb)
            let low = [palette.text, palette.secondary, palette.tertiary, palette.accentText, palette.waiting].compactMap(Colors.rgb).map { ink in grounds.map { Colors.contrast(ink, $0) }.min()! }.min()!
            check(low >= 4.5, "\(theme.name)\(name)：文字对比度最低 \(String(format: "%.1f", low))")
            check(Set(palette.series(dark: dark)).count >= UsageModel.shownModels, "\(theme.name)\(name)：区分模型的颜色足够")
        }
    }
    for accent in ["#ffffff", "#000000", "#ffff00", "#0000ff", "#808080", "#ddaacc"] {
        for (palette, dark) in [(Theme.builtIn[0].light, false), (Theme.builtIn[0].dark, true)] {
            let p = palette.accented(accent, dark: dark), ink = Colors.rgb(p.accentText)!
            check(min(Colors.contrast(ink, Colors.rgb(p.ground)!), Colors.contrast(ink, Colors.rgb(p.surface)!)) >= 4.5 && Colors.contrast(Colors.rgb(p.text)!, Colors.rgb(p.selection)!) >= 4.5, "强调色 \(accent)（\(dark ? "深" : "浅")）下文字仍然清晰")
        }
    }
}
