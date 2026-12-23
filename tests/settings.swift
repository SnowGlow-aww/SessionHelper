import Foundation
@testable import SessionHelper

func testSettings() {
    var changed = AppSettings()
    changed.menuBar.items = [.cpu, .memory]; changed.watch.leak = .terminate; changed.alerts.quietHours = true; changed.panel.openingPage = .usage
    let data = try! JSONEncoder().encode(changed)
    check(AppSettings.merge(data) == changed, "导出后可原样导入")
    check(AppSettings.merge(Data("{\"panel\":{\"width\":600,\"textSize\":\"enormous\"},\"unknown\":1,\"watch\":{\"cpuPercent\":\"x\",\"leakMinutes\":9}}".utf8)).map { [$0.panel.width, $0.watch.leakMinutes, $0.watch.cpuPercent] } == [600, 9, 85],
          "无法识别的项采用默认值，不影响其他项")
    check(AppSettings.merge(Data("[]".utf8)) == nil && AppSettings.merge(Data("x".utf8)) == nil, "不是设置文件时拒绝导入")
    let mended = AppSettings.merge(Data("{\"appearance\":{\"themes\":[{\"id\":\"x\",\"name\":\"残缺\",\"light\":{\"text\":\"#123456\",\"ground\":\"red\"}},{\"name\":\"没有编号\"},7]},\"menuBar\":{\"items\":[\"cpu\",\"unknown\"]}}".utf8))
    check(mended?.appearance.themes.map(\.name) == ["残缺"] && mended?.appearance.themes[0].light.text == "#123456" && mended?.appearance.themes[0].light.ground == Theme.builtIn[0].light.ground
          && mended?.menuBar.items == [.cpu], "列表中无法识别的元素略去，缺少的颜色取默认值")
    let older = AppSettings.merge(Data("{\"panel\":{\"width\":480,\"textSize\":\"large\"}}".utf8))
    check(older?.panel.fonts == AppSettings.TextSize.large.fonts && older?.panel.width == 560 && AppSettings.merge(Data("{\"panel\":{\"width\":500,\"textSize\":\"small\"}}".utf8))?.panel.width == 500, "沿用早先版本的文字大小")
    var wild = AppSettings(); wild.watch.cpuPercent = 9000; wild.panel.width = 1; wild.panel.pages = []; wild.menuBar.items = [.cpu, .cpu]; wild.clamp()
    check(wild.watch.cpuPercent == 100 && wild.panel.width == 420 && wild.panel.pages == [.sessions] && wild.menuBar.items == [.cpu], "超出范围的数值予以修正")
    // 桌面版（Windows 与 Linux）的设置文件与本应用的导出文件格式相同，可直接相互导入
    let samples = (#filePath as NSString).deletingLastPathComponent + "/../desktop/fixtures/settings/"
    let traveled = ["desktop", "macos"].map { name -> Bool in
        guard let file = Files.json(samples + name + ".json"), let app = file["app"].flatMap({ try? JSONSerialization.data(withJSONObject: $0) }), let usage = file["usage"].flatMap({ try? JSONSerialization.data(withJSONObject: $0) }),
              let settings = AppSettings.merge(app), let stats = try? JSONDecoder().decode(UsageSettings.self, from: usage), let first = (try? JSONEncoder().encode(settings)).flatMap(Files.json), let second = (try? JSONEncoder().encode(stats)).flatMap(Files.json) else { return false }
        return NSDictionary(dictionary: file).isEqual(to: ["app": first, "usage": second, "version": 1])
    }
    check(traveled == [true, true], "桌面版的设置文件导入再导出后内容相同 \(traveled)")
    // 其中的文件夹未必在本机
    let place = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/folders"
    try! FileManager.default.createDirectory(atPath: place, withIntermediateDirectories: true)
    var present = AppSettings(); present.backups.folder = "/Volumes/没有接上/备份"
    func adapted(_ claude: String, _ backups: String) -> [String] {
        var given = AppSettings(); given.tools.claudeFolder = claude; given.backups.folder = backups
        let notes = given.adapt(replacing: present)
        return [given.tools.claudeFolder, given.backups.folder, String(notes.count)]
    }
    check(adapted("C:\\Users\\x\\claude", "D:\\Backups") == ["", present.backups.folder, "2"] && adapted("/home/x/没有", "") == ["", "", "1"], "导入的设置中，本机没有的文件夹不照搬")
    check(adapted(place, place) == [place, place, "0"] && adapted("", present.backups.folder) == ["", present.backups.folder, "0"], "存在的，以及与现在相同的照常采用")
    MainActor.assumeIsolated {
        let store = SettingsStore(defaults: nil), usage = UsageStore(client: UsageClient(backend: DemoBackend()))
        let notes = store.load(Data("{\"app\":{\"tools\":{\"claudeFolder\":\"C:\\\\x\"},\"backups\":{\"folder\":\"\(place)\"}}}".utf8), usage: usage)
        check(notes?.count == 1 && notes![0].contains("C:\\x") && store.value.tools.claudeFolder.isEmpty && store.value.backups.folder == place, "导入后告知没有照搬的各项 \(notes ?? [])")
        check(store.load(Data("{}".utf8), usage: usage) == nil && store.value.backups.folder == place, "不是设置文件时不作更改")
        store.value.updates.mode = .off
        let modes = ["", "\"updates\":{}", "\"updates\":{\"mode\":\"often\"}", "\"updates\":{\"mode\":\"notify\"}"].map { store.load(Data("{\"app\":{\($0)}}".utf8), usage: usage) == nil ? nil : store.value.updates.mode }
        check(modes == [.off, .off, .off, .notify], "导入的文件没有写明更新方式时，沿用现有的 \(modes)")
    }
    var watch = AppSettings.Watch(); AppSettings.Preset.full.apply(to: &watch)
    check(AppSettings.Preset.current(watch) == .full && AppSettings.Preset.current(AppSettings.Watch()) == .notify, "识别快捷设置")
    check(watch.cpu == .notify, "自动干预不涉及处理器空转")
    let lowering = AppSettings.merge(Data(#"{"watch":{"leak":"pause","leftover":"terminate","sessionLimit":"pause","shortage":"terminate","cpu":"lowerPriority","gpu":"lowerPriority"}}"#.utf8))!.watch
    check([lowering.cpu, lowering.gpu] == [.notify, .notify], "早先设为降低优先级的，改为仅提醒")
    watch.leftover = .pause
    check(AppSettings.Preset.current(watch) == nil, "改动后为自定义")

    var calendar = Calendar(identifier: .gregorian); calendar.timeZone = TimeZone(secondsFromGMT: 0)!
    func at(_ hour: Int) -> Date { Date(timeIntervalSince1970: Double(hour) * 3600) }
    var alerts = AppSettings.Alerts(); alerts.quietHours = true
    check([22, 23, 3, 8].map { AppSettings.inQuietHours(alerts, at: at($0), calendar: calendar) } == [false, true, true, false], "免打扰时段可跨越零点")
    alerts.quietFrom = 13 * 60; alerts.quietTo = 14 * 60
    check([12, 13, 14].map { AppSettings.inQuietHours(alerts, at: at($0), calendar: calendar) } == [false, true, false], "免打扰时段在同一天内")

    Language.$override.withValue(.english) {
        check(Theme.builtIn.map(\.title) == ["Cool Gray", "Graphite", "Warm Paper", "Mint", "High Contrast"] && Theme.builtIn[0].name == "冷灰", "内置主题只在显示时翻译，保存的名称不变")
        check(AppSettings.BackupSchedule.off.title == "Off" && [1, 2].map { unitLabel(L("份"), $0) } == ["backup", "backups"] && unitLabel(L("秒"), 1) == "sec", "英文的单位区分单复数")
    }
    check(Theme.builtIn[0].title == "冷灰" && AppSettings.BackupSchedule.off.title == "关闭" && unitLabel(L("份"), 1) == "份", "中文界面的文字不变")
}

/// 下拉菜单的各项：文字、对勾与分隔线，点选后得到其序号
@MainActor func testSelectMenu() {
    let select = SelectMenu(), menu = select.make([("柱形图", false), ("曲线面积图", false), ("其他", true)], chosen: 1)
    check(menu.items.map(\.title) == ["柱形图", "曲线面积图", "", "其他"] && menu.items.map(\.isSeparatorItem) == [false, false, true, false], "每个选项恰有一行")
    check(menu.items.map(\.state) == [.off, .on, .off, .off] && menu.items.allSatisfy { $0.isSeparatorItem || $0.isEnabled }, "只有当前的一项带对勾")
    let last = menu.items[3]
    _ = (last.target as? NSObject)?.perform(last.action, with: last)
    check(select.picked == 2 && menu.items.map(\.state) == [.off, .on, .off, .off], "点选后得到该项，菜单本身不变")
}

func testBackup() {
    let base = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/backup"
    let data = base + "/data", cloud = base + "/cloud/SessionHelper"
    let fm = FileManager.default
    try! fm.createDirectory(atPath: data, withIntermediateDirectories: true)
    func sql(_ path: String, _ text: String) -> String {
        let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3"); p.arguments = [path, text]
        let out = Pipe(); p.standardOutput = out; try! p.run()
        let result = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self); p.waitUntilExit()
        return result.trimmingCharacters(in: .whitespacesAndNewlines)
    }
    func rows(_ path: String = NSTemporaryDirectory() + "sessionhelper-tests-\(getpid())/backup/data/usage.db") -> String { sql(path, "SELECT count(*) FROM proxy_request_logs") }
    func reason(_ body: () throws -> Void) -> String { do { try body(); return "" } catch { return error.localizedDescription } }
    _ = sql(data + "/usage.db", "PRAGMA journal_mode=WAL; PRAGMA user_version=31; CREATE TABLE proxy_request_logs(x); CREATE TABLE usage_daily_rollups(x); INSERT INTO proxy_request_logs VALUES (1),(2),(3);")
    write(data + "/interventions.jsonl", "旧记录\n")
    let backup = Backup(data: data, folder: cloud, machine: "甲 aaaaaa")
    let settings = Data("{\"app\":{}}".utf8)
    let first = try! backup.create(.init(), settings: settings, now: Date(timeIntervalSince1970: 1_000_000))
    check(fm.fileExists(atPath: first) && (try! backup.list()).count == 1 && Files.names(in: cloud + "/甲 aaaaaa").count == 1, "建立备份，且不留下临时文件")
    _ = sql(data + "/usage.db", "INSERT INTO proxy_request_logs VALUES (4);")
    let restored = try! backup.prepareRestore(try! backup.list()[0], .init())
    try! backup.keepSettings(Data("现有设置".utf8))
    check(restored == settings && rows() == "4", "恢复先作准备，不影响正在使用的数据库")
    backup.finishRestore()
    check(rows() == "3", "下次启动时换入备份中的数据库")
    let previous = Files.names(in: data).first { $0.hasPrefix("恢复前") } ?? ""
    check(rows("\(data)/\(previous)/usage.db") == "4" && fm.contents(atPath: "\(data)/\(previous)/settings.json") == Data("现有设置".utf8), "原有数据与设置保留在“恢复前”文件夹")
    check(backup.undoRestore() && rows() == "4" && !backup.undoRestore(), "恢复的数据库无法打开时可换回原有的，且只换一次")

    let other = Backup(data: data, folder: cloud, machine: "乙 bbbbbb")
    for day in 1...4 { _ = try! other.create(.init(), settings: settings, now: Date(timeIntervalSince1970: 2_000_000 + Double(day) * 86400)) }
    let older = try! backup.create(.init(), settings: settings, now: Date(timeIntervalSince1970: 500_000))
    try! backup.prune(keeping: 1, keep: older)
    let left = try! backup.list()
    check(left.filter(backup.isLocal).map(\.path) == [older] && left.filter(other.isLocal).count == 4, "清理只涉及本机的备份，且不删除刚建立的")

    check(Backup(data: data, folder: cloud, machine: "改名后 aaaaaa").isLocal(left.first { $0.path == older }!), "更改电脑名称后仍能认出本机的备份")
    check(Backup.machineName.split(separator: " ").last?.count == 6, "本机编号")

    write(cloud + "/别的文件.zip", "x"); write(cloud + "/SessionHelper 随手写的.zip", "x")
    check((try! backup.list()).count == 5, "只识别本应用建立的备份")
    let broken = cloud + "/甲 aaaaaa/SessionHelper 2026-01-01 000000+0800.zip"
    write(broken, "不是压缩文件")
    check(!reason { _ = try backup.prepareRestore(try backup.list().first { $0.path == broken }!, .init()) }.isEmpty && rows() == "4", "损坏的备份无法恢复，现有数据不变")
    for (name, text, expected) in [("较新", "PRAGMA user_version=32; CREATE TABLE proxy_request_logs(x); CREATE TABLE usage_daily_rollups(x);", "更新版本"), ("无关", "CREATE TABLE t(x);", "不是用量数据库")] {
        let folder = base + "/\(name)"
        try! fm.createDirectory(atPath: folder, withIntermediateDirectories: true)
        _ = sql(folder + "/usage.db", text)
        let made = Backup(data: folder, folder: base + "/\(name)-云"), path = try! made.create(.init(), settings: settings)
        check(reason { _ = try backup.prepareRestore(.init(path: path, date: Date(), size: 0, remote: false), .init()) }.contains(expected), "\(name)的数据库予以拒绝")
    }
    write(cloud + "/甲 aaaaaa/.SessionHelper 2026-02-01 000000+0800.zip.icloud", "x")
    check((try! backup.list()).first?.remote == true, "识别尚未下载的云端备份")
}

func testHiddenSessions() {
    final class Fixed: SessionSource {
        func sessions(now: Date) -> [SessionInfo] { ["甲", "乙"].map { SessionInfo(id: $0, tool: .claude, pid: 1, name: $0, state: .busy, use: ModelUse(), workflows: [], agents: []) } }
    }
    var settings = AppSettings(); settings.sessions.hidden = ["乙"]
    let snapshot = SessionHelper.Scanner(sources: [Fixed()]).scan(settings: settings)
    check(snapshot.sessions.map(\.name) == ["甲"] && snapshot.hidden.map(\.name) == ["乙"] && snapshot.runningSessions == 1, "隐藏的会话不显示、不计数，但单独保留以判断进程归属")
}
