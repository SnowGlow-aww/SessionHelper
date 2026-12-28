import SwiftUI

/// 持续采样各会话的占用，交由 Watchdog 判断，发出预警并按设置干预。
/// 性能页可见时与平时，分别按设置的间隔采样；情况紧急时至少每 3 秒一次。预警全部关闭、菜单栏也不显示占用时不采样。
@MainActor
final class PerformanceModel: ObservableObject {
    struct Row: Identifiable {
        var id: Int32
        @Recorded var name: String
        var tool: Tool
        var usage: GroupUsage
    }

    enum Order: String { case cpu, memory, gpu }

    @Published private(set) var rows: [Row] = []
    /// 首次采样只能得到内存；取得两次采样后才有 CPU 与 GPU
    @Published private(set) var measured = false
    @Published private(set) var system = SystemLoad.current()
    @Published private(set) var interventions: [Intervention] = []
    /// 由本应用暂停、尚未恢复的进程
    @Published private(set) var paused: [PauseList.Item] = []
    @Published var expanded: Set<Int32> = []

    var visible = false { didSet { if visible != oldValue { restart() } } }
    /// 供手机读取的最近一次采样。面板关闭时不发布，以免隐藏的面板随之重新排版
    private(set) var latest: (rows: [Row], system: SystemLoad, measured: Bool) = ([], SystemLoad.current(), false)
    /// 手机正在查看时，至此时刻之前视同性能页可见
    private var remoteUntil = Date.distantPast
    private var watched: Bool { visible || remoteUntil > Date() }

    /// 手机每次取数时调用。
    func watchRemotely() {
        let before = watched
        remoteUntil = Date().addingTimeInterval(12)
        if !before { restart() }
    }

    private struct Step: Sendable {
        var usage: [Int32: GroupUsage]
        var system: SystemLoad
        var result: Watchdog.Result
        var uptime: TimeInterval
    }

    private actor Worker {
        private let sampler = ProcessSampler()
        private let watchdog = Watchdog()

        /// hidden 为按设置隐藏的会话：其进程归各自的会话，但不提醒、不干预。ended 为假时不列出已关闭的会话所遗留的进程。
        func step(_ sessions: [SessionInfo], hidden: [SessionInfo], ended: Bool, options: AppSettings.Watch, held: Set<ProcessKey>) -> Step {
            var usage = sampler.sample((sessions + hidden).map { ProcessSampler.Root(pid: $0.pid, session: $0.id, hasCommands: $0.tool == .claude) })
            let system = SystemLoad.current()
            var names = Dictionary(sessions.map { ($0.pid, $0.$name) }, uniquingKeysWith: { a, _ in a })
            if ended { names[ProcessSampler.ended] = PerformanceModel.endedName }
            usage = usage.filter { names[$0.key] != nil }
            let groups = names.compactMap { pid, name in usage[pid].map { Watchdog.Group(root: pid, session: name, processes: $0.processes) } }
            // 以开机后的运行时间计时：休眠期间不计入，否则唤醒后会把进程误判为长期闲置。
            let uptime = ProcessInfo.processInfo.systemUptime
            let result = watchdog.evaluate(groups, system: system, options: options, now: Date(timeIntervalSince1970: uptime), held: held)
            return Step(usage: usage, system: system, result: result, uptime: uptime)
        }

        func exempt(_ keys: [ProcessKey]) { watchdog.exempt(keys) }
        func release(_ keys: [ProcessKey]) { watchdog.release(keys) }
        func cannotPause(_ keys: [ProcessKey]) { watchdog.cannotPause(keys) }
    }

