import Charts
import SwiftUI

/// 用量指标条：等宽的几格，点选其一即切换下方走势图，选中项底边有一道线；次要的几项平时收起。
struct UsageMetrics: View {
    var totals: UsageModel.Totals
    var timing: UsageTiming?
    @Binding var metric: UsageMetric
    var money: MoneyFormat
    /// 窄窗口中排成三列
    var narrow = false
    @AppStorage("usage.moreMetrics") private var showsMore = false
    @Environment(\.tones) private var tones
    @Environment(\.accessibilityReduceMotion) private var still
    @Namespace private var space

    private static let main: [UsageMetric] = [.tokens, .cost, .requests, .hitRate, .speed, .firstToken]

    var body: some View {
        let columns = narrow ? 3 : 6, facts = UsageFacts(totals: totals, timing: timing, money: money)
        VStack(spacing: 0) {
            ForEach(Array(stride(from: 0, to: Self.main.count, by: columns)), id: \.self) { start in
                if start > 0 { Rule().padding(.horizontal, 16) }
                HStack(spacing: 0) { ForEach(Self.main[start..<min(start + columns, Self.main.count)], id: \.self) { cell($0, facts) } }
            }
            if showsMore {
                let parts: [(UsageMetric?, String, String, String)] = [(nil, L("新增输入"), facts.tokens(totals.fresh), UsageFormat.integer(totals.fresh)), (nil, L("输出"), facts.tokens(totals.output), UsageFormat.integer(totals.output)),
                             (nil, L("缓存写入"), facts.tokens(totals.written), UsageFormat.integer(totals.written)), (nil, L("缓存命中"), facts.tokens(totals.cached), UsageFormat.integer(totals.cached)),
                             (.duration, L("单次耗时"), facts.value(.duration), facts.explain(.duration)), (nil, L("每次费用"), facts.average, L("平均每次请求的费用"))]
                VStack(spacing: 0) {
                    ForEach(Array(stride(from: 0, to: parts.count, by: columns)), id: \.self) { start in
                        Rule().padding(.horizontal, 16)
                        HStack(spacing: 0) {
                            ForEach(start..<min(start + columns, parts.count), id: \.self) { index in
                                let (item, title, value, help) = parts[index]
                                small(item, title, value, help)
                            }
                        }
                    }
                }
                .transition(.opacity)
            }
            Rule().padding(.horizontal, 16)
        }
        .slide(metric, among: Self.main + (showsMore ? [.duration] : []), in: space) { Marker(inset: 16) }
        // 展开按钮压在分隔线正中
        .overlay(alignment: .bottom) {
            Button { toggle() } label: {
                Image(systemName: "chevron.down").font(Layout.font(9, .semibold)).foregroundStyle(.muted).rotationEffect(.degrees(showsMore ? 180 : 0))
                    .frame(width: 26, height: 26).contentShape(Circle()).glass(tones.pill, tones, interactive: true)
            }
            .buttonStyle(.plain).offset(y: 13)
            .help(showsMore ? L("收起") : L("更多指标")).accessibilityLabel(L("更多指标")).accessibilityValue(showsMore ? L("已展开") : L("已收起"))
        }
        .zIndex(1)
        .onAppear { if !Self.main.contains(metric) { showsMore = true } }
    }

    private func toggle() {
        withAnimation(still ? nil : .easeOut(duration: 0.18)) { showsMore.toggle() }
        // 收起后其中的指标不再可见，图表随之换回
        if !showsMore, !Self.main.contains(metric) { metric = .tokens }
    }

