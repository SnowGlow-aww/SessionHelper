import SwiftUI

/// 设置的读写。每次改动立即保存并生效。
@MainActor
final class SettingsStore: ObservableObject {
    @Published var value: AppSettings {
        didSet {
            guard value != oldValue else { return }
            Language.application = value.appearance.language.resolve()
            save()
        }
    }

    private let defaults: UserDefaults?
    private static let key = "settings"

    init(defaults: UserDefaults? = .standard, value: AppSettings? = nil) {
        self.defaults = defaults
        self.value = value ?? defaults?.data(forKey: Self.key).flatMap(AppSettings.merge) ?? AppSettings()
        // 测试与截图用的不影响应用的语言
        if defaults != nil { Language.application = self.value.appearance.language.resolve() }
    }

    private func save() {
        var clean = value
        clean.clamp()
        if let data = try? JSONEncoder().encode(clean) { defaults?.set(data, forKey: Self.key) }
    }

    /// 导出文件同时包含本应用与用量统计的设置。
    private struct File: Codable {
        var version = 1
        var app: AppSettings
        var usage: UsageSettings
    }

    func export(usage: UsageSettings) -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return (try? encoder.encode(File(app: value, usage: usage))) ?? Data()
    }

    /// 不是设置文件时返回 nil，不作更改；否则返回没有照搬的各项。文件中没有的项采用默认值。
    func load(_ data: Data, usage store: UsageStore) -> [String]? {
        guard let file = Files.json(data), let app = file["app"] as? [String: Any], let section = try? JSONSerialization.data(withJSONObject: app),
              var settings = AppSettings.merge(section) else { return nil }
        let notes = settings.adapt(replacing: value)
        // 更新方式关系到是否联网与自动安装。早先的文件没有这一项，沿用现有的，不悄悄改回自动安装
        if ((app["updates"] as? [String: Any])?["mode"] as? String).flatMap(AppSettings.UpdateMode.init) == nil { settings.updates.mode = value.updates.mode }
        value = settings
        if let usage = file["usage"] as? [String: Any], let section = try? JSONSerialization.data(withJSONObject: usage),
           var decoded = try? JSONDecoder().decode(UsageSettings.self, from: section) {
            // 缩短保留天数会清除较早的明细，文件中没有写明时沿用现有的。
            if usage["retainDays"] == nil { decoded.retainDays = store.settings.retainDays }
            store.settings = decoded
        }
        return notes
    }
}