    private let worker = Worker()
    private weak var notifier: Notifier?
    private let log: InterventionLog?
    private var sessions: [SessionInfo] = []
    private var hidden: [SessionInfo] = []
    private var samples = 0
    private var pauses = PauseList(path: nil) { didSet { if paused != pauses.items { paused = pauses.items } } }
    private var signals: [DispatchSourceSignal] = []
    /// 用户选择继续运行的进程。看护逻辑可能正在判断，得知较晚，因此执行前再核对一次。
    private var spared: Set<ProcessKey> = []
    /// 最近一次采样
    private var usage: [Int32: GroupUsage] = [:]
    nonisolated static let endedName = Recorded.L("已关闭的会话")
    private var loop: Task<Void, Never>?

    private let settings: SettingsStore
    /// 每次采样后的合计：CPU、内存、GPU；首次采样没有 CPU 与 GPU
    var onSample: ((Double?, UInt64, Double?) -> Void)?

    init(settings: SettingsStore, notifier: Notifier) {
        self.settings = settings
        self.notifier = notifier
        log = InterventionLog(path: UsageStore.folder + "/" + Backup.historyName)
        interventions = log?.recent(settings.value.watch.logCount) ?? []
        // 用户此前选择继续运行的进程，应用重新启动后仍不干预。
        spared = Set((log?.recent(1000) ?? []).filter { $0.kind == .resume && !$0.automatic }.flatMap(\.keys).filter(ProcessControl.matches))
        if !spared.isEmpty { Task { [spared] in await worker.exempt(Array(spared)) } }
        pauses = PauseList(path: UsageStore.folder + "/paused.json")
        paused = pauses.items
        for decision in pauses.recover() { carryOut(decision, recovered: true) }
        watchForExit()
        notifier.onProcessAction = { [weak self] kind, keys, session, process in
            // 通知中的会话名是当时语言的文字，记录时取原文
            let item = self?.pauses.items.first { $0.keys.contains(where: keys.contains) }
            self?.perform(kind, keys, session: item?.$session ?? session, process: process, memory: 0, reason: Recorded.L("由通知操作"), automatic: false)
        }
    }

    /// 截图与测试：固定内容，不采样。
    init(settings: SettingsStore, rows: [Row], interventions: [Intervention], paused: [PauseList.Item] = []) {
        self.settings = settings
        log = nil
        self.rows = rows
        self.interventions = interventions
        self.paused = paused
        measured = true
        latest = (rows, SystemLoad.current(), true)
    }

    func receive(_ snapshot: Snapshot) {
        (sessions, hidden) = (snapshot.sessions, snapshot.hidden)
        if loop == nil, log != nil { restart() }
    }

    private func restart() {
        guard log != nil else { return }
        loop?.cancel()
        loop = Task { [weak self] in
            while !Task.isCancelled {
                guard let interval = await self?.step() else { return }
                try? await Task.sleep(for: interval, tolerance: .milliseconds(200))
            }
        }
    }

    /// 采样一次，返回到下一次的间隔。
    private func step() async -> Duration {
        let options = settings.value.watch, current = sessions
        let watching = [options.leak, options.leftover, options.shortage, options.cpu, options.gpu].contains { $0 != .ignore } || options.totalLimitGB > 0 || options.sessionLimitGB > 0
        guard watched || watching || !pauses.items.isEmpty || settings.value.menuBar.items.contains(where: \.needsSampling) else { return .seconds(5) }
        let step = await worker.step(current, hidden: hidden, ended: settings.value.tools.claude, options: options, held: pauses.held)
        samples += 1
        // 看护逻辑已将这些记为处理过，即使本轮采样已被取代，也须执行。
        for notice in step.result.notices { notifier?.post(notice) }
        for action in step.result.actions { carryOut(action, grace: options.graceSeconds, uptime: step.uptime) }
        usage = step.usage
        for decision in pauses.step(uptime: step.uptime, tight: step.result.tight, critical: step.result.critical, calm: step.result.calm, mayTerminate: mayTerminate) { carryOut(decision) }
        if Task.isCancelled { return .zero }
        let groups = step.usage.values
        onSample?(samples > 1 ? groups.reduce(0) { $0 + $1.cpu } : nil, groups.reduce(0) { $0 + $1.memory }, samples > 1 ? groups.reduce(0) { $0 + $1.gpu } : nil)
        if watched {
            // 多个会话共用一个进程时无法拆分，合为一行。
            let found = Dictionary(grouping: current, by: \.pid).compactMap { pid, group in
                step.usage[pid].map { Row(id: pid, name: group.count == 1 ? group[0].$name : Recorded.L("\(group[0].tool.name)（\(group.count) 个会话）"), tool: group[0].tool, usage: $0) }
            } + (step.usage[ProcessSampler.ended].map { [Row(id: ProcessSampler.ended, name: Self.endedName, tool: .claude, usage: $0)] } ?? [])
            latest = (found, step.system, samples > 1)
            if visible {
                rows = found
                system = step.system
                if measured != (samples > 1) { measured = samples > 1 }
            }
        }
        var interval = samples == 1 ? 0.7 : Double(watched ? options.openSampleSeconds : step.result.urgent ? min(3, options.sampleSeconds) : options.sampleSeconds)
        if let remaining = pauses.remaining(uptime: step.uptime) { interval = min(interval, max(0.2, remaining)) }
        return .milliseconds(Int(interval * 1000))
    }