    private func cell(_ item: UsageMetric, _ facts: UsageFacts) -> some View {
        let chosen = metric == item
        return Button { metric = item } label: {
            VStack(alignment: .leading, spacing: 4) {
                Text(item.title).font(Layout.font(11)).foregroundStyle(chosen ? AnyShapeStyle(tones.text) : AnyShapeStyle(.muted))
                facts.figure(item, chosen ? AnyShapeStyle(tones.text) : AnyShapeStyle(.muted)).font(Layout.figure(3)).monospacedDigit().minimumScaleFactor(0.6)
            }
            .lineLimit(1)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.leading, 16).padding(.trailing, 8).padding(.top, 16).padding(.bottom, 20)
            .slideAnchor(item, in: space)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(facts.explain(item))
        .accessibilityLabel("\(item.title) \(facts.value(item))")
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    @ViewBuilder private func small(_ item: UsageMetric?, _ title: String, _ value: String, _ help: String) -> some View {
        let label = VStack(alignment: .leading, spacing: 2) {
            Text(title).font(Layout.font(11)).foregroundStyle(.muted)
            Text(value).font(Layout.font(13, .semibold)).monospacedDigit().foregroundStyle(item != nil && item == metric ? AnyShapeStyle(tones.text) : AnyShapeStyle(.muted)).minimumScaleFactor(0.7)
        }
        .lineLimit(1)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.leading, 16).padding(.trailing, 8).padding(.top, 12).padding(.bottom, 16)
        .help(help)
        if let item {
            Button { metric = item } label: { label.slideAnchor(item, in: space).contentShape(Rectangle()) }.buttonStyle(.plain)
                .accessibilityAddTraits(metric == item ? .isSelected : [])
        } else { label.accessibilityElement(children: .combine) }
    }
}

/// 各指标的写法与说明，窗口与面板共用。
@MainActor
struct UsageFacts {
    var totals: UsageModel.Totals
    var timing: UsageTiming?
    var money: MoneyFormat

    /// 没有请求时写“—”：0 表示有数据而结果为零
    func value(_ item: UsageMetric) -> String {
        guard totals.requests > 0 else { return "—" }
        switch item {
        case .tokens: return UsageFormat.tokens(totals.tokens)
        // 数额较大时略去小数，以免挤占位置；完整数额见提示
        case .cost: return money.full(totals.cost, digits: totals.cost * money.rate >= 10_000 ? 0 : 2)
        case .requests: return UsageFormat.integer(totals.requests)
        case .hitRate: return totals.hitRate.map(UsageFormat.percent) ?? "—"
        case .speed, .firstToken, .duration: return item.value(timing).map { mark + item.text($0, money) } ?? "—"
        }
    }

    /// 推算所得的标以约等号
    private var mark: String { timing?.estimated == true ? "≈" : "" }

    /// 大号数值：单位用小一号的字。
    func figure(_ item: UsageMetric, _ style: AnyShapeStyle) -> Text {
        let text = value(item)
        guard [.speed, .firstToken, .duration].contains(item), let cut = text.lastIndex(of: " ") else { return Text(text).foregroundStyle(style) }
        return Text(text[..<cut]).foregroundStyle(style) + Text(text[cut...]).font(Layout.font(11)).foregroundStyle(.muted)
    }

    func tokens(_ value: Int) -> String { totals.requests > 0 ? UsageFormat.tokens(value) : "—" }
    var average: String { totals.requests > 0 ? money.full(totals.cost / Double(totals.requests), digits: 3) : "—" }

    func explain(_ item: UsageMetric) -> String {
        switch item {
        case .tokens: return UsageFormat.integer(totals.tokens) + "\n" + L("新增输入、输出、缓存写入与缓存命中之和")
        case .cost: return money.full(totals.cost, digits: 2) + (totals.requests > 0 ? "\n" + L("平均每次 \(money.full(totals.cost / Double(totals.requests), digits: 4))") : "") + "\n" + L("按各模型的 API 单价估算")
        case .requests: return L("发往模型的请求数")
        case .hitRate: return L("命中缓存的输入占全部输入的比例")
        case .speed: return L("每秒输出的 Token：总输出 ÷ 总耗时，只计输出较多的请求") + basis
        case .firstToken: return L("从发出请求到收到首个 Token 的时间，取中位数") + basis
        case .duration: return L("单次请求从发出到结束的时间，取中位数") + basis
        }
    }

    private var basis: String {
        guard let timing else { return "" }
        let count = UsageFormat.integer(timing.durationSamples)
        return "\n" + (timing.estimated ? L("依据 \(count) 次请求，由会话日志的时间戳推算，与实际略有出入。只含仍保留明细的请求") : L("依据 \(count) 次请求。只含仍保留明细的请求"))
    }
}

/// 走势图：曲线面积或柱形，按模型分层；悬停时显示该时段的合计与各模型的数值。
struct UsageTrend: View {
    var bars: [UsageModel.Bar]
    var groups: [String]
    var metric: UsageMetric
    var money: MoneyFormat
    var style: TrendChartType
    var height: CGFloat = 164
    var showsLegend = true
    /// 核对界面时直接显示某一时段的提示
    var highlighted: Int?
    @Environment(\.tones) private var tones

