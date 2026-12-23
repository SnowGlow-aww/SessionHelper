import Foundation
import Security

/// 解开并核对安装包、换下已安装的应用、重新启动。路径均由外面给出，测试时使用临时文件夹中的假应用。
struct UpdateInstaller: Sendable {
    /// 已安装的应用
    var app: String
    /// 存放下载内容的临时文件夹
    var scratch = NSTemporaryDirectory()
    /// 打开应用的命令，其后接应用的路径：不带本进程的环境变量，也不抢占前台
    var opener = ["/usr/bin/env", "-i", "HOME=\(NSHomeDirectory())", "USER=\(NSUserName())", "LOGNAME=\(NSUserName())", "PATH=/usr/bin:/bin:/usr/sbin:/sbin", "/usr/bin/open", "-g"]
    /// 退出后才打开新版本的进程
    var process = getpid()
    /// 新版本不在运行达多少次（每次半秒），或虽在运行而多少次之后仍未就绪，即换回
    var patience = (absent: 20, silent: 1200)
    var team: @Sendable (String) -> String? = { UpdateInstaller.team(of: $0) }

    static let identifier = "com.amia.sessionhelper"
    /// 公开的安装包没有开发者签名；带有开发者签名的，是在本机构建的
    static let publisher: String? = nil
    private static let prefix = "SessionHelper-update-"
    /// 新版本就绪后在存放旧版本的文件夹中留下的标记
    static let marker = "started"

    private var parent: String { (app as NSString).deletingLastPathComponent }
    private var name: String { (app as NSString).lastPathComponent }

    // MARK: 能否安装

    enum Obstacle: Equatable {
        case place, folder, built
        var text: String {
            switch self {
            case .place: return L("应用在只读的位置运行，移入“应用程序”文件夹后才能自动安装。")
            case .folder: return L("没有权限更改应用所在的文件夹，只提醒，不自动安装。")
            case .built: return L("此应用由源码构建，只提醒，不自动安装。")
            }
        }
    }

    var obstacle: Obstacle? {
        // 从未移动过的下载，系统会换到随机的只读位置运行
        guard app.hasSuffix(".app"), !app.contains("/AppTranslocation/") else { return .place }
        let volume = try? URL(fileURLWithPath: parent).resourceValues(forKeys: [.volumeIsReadOnlyKey, .volumeSupportsSwapRenamingKey])
        if volume?.volumeIsReadOnly != false { return .place }
        if volume?.volumeSupportsSwapRenaming != true || access(parent, W_OK) != 0 || access(app, W_OK) != 0 { return .folder }
        return team(app).map { $0 == Self.publisher } ?? true ? nil : .built
    }

    /// 签名所属的开发者团队；临时签名的没有
    static func team(of path: String) -> String? {
        var code: SecStaticCode?, info: CFDictionary?
        guard SecStaticCodeCreateWithPath(URL(fileURLWithPath: path) as CFURL, [], &code) == errSecSuccess, let code,
              SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess else { return nil }
        return (info as? [String: Any])?[kSecCodeInfoTeamIdentifier as String] as? String
    }

    // MARK: 核对