    /// 判断与执行之间，用户可能已更改设置或选择继续运行，会话可能已降至上限以下，服务也可能刚开始监听端口。
    private func mayTerminate(_ item: PauseList.Item) -> Bool {
        let watch = settings.value.watch
        guard let cause = item.cause, watch.response(to: cause) == .terminate else { return false }
        if cause == .sessionLimit, watch.sessionLimitGB == 0 || usage[item.root]?.memory ?? 0 <= UInt64(watch.sessionLimitGB) << 30 { return false }
        return !isProtected(item.process, item.$session) && !item.keys.contains(where: spared.contains) && !(item.sparesListeners && item.keys.contains { ProcessSampler.listens($0.pid) })
    }

    private func isProtected(_ process: String, _ session: String) -> Bool {
        let watch = settings.value.watch
        return AppSettings.matches(process, watch.protectedProcesses) || AppSettings.matches(session, watch.protectedSessions)
    }

    /// 执行看护逻辑的决定。结束之前先暂停，等待片刻，其间用户可以选择继续运行。
    private func carryOut(_ action: Watchdog.Action, grace: Int, uptime: TimeInterval) {
        let held = pauses.held, targets = action.targets.filter { !spared.contains($0) && !held.contains($0) }
        guard !isProtected(action.process, action.session), !targets.isEmpty else { return }
        func run(_ kind: Intervention.Kind, _ reason: String, deadline: TimeInterval? = nil) {
            perform(kind, targets, session: action.session, process: action.process, memory: action.memory, reason: reason, automatic: true, deadline: deadline, action: action)
        }
        switch action.operation {
        case .pause: run(.pause, action.reason)
        case .terminate where action.sparesListeners && targets.contains { ProcessSampler.listens($0.pid) }:
            // 判断之后才开始监听端口，改为暂停。
            Task { await worker.release(targets) }
            run(.pause, action.reason)
        case .terminate where grace > 0: run(.pause, action.reason + "；" + Recorded.L("\(grace) 秒后结束，可选择继续运行"), deadline: uptime + Double(grace)) // 不译
        case .terminate: run(.terminate, action.reason)
        }
    }

    private func carryOut(_ decision: PauseList.Decision, recovered: Bool = false) {
        switch decision {
        case .terminate(let item):
            perform(.terminate, item.keys, session: item.$session, process: item.process, memory: item.memory, reason: item.$reason.components(separatedBy: "；")[0], automatic: true) // 不译
        case .resume(let item):
            perform(.resume, item.keys, session: item.$session, process: item.process, memory: item.memory, reason: recovered ? Recorded.L("Sessions Helper 曾经退出，等待已中断") : Recorded.L("内存已恢复正常"), automatic: true)
        case .keep(let item):
            Task { await worker.release(item.keys) }
            notifier?.remind(item, item.resumesWhenCalm ? L("原定的结束已取消。内存恢复正常后自动继续运行。") : L("原定的结束已取消。"))
        case .remind(let item):
            notifier?.remind(item, L("仍处于暂停状态。"))
        case .release(let shells):
            _ = ProcessControl.perform(.resume, shells)
        case .slipped(let item):
            Task { await worker.cannotPause(item.keys) }
            notifier?.slipped(item)
        }
    }