    /// 一层中的一点。命中率没有数据处断开，series 为所属的连续区段
    private struct Mark: Identifiable {
        var x: Int, layer: Int, series: Int, from: Double, to: Double
        var id: String { "\(series)|\(x)" }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            GeometryReader { box in chart(box.size.width) }.frame(height: height)
            if showsLegend, metric.isAdditive { legend }
        }
    }

    private func chart(_ width: CGFloat) -> some View {
        let ticks = UsageAxis.ticks(metric, values: bars.map { top($0) }), floor = ticks.first ?? 0, labels = ticks.map { UsageAxis.label($0, metric, money) }
        let font = NSFont.monospacedDigitSystemFont(ofSize: Layout.points(11), weight: .regular)
        func measure(_ text: String) -> CGFloat { ceil((text as NSString).size(withAttributes: [.font: font]).width) }
        let axis = (labels.map(measure).max() ?? 0) + 8, step = max(width - axis, 1) / CGFloat(max(bars.count, 1))
        let smooth = style == .area && bars.count > 1
        let column = max(1, min(42, step * 0.7)), radius = min(4, column / 4)
        return Chart {
            if smooth {
                ForEach(marks(floor)) { mark in
                    AreaMark(x: .value("时段", mark.x), yStart: .value("起", mark.from), yEnd: .value("止", mark.to), series: .value("层", mark.series)) // 不译
                        .foregroundStyle(tones.series(mark.layer).opacity(0.24)).interpolationMethod(.monotone)
                    LineMark(x: .value("时段", mark.x), y: .value("止", mark.to), series: .value("层", mark.series)) // 不译
                        .foregroundStyle(tones.series(mark.layer)).lineStyle(StrokeStyle(lineWidth: 2, lineJoin: .round)).interpolationMethod(.monotone)
                }
            } else {
                // 各层平直相接，再按整根柱子的轮廓裁切：只有柱顶两角为圆角，最上面一层很薄时弧线延续到下一层。BarMark 默认带圆角，须关掉
                ForEach(marks(floor).filter { $0.to > $0.from }) { mark in
                    BarMark(x: .value("时段", mark.x), yStart: .value("起", mark.from), yEnd: .value("止", mark.to), width: .fixed(column)) // 不译
                        .foregroundStyle(tones.series(mark.layer)).cornerRadius(0)
                }
                .mask {
                    ForEach(bars.indices, id: \.self) { index in
                        if let top = top(bars[index]), top > floor {
                            BarMark(x: .value("时段", index), yStart: .value("起", floor), yEnd: .value("止", top), width: .fixed(column)).cornerRadius(0) // 不译
                                .clipShape(UnevenRoundedRectangle(topLeadingRadius: radius, topTrailingRadius: radius, style: .continuous))
                        }
                    }
                }
            }
        }
        .chartXScale(domain: -0.5...(Double(max(bars.count, 1)) - 0.5))
        .chartYScale(domain: floor...(ticks.count > 1 ? ticks.last! : floor + 1))
        .chartXAxis {
            AxisMarks(preset: .aligned, values: labelled(step, axis, measure)) { value in
                AxisValueLabel(anchor: .top, collisionResolution: .disabled) {
                    if let index = value.as(Int.self), bars.indices.contains(index) { Text(bars[index].label).font(Layout.font(11)).monospacedDigit().foregroundStyle(tones.secondary).fixedSize() }
                }
            }
        }
        .chartYAxis {
            AxisMarks(position: .leading, values: ticks) { value in
                AxisGridLine().foregroundStyle(tones.line)
                AxisValueLabel { if labels.indices.contains(value.index) { Text(labels[value.index]).font(Layout.font(11)).monospacedDigit().foregroundStyle(tones.secondary).fixedSize() } }
            }
        }
        .chartOverlay { proxy in
            GeometryReader { box in
                if let frame = proxy.plotFrame {
                    TrendHover(bars: bars, groups: groups, metric: metric, money: money, line: smooth, plot: box[frame], width: box.size.width,
                               y: { bar in top(bar).flatMap { proxy.position(forY: max($0, floor)) } }, index: highlighted)
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isImage)
        .accessibilityLabel(L("\(metric.title)走势图"))
        .accessibilityValue(bars.max { (top($0) ?? 0) < (top($1) ?? 0) }.map { L("最高为 \(metric.describe($0, money))，\($0.title)") } ?? L("暂无数据"))
    }

    /// 以显示的币种与单位计的高度；没有数据时为 nil
    private func top(_ bar: UsageModel.Bar) -> Double? { metric.isAdditive ? bar.total * scale : bar.ratio(metric) }
    private var scale: Double { metric == .cost ? money.rate : 1 }

    private func marks(_ floor: Double) -> [Mark] {
        if !metric.isAdditive {
            var segment = 0
            return bars.enumerated().compactMap { index, bar in
                guard let rate = bar.ratio(metric) else { segment += 1; return nil }
                return Mark(x: index, layer: 0, series: segment, from: floor, to: max(rate, floor))
            }
        }
        // 自上而下绘制，使占比最大的一层描边在最上面，不被几乎重合的薄层盖住。
        return groups.indices.reversed().flatMap { layer in
            bars.enumerated().map { index, bar in
                let below = bar.values[..<layer].reduce(0, +) * scale
                return Mark(x: index, layer: layer, series: layer, from: below, to: below + bar.values[layer] * scale)
            }
        }
    }

    /// 标出文字的时段：自最后一个往前，相邻文字至少相隔 12 点，且不超出两侧。
    private func labelled(_ step: CGFloat, _ axis: CGFloat, _ measure: (String) -> CGFloat) -> [Int] {
        guard !bars.isEmpty else { return [] }
        let widest = bars.map { measure($0.label) }.max() ?? 0, stride = max(1, Int(((widest + 12) / step).rounded(.up)))
        let overhang = max(0, (widest - step) / 2)
        let last = bars.count - 1 - Int((overhang / step).rounded(.up)), first = Int((max(0, overhang - axis) / step).rounded(.up))
        return first <= last ? Swift.stride(from: last, through: first, by: -stride).reversed() : [bars.count / 2]
    }

    /// 放得下几个显示几个，以免换行
    private var legend: some View {
        let sums = groups.indices.map { layer in bars.reduce(0) { $0 + $1.values[layer] } }, total = max(sums.reduce(0, +), .leastNonzeroMagnitude)
        return ViewThatFits(in: .horizontal) {
            ForEach(Array((0...groups.count).reversed()), id: \.self) { count in
                HStack(spacing: 14) {
                    ForEach(0..<count, id: \.self) { layer in
                        HStack(spacing: 5) {
                            Circle().fill(tones.series(layer)).frame(width: 9, height: 9)
                            Text(ModelName.display(groups[layer]))
                            Text(sums[layer] / total < 0.001 ? "<0.1%" : UsageFormat.percent(sums[layer] / total)).foregroundStyle(.primary).monospacedDigit()
                        }
                        .fixedSize()
                    }
                }
            }
        }
        .font(Layout.font(11)).foregroundStyle(.muted)
    }
}

/// 悬停提示单独成层：鼠标移动时只更新此处，不重绘图表。
private struct TrendHover: View {
    var bars: [UsageModel.Bar]
    var groups: [String]
    var metric: UsageMetric
    var money: MoneyFormat
    var line: Bool
    var plot: CGRect
    var width: CGFloat
    var y: (UsageModel.Bar) -> CGFloat?
    @State var index: Int?
    @Environment(\.tones) private var tones

    private static var tip: CGFloat { Layout.size(196) }

    var body: some View {
        let step = plot.width / CGFloat(max(bars.count, 1))
        ZStack(alignment: .topLeading) {
            Color.clear.contentShape(Rectangle())
                .onContinuousHover { phase in
                    if case .active(let at) = phase, plot.insetBy(dx: 0, dy: -20).contains(at), !bars.isEmpty {
                        index = min(bars.count - 1, max(0, Int((at.x - plot.minX) / step)))
                    } else { index = nil }
                }
            if let index, bars.indices.contains(index) {
                let bar = bars[index], x = plot.minX + (CGFloat(index) + 0.5) * step
                Group {
                    if line {
                        Path { $0.move(to: CGPoint(x: x, y: plot.minY)); $0.addLine(to: CGPoint(x: x, y: plot.maxY)) }.stroke(tones.secondary, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                        if let top = y(bar) { Circle().fill(tones.accent).stroke(tones.surface, lineWidth: 2).frame(width: 9, height: 9).offset(x: x - 4.5, y: plot.minY + top - 4.5) }
                    } else {
                        Rectangle().fill(tones.text.opacity(0.08)).frame(width: max(step, 2), height: plot.height).offset(x: x - max(step, 2) / 2, y: plot.minY)
                    }
                    detail(bar).offset(x: place(x, step), y: plot.minY)
                }
                .allowsHitTesting(false)
            }
        }
    }

    private func detail(_ bar: UsageModel.Bar) -> some View {
        let parts = !metric.isAdditive ? [] : groups.indices.filter { bar.values[$0] > 0 }.sorted { bar.values[$0] > bar.values[$1] }
        return VStack(alignment: .leading, spacing: 4) {
            Text(bar.title).fontWeight(.semibold)
            row(metric.title, metric.describe(bar, money), nil)
            if parts.count > 1 { ForEach(parts.prefix(4), id: \.self) { row(ModelName.display(groups[$0]), metric.short(bar.values[$0], money), $0) } }
        }
        .font(Layout.font(11)).monospacedDigit().lineLimit(1)
        .padding(.horizontal, 13).padding(.vertical, 11)
        .frame(width: Self.tip)
        .background { RoundedRectangle(cornerRadius: 12, style: .continuous).fill(tones.surface).shadow(color: .black.opacity(0.12), radius: 12, y: 4) }
        .overlay { RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(tones.line) }
    }

    private func row(_ name: String, _ value: String, _ layer: Int?) -> some View {
        HStack(spacing: 6) {
            if let layer { Circle().fill(tones.series(layer)).frame(width: 8, height: 8) }
            Text(name).foregroundStyle(.muted)
            Spacer(minLength: 6)
            Text(value)
        }
    }

    /// 提示置于指针一侧，不遮住当前的时段；右侧空间不足时改放左侧。
    private func place(_ x: CGFloat, _ step: CGFloat) -> CGFloat {
        let gap = min(step / 2, 18) + 8
        return x + gap + Self.tip <= width ? x + gap : max(0, x - gap - Self.tip)
    }
}

// 刻度的取法移植自 cc-switch（MIT）的 src/components/usage/UsageTrendChart.tsx
enum UsageAxis {
    /// 三条刻度线：0、中间值与不小于最大值的整数刻度。命中率通常在 90% 以上，从最低值之下开始。
    static func ticks(_ metric: UsageMetric, values: [Double?]) -> [Double] {
        if metric == .hitRate {
            guard let lowest = values.compactMap({ $0 }).min() else { return [0, 0.5, 1] }
            let low = ((lowest - max((1 - lowest) / 2, 0.02)) * 20 + 1e-9).rounded(.down) / 20, floor = low < 0.5 ? 0 : low
            return [floor, (floor + 1) / 2, 1]
        }
        let largest = values.compactMap { $0 }.max() ?? 0
        guard largest > 0 else { return [0] }
        let half = largest / 2, unit = pow(10, Foundation.floor(log10(half)))
        var step = ([1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].first { $0 * unit >= half * (1 - 1e-9) } ?? 10) * unit
        if metric == .tokens || metric == .requests { step = max(1, step.rounded(.up)) }
        return [0, step, step * 2]
    }

    /// 单位与指标处的写法一致：300M、1.5B。
    static func label(_ value: Double, _ metric: UsageMetric, _ money: MoneyFormat) -> String {
        func quantity(_ value: Double) -> String {
            for (unit, name) in [(1e9, "B"), (1e6, "M"), (1e3, "K")] where value >= unit { return MoneyFormat.trimmed(value / unit, digits: 2) + name }
            return MoneyFormat.trimmed(value, digits: 1)
        }
        switch metric {
        case .cost: return value >= 10_000 ? money.currency.symbol + quantity(value) : money.tick(value)
        case .hitRate: return MoneyFormat.trimmed(value * 100, digits: 1) + "%"
        case .tokens, .requests, .speed: return quantity(value)
        case .firstToken, .duration: return value >= 60 ? L("\(MoneyFormat.trimmed(value / 60, digits: 1)) 分", "用时") : L("\(MoneyFormat.trimmed(value, digits: 1)) 秒", "用时")
        }
    }
}