    /// 新建只有本人可读写的文件夹
    func makeFolder(in parent: String? = nil, hidden: Bool = false) throws -> String {
        let path = "\(parent ?? scratch)/\(hidden ? "." : "")\(Self.prefix)\(UUID().uuidString)"
        do { try FileManager.default.createDirectory(atPath: path, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700]) } catch { throw UpdateProblem.disk }
        return path
    }

    /// 在给定的空文件夹中解开，逐项核对，返回其中的应用。
    func unpack(_ archive: String, in folder: String, version: String) throws -> String {
        // ditto 不会写到文件夹之外，也不会顺着链接写入
        guard Self.run("/usr/bin/ditto", ["-x", "-k", archive, folder]) else { throw UpdateProblem.contents }
        let names = Files.names(in: folder), fresh = "\(folder)/\(names.first ?? "")"
        guard names.count == 1, fresh.hasSuffix(".app"), Self.kind(fresh) == .typeDirectory else { throw UpdateProblem.contents }
        try checkLinks(fresh)
        let info = FileManager.default.contents(atPath: fresh + "/Contents/Info.plist").flatMap { try? PropertyListSerialization.propertyList(from: $0, format: nil) } as? [String: Any]
        guard info?["CFBundleIdentifier"] as? String == Self.identifier else { throw UpdateProblem.identifier }
        guard info?["CFBundleShortVersionString"] as? String == version else { throw UpdateProblem.version }
        try checkSignature(fresh)
        guard team(app).map({ $0 == team(fresh) }) ?? true else { throw UpdateProblem.team }
        return fresh
    }

    private static func kind(_ path: String) -> FileAttributeType? { (try? FileManager.default.attributesOfItem(atPath: path))?[.type] as? FileAttributeType }

    /// 只接受文件、文件夹，以及指向应用之内的相对链接。
    private func checkLinks(_ app: String) throws {
        guard let base = Self.resolved(app), let all = FileManager.default.enumerator(atPath: app) else { throw UpdateProblem.links }
        for case let name as String in all {
            let path = "\(app)/\(name)"
            switch Self.kind(path) {
            case .typeRegular, .typeDirectory: continue
            case .typeSymbolicLink:
                guard let target = try? FileManager.default.destinationOfSymbolicLink(atPath: path), !target.hasPrefix("/"), let end = Self.resolved(path), end.hasPrefix(base + "/") else { throw UpdateProblem.links }
            default: throw UpdateProblem.links
            }
        }
    }

    /// 逐级解析链接之后的实际位置；不存在的为 nil
    private static func resolved(_ path: String) -> String? {
        guard let end = realpath(path, nil) else { return nil }
        defer { free(end) }
        return String(cString: end)
    }

    private func checkSignature(_ app: String) throws {
        guard Self.run("/usr/bin/codesign", ["--verify", "--deep", "--strict", app]) else { throw UpdateProblem.signature }
    }

    private static func run(_ tool: String, _ arguments: [String]) -> Bool {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        (process.standardInput, process.standardOutput, process.standardError) = (FileHandle.nullDevice, FileHandle.nullDevice, FileHandle.nullDevice)
        guard (try? process.run()) != nil else { return false }
        process.waitUntilExit()
        return process.terminationStatus == 0
    }

    // MARK: 换入

    /// 把新版本放到已安装的应用旁边，使两者在同一磁盘上，返回所在的文件夹。此时尚未改动已安装的应用。
    func stage(_ fresh: String) throws -> String {
        guard let folder = try? makeFolder(in: parent, hidden: true) else { throw UpdateProblem.replace }
        do {
            do { try FileManager.default.copyItem(atPath: fresh, toPath: "\(folder)/\(name)") } catch { throw UpdateProblem.disk }
            try checkSignature("\(folder)/\(name)")
        } catch {
            discard(folder)
            throw error
        }
        return folder
    }

    /// 与已安装的应用互换，由系统一步完成，不会有应用不在原处的时刻。此后文件夹中是原来的版本，再次互换即换回。
    func swap(_ folder: String) throws {
        guard renamex_np("\(folder)/\(name)", app, UInt32(RENAME_SWAP)) == 0 else { throw UpdateProblem.replace }
    }

    func discard(_ folder: String) { try? FileManager.default.removeItem(atPath: folder) }

    /// 清除以前留下的文件夹。
    func sweep() {
        for name in Files.names(in: scratch) where name.hasPrefix(Self.prefix) { discard("\(scratch)/\(name)") }
        for name in Files.names(in: parent) where name.hasPrefix("." + Self.prefix) { discard("\(parent)/\(name)") }
    }

    // MARK: 重新启动

    /// 等本进程退出后打开新版本；新版本没有就绪的，换回原来的版本再打开。
    func relaunch(_ folder: String) throws {
        let helper = Process()
        helper.executableURL = URL(fileURLWithPath: "/bin/sh")
        helper.arguments = ["-c", Self.script, "sh", String(process), app, folder, String(patience.absent), String(patience.silent)] + opener
        helper.environment = ["PATH": "/usr/bin:/bin:/usr/sbin:/sbin"]
        helper.currentDirectoryURL = URL(fileURLWithPath: "/")
        (helper.standardInput, helper.standardOutput, helper.standardError) = (FileHandle.nullDevice, FileHandle.nullDevice, FileHandle.nullDevice)
        do { try helper.run() } catch { throw UpdateProblem.replace }
    }

    /// 参数：旧进程、应用、存放旧版本的文件夹、等待的次数（两项），其后为打开应用的命令。
    /// 旧进程刚退出时系统可能尚未登记，打开会失败，因此重试数次。
    private static let script = """
    pid=$1 app=$2 folder=$3 absent=$4 silent=$5; shift 5
    turn=0; while kill -0 "$pid" 2>/dev/null; do turn=$((turn + 1)); [ $turn -lt 600 ] || exit 1; sleep 0.2; done
    start() { turn=0; until "$@" "$app"; do turn=$((turn + 1)); [ $turn -lt 10 ] || return 1; sleep 0.5; done; }
    ready() { [ -e "$folder/\(marker)" ] || [ ! -d "$folder" ]; }
    running() { ps -axww -o pid=,comm= | while read -r id path; do case $path in "$app/Contents/MacOS/"*) echo "$id";; esac; done; }
    start "$@"
    gone=0 turn=0
    until ready || [ $gone -ge "$absent" ] || [ $turn -ge "$silent" ]; do
      sleep 0.5; turn=$((turn + 1))
      if [ -n "$(running)" ]; then gone=0; else gone=$((gone + 1)); fi
    done
    if ready; then rm -rf "$folder"; exit 0; fi
    for signal in TERM KILL; do
      left=$(running); [ -n "$left" ] || break
      kill -$signal $left; sleep 3
    done
    mv "$app" "$folder/failed" && { mv "$folder/${app##*/}" "$app" || mv "$folder/failed" "$app"; }
    start "$@"
    """
}