    /// 退出后无人再处理暂停的进程，因此先全部恢复。系统关机、更新或以命令结束应用时同样如此。
    private func watchForExit() {
        NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                for item in self.pauses.items {
                    self.perform(.resume, item.keys, session: item.$session, process: item.process, memory: item.memory, reason: Recorded.L("Sessions Helper 退出"), automatic: true)
                }
            }
        }
        for number in [SIGTERM, SIGINT, SIGHUP] {
            signal(number, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: number, queue: .main)
            source.setEventHandler { NSApplication.shared.terminate(nil) }
            source.resume()
            signals.append(source)
        }
    }

    /// 执行一次干预并记录。用户手动恢复的进程，此后不再自动干预。
    func perform(_ kind: Intervention.Kind, _ keys: [ProcessKey], session: String, process: String, memory: UInt64, reason: String, automatic: Bool,
                 deadline: TimeInterval? = nil, action: Watchdog.Action? = nil) {
        // 先记下用户的选择：其间到期的结束与强制结束都以此为准。
        if kind == .resume, !automatic { spared.formUnion(keys) }
        if kind == .terminate, !automatic { spared.subtract(keys) }
        let done: [ProcessKey]
        if kind == .pause {
            let result = ProcessControl.pause(keys)
            done = result.paused
            if !done.isEmpty {
                pauses.add(.init(date: Date(), keys: done, holders: result.holders, root: action?.root ?? 0, cause: action?.cause, session: session, process: process, memory: memory,
                                 reason: reason, automatic: automatic, deadline: deadline, condition: action?.condition ?? .always, sparesListeners: action?.sparesListeners ?? true, remindedAt: Date()))
            }
        } else {
            done = ProcessControl.perform(kind, keys)
            // 进程恢复或结束之后，才恢复等待它的 shell。
            _ = ProcessControl.perform(.resume, pauses.remove(keys))
        }
        guard !done.isEmpty else { return }
        if kind == .resume, !automatic { Task { await worker.exempt(done) } }
        if kind == .terminate {
            Task { [weak self] in
                // 数据库一类的程序需要一些时间写回数据。
                try? await Task.sleep(for: .seconds(15))
                ProcessControl.forceQuit(done.filter { self?.spared.contains($0) != true })
            }
        }
        let item = Intervention(date: Date(), kind: kind, session: session, process: process, pids: done.map(\.pid), starts: done.map(\.started),
                                memory: memory, reason: reason, automatic: automatic)
        log?.append(item)
        interventions = [item] + interventions.prefix(settings.value.watch.logCount - 1)
        if automatic { notifier?.post(item) }
        if visible, !automatic { restart() }
    }

    func sorted(by order: Order) -> [Row] { Self.sort(rows, by: order) }

    static func sort(_ rows: [Row], by order: Order) -> [Row] {
        rows.sorted { a, b in
            let x: Double, y: Double
            switch order {
            case .cpu: (x, y) = (a.usage.cpu.rounded(), b.usage.cpu.rounded())
            case .memory: (x, y) = (Double(a.usage.memory >> 20), Double(b.usage.memory >> 20))
            case .gpu: (x, y) = (a.usage.gpu.rounded(), b.usage.gpu.rounded())
            }
            return x == y ? a.name.localizedStandardCompare(b.name) == .orderedAscending : x > y
        }
    }
}

enum PerformanceFormat {
    static func percent(_ value: Double) -> String { value > 0 && value < 0.5 ? "<1%" : "\(Int(value.rounded()))%" }

    static func memory(_ bytes: UInt64) -> String {
        let mb = Double(bytes) / 1_048_576
        return mb >= 1000 ? String(format: "%.1f GB", mb / 1024) : "\(Int(mb.rounded())) MB"
    }

    static func title(_ item: Intervention) -> String { "\(action(item)) · \(item.session)" }

    /// 对哪个进程做了什么
    static func action(_ item: Intervention) -> String {
        let name = process(item.process, item.pids.count)
        switch item.kind {
        case .lowerPriority: return L("已降低优先级 \(name)")
        case .pause: return L("已暂停 \(name)")
        case .resume: return L("已恢复 \(name)")
        case .terminate: return L("已结束 \(name)")
        }
    }

    /// 同名进程不止一个时注明数量
    static func process(_ name: String, _ count: Int) -> String { count > 1 ? L("\(name)（\(count) 个进程）") : name }
}

struct PerformanceView: View {
    @ObservedObject var panel: PanelModel
    @ObservedObject var model: PerformanceModel
    var limit: Int
    @Environment(\.tones) private var tones
    @AppStorage("performanceOrder") private var order = PerformanceModel.Order.cpu
    @State private var showsAll = false

    private static var column: CGFloat { Layout.size(72) }
    private static let shown = 8

    var body: some View {
        let rows = model.sorted(by: order)
        VStack(spacing: 8) {
            totals(rows)
            // 正在暂停的与过去的干预是同一件事的两段，合为一张卡片
            if !model.paused.isEmpty || !model.interventions.isEmpty {
                VStack(alignment: .leading, spacing: 12) {
                    if !model.paused.isEmpty { pausedList }
                    if !model.paused.isEmpty, !model.interventions.isEmpty { Rule() }
                    if !model.interventions.isEmpty { history }
                }
                .padding(.horizontal, Layout.inset).padding(.vertical, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .card(tones, translucent: true)
            }
            VStack(spacing: 0) {
                header.padding(.horizontal, Layout.inset).frame(height: Layout.size(30))
                Rule().padding(.horizontal, Layout.inset)
                if rows.isEmpty {
                    Text(panel.snapshot.sessions.isEmpty ? L("当前没有打开的会话") : L("正在采样…"))
                        .foregroundStyle(.muted).frame(maxWidth: .infinity).padding(.vertical, 36)
                } else {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 0) {
                            ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                                if index > 0 { Rule().padding(.horizontal, Layout.inset) }
                                block(row)
                            }
                        }
                        .onGeometryChange(for: CGFloat.self, of: \.size.height) { panel.performanceHeight = $0 }
                    }
                    .scrollBounceBehavior(.basedOnSize).thinScroller(rounded: .bottom)
                    .frame(height: panel.visibleHeight(of: panel.performanceHeight, limit: limit))
                }
            }
            .card(tones, translucent: true)
        }
        .onAppear { model.visible = panel.visible }
        .onChange(of: panel.visible) { model.visible = panel.visible }
        .onDisappear { model.visible = false }
    }

    private func totals(_ rows: [PerformanceModel.Row]) -> some View {
        let info = ProcessInfo.processInfo, full = Double(info.activeProcessorCount * 100), whole = Double(max(info.physicalMemory, 1))
        let cpu = rows.reduce(0) { $0 + $1.usage.cpu }, memory = rows.reduce(0) { $0 + $1.usage.memory }, gpu = rows.reduce(0) { $0 + $1.usage.gpu }
        return HStack(spacing: 24) {
            Stat(title: "CPU", value: model.measured ? PerformanceFormat.percent(cpu) : "—", detail: L("满载为 \(info.activeProcessorCount * 100)%"), share: model.measured ? cpu / full : 0).help(L("本机共 \(info.activeProcessorCount) 核，每核以 100% 计"))
            Stat(title: L("内存"), value: PerformanceFormat.memory(memory), share: Double(memory) / whole, note: (model.system.pressureText, model.system.pressure != .normal))
                .help(L("系统的内存压力为 \(model.system.pressurePercent)%（\(model.system.pressure.title)），已用交换空间 \(PerformanceFormat.memory(model.system.swapUsed))"))
            Stat(title: "GPU", value: model.measured ? PerformanceFormat.percent(gpu) : "—", detail: L("满载为 100%"), share: model.measured ? gpu / 100 : 0)
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, Layout.inset).padding(.vertical, 12)
        .card(tones, translucent: true)
    }

    /// 由本应用暂停的进程，全部列出，直到恢复或结束。
    private var pausedList: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label(L("已暂停的进程"), systemImage: "pause.circle.fill").font(Layout.font(12, .semibold)).foregroundStyle(tones.waiting)
            ForEach(model.paused) { item in
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(PerformanceFormat.process(item.process, item.keys.count)).lineLimit(1).truncationMode(.middle)
                        Text("\(item.session)\(Layout.gap)\(PerformanceFormat.memory(item.memory))\(Layout.gap)\(item.date.formatted(.dateTime.hour().minute().locale(Language.current.locale)))")
                            .font(Layout.font(11)).foregroundStyle(.muted).lineLimit(1).truncationMode(.middle)
                    }
                    Spacer(minLength: 8)
                    Button(L("继续运行")) { control(.resume, item) }.fixedSize()
                    Button(L("结束进程")) { control(.terminate, item) }.fixedSize()
                }
                .font(Layout.font(12))
                .controlSize(.small)
                .help(item.reason)
            }
        }
    }

    private func control(_ kind: Intervention.Kind, _ item: PauseList.Item) {
        model.perform(kind, item.keys, session: item.$session, process: item.process, memory: item.memory, reason: kind == .resume ? Recorded.L("手动恢复") : Recorded.L("手动结束"), automatic: false)
    }

    /// 最近的干预，展开后可查看全部。
    private var history: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button { showsAll.toggle() } label: {
                HStack(spacing: 4) {
                    Text(L("干预记录"))
                    Image(systemName: "chevron.right").font(Layout.font(8, .semibold)).rotationEffect(.degrees(showsAll ? 90 : 0))
                    Spacer()
                    if showsAll { Text(L("共 \(model.interventions.count) 条")) }
                }
                .font(Layout.font(11)).foregroundStyle(.muted).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(showsAll ? L("已展开") : L("已收起"))
            if showsAll {
                ScrollView { LazyVStack(alignment: .leading, spacing: 8) { ForEach(model.interventions) { entry($0) } } }.thinScroller(outside: true).frame(maxHeight: 220)
            } else {
                ForEach(model.interventions.prefix(2)) { entry($0) }
            }
        }
    }

    private func entry(_ item: Intervention) -> some View {
        HStack(spacing: 12) {
            Text(PerformanceFormat.action(item)).lineLimit(1).truncationMode(.middle).layoutPriority(1)
            Text(item.session).font(Layout.font(11)).foregroundStyle(.muted).lineLimit(1).truncationMode(.tail)
            Spacer(minLength: 8)
            Text(item.date, format: .dateTime.month().day().hour().minute().locale(Language.current.locale)).font(Layout.font(11)).foregroundStyle(.muted).fixedSize()
        }
        .font(Layout.font(12))
        .help(L("\(item.reason)\n会话：\(item.session)\n占用内存：\(PerformanceFormat.memory(item.memory))"))
    }

    private var header: some View {
        HStack(spacing: 0) {
            Text(L("会话", "列")).frame(maxWidth: .infinity, alignment: .leading)
            sortButton("CPU", .cpu)
            sortButton(L("内存"), .memory)
            sortButton("GPU", .gpu)
        }
        .font(Layout.font(11))
        .foregroundStyle(.muted)
    }

    private func sortButton(_ title: String, _ key: PerformanceModel.Order) -> some View {
        Button { order = key } label: {
            HStack(spacing: 2) {
                if order == key { Image(systemName: "chevron.down").font(Layout.font(8, .bold)) }
                Text(title)
            }
            .frame(width: Self.column, alignment: .trailing)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .fontWeight(order == key ? .semibold : .regular)
        .help(L("按\(title)排序"))
        .accessibilityValue(order == key ? L("当前排序") : "")
    }

    private func block(_ row: PerformanceModel.Row) -> some View {
        let expanded = model.expanded.contains(row.id)
        return VStack(alignment: .leading, spacing: 4) {
            Button {
                if model.expanded.remove(row.id) == nil { model.expanded.insert(row.id) }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "chevron.right")
                        .font(Layout.font(9, .semibold)).foregroundStyle(.muted)
                        .rotationEffect(.degrees(expanded ? 90 : 0)).frame(width: 8)
                    ToolIcon(app: row.tool.rawValue, size: 16).foregroundStyle(.primary)
                    Text(row.name).fontWeight(.medium).lineLimit(1)
                    Spacer(minLength: 8)
                    figures(cpu: row.usage.cpu, memory: row.usage.memory, gpu: row.usage.gpu)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(expanded ? L("已展开") : L("已收起"))
            .help(L("\(row.name)\n共 \(row.usage.processes.count) 个进程"))
            if expanded {
                ForEach(row.usage.processes.prefix(Self.shown)) { process in
                    HStack(spacing: 6) {
                        Text(process.name).lineLimit(1).truncationMode(.middle)
                        Text(verbatim: "\(process.pid)").font(Layout.font(11)).foregroundStyle(.faint).monospacedDigit().lineLimit(1).fixedSize()
                        if process.paused { Badge(text: L("已暂停")) }
                        Spacer(minLength: 8)
                        figures(cpu: process.cpu, memory: process.memory, gpu: process.gpu)
                    }
                    .foregroundStyle(.muted)
                    .padding(.leading, 39)
                    .contentShape(Rectangle())
                    .accessibilityElement(children: .combine)
                    .contextMenu {
                        // 会话进程自身与 MCP 服务等不在此处提供操作：停掉它们会使整个会话失去响应。
                        if process.isCommand {
                            if process.paused {
                                Button(L("继续运行")) { control(.resume, process, row) }
                            } else {
                                Button(L("暂停")) { control(.pause, process, row) }
                            }
                            Button(L("结束进程")) { control(.terminate, process, row) }
                        }
                    }
                }
                let rest = row.usage.processes.dropFirst(Self.shown)
                if !rest.isEmpty {
                    HStack {
                        Text(L("其他 \(rest.count) 个进程"))
                        Spacer()
                        figures(cpu: rest.reduce(0) { $0 + $1.cpu }, memory: rest.reduce(0) { $0 + $1.memory }, gpu: rest.reduce(0) { $0 + $1.gpu })
                    }
                    .foregroundStyle(.muted)
                    .padding(.leading, 39)
                }
            }
        }
        .padding(.horizontal, Layout.inset).padding(.vertical, 8)
    }

    private func control(_ kind: Intervention.Kind, _ process: ProcessUsage, _ row: PerformanceModel.Row) {
        model.perform(kind, [process.key], session: row.$name, process: process.name, memory: process.memory, reason: Recorded.L("手动操作"), automatic: false)
    }

    private func figures(cpu: Double, memory: UInt64, gpu: Double) -> some View {
        HStack(spacing: 0) {
            Text(model.measured ? PerformanceFormat.percent(cpu) : "—").frame(width: Self.column, alignment: .trailing)
            Text(PerformanceFormat.memory(memory)).frame(width: Self.column, alignment: .trailing)
            Text(model.measured ? PerformanceFormat.percent(gpu) : "—").frame(width: Self.column, alignment: .trailing)
        }
        .font(Layout.font(12)).monospacedDigit().lineLimit(1)
    }
}
