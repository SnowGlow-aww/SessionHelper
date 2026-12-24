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
    /// 每隔多少秒查看一次旧进程是否已经退出
    var pace = 0.2
    var team: @Sendable (String) -> String? = { UpdateInstaller.team(of: $0) }

    static let identifier = "com.amia.sessionhelper"
    /// 公开的安装包以此团队的 Developer ID 证书签名（1.1.1 及更早的没有开发者签名）；带有其他团队签名的，是在本机构建的。
    /// 不能更换：已安装的只接受同一团队的新版本。build.sh 打包时据此核对
    static let publisher = "GLFD8764VU"
    /// Info.plist 中的标记，由 build.sh --package 写入。没有的是自行构建的，不以公开的版本替换
    static let published = "SessionHelperPackage"
    private static let prefix = "SessionHelper-update-"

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
        return team(app).map { $0 == Self.publisher } ?? true && Self.info(app)?[Self.published] as? Bool == true ? nil : .built
    }

    private static func info(_ app: String) -> [String: Any]? {
        FileManager.default.contents(atPath: app + "/Contents/Info.plist").flatMap { try? PropertyListSerialization.propertyList(from: $0, format: nil) } as? [String: Any]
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
        let info = Self.info(fresh)
        guard info?["CFBundleIdentifier"] as? String == Self.identifier else { throw UpdateProblem.identifier }
        guard info?["CFBundleShortVersionString"] as? String == version else { throw UpdateProblem.version }
        try checkSignature(fresh)
        guard team(app).map({ $0 == team(fresh) }) ?? true else { throw UpdateProblem.team }
        // 清单中的系统与架构不在签名之内，以应用本身所写的为准
        let minimum = AppVersion(info?["LSMinimumSystemVersion"] as? String ?? "0"), kinds = Bundle(path: fresh)?.executableArchitectures?.map(\.intValue) ?? []
        guard let minimum, let system = AppVersion.system, minimum <= system, kinds.contains(Release.machine == "arm64" ? NSBundleExecutableArchitectureARM64 : NSBundleExecutableArchitectureX86_64) else { throw UpdateProblem.system }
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

    /// 删除原来的版本，返回是否已不在原处。先改名：不会只删去一部分，而看护的脚本仍要以它换回
    func retire(_ folder: String) -> Bool {
        if rename(folder, folder + "-done") == 0 { discard(folder + "-done") }
        return !FileManager.default.fileExists(atPath: folder)
    }

    /// 清除以前留下的文件夹。
    func sweep() {
        for name in Files.names(in: scratch) where name.hasPrefix(Self.prefix) { discard("\(scratch)/\(name)") }
        for name in Files.names(in: parent) where name.hasPrefix("." + Self.prefix) { discard("\(parent)/\(name)") }
    }

    // MARK: 重新启动

    /// 旧进程是否仍在运行
    var isWaiting: Bool { kill(process, 0) == 0 }

    /// 等本进程退出后打开新版本；新版本没有就绪的，换回原来的版本再打开。返回等候中的脚本。
    /// record 为存有 pending 的记录：新版本清除 pending，即为就绪。
    @discardableResult func relaunch(_ folder: String, record: String) throws -> Process {
        let helper = Process()
        helper.executableURL = URL(fileURLWithPath: "/bin/sh")
        helper.arguments = ["-c", Self.script, "sh", String(process), app, folder, record, String(patience.absent), String(patience.silent), String(pace)] + opener
        // 没有写明语言时，ps 会把路径中的汉字改写为转义符号
        helper.environment = ["PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "en_US.UTF-8"]
        helper.currentDirectoryURL = URL(fileURLWithPath: "/")
        (helper.standardInput, helper.standardOutput, helper.standardError) = (FileHandle.nullDevice, FileHandle.nullDevice, FileHandle.nullDevice)
        do { try helper.run() } catch { throw UpdateProblem.replace }
        return helper
    }

    /// 命令行 --exchange <甲> <乙>：由系统一步互换，供脚本换回原来的版本时使用。
    static func exchange(_ arguments: [String]) -> Bool? {
        guard let flag = arguments.firstIndex(of: "--exchange"), arguments.count > flag + 2 else { return nil }
        return renamex_np(arguments[flag + 1], arguments[flag + 2], UInt32(RENAME_SWAP)) == 0
    }

    /// 参数：旧进程、应用、存放旧版本的文件夹、记录、等待的次数（两项）、查看旧进程的间隔，其后为打开应用的命令。
    /// 旧进程不论多久才退出都等候：此时新版本已经换入，须由此脚本看护。它刚退出时系统可能尚未登记，打开会失败，因此重试数次。
    /// 就绪与否只看记录中是否还有该文件夹。换回时它必定还在，原来的版本据此记下失败，不会反复安装。
    /// 磁盘已满时，新版本无从表明就绪，换回也不会成功，因此等候期间不时试写，不能写入的重新计次。
    /// 数据库在新版本启动之前留存一份：新版本改变了结构的，原来的版本不能读取，换回时一并恢复。
    private static let script = """
    pid=$1 app=$2 folder=$3 record=$4 absent=$5 silent=$6 pace=$7; shift 7
    old=$folder/${app##*/} data=${record%/*} kept=$folder/data
    while kill -0 "$pid" 2>/dev/null; do sleep "$pace"; done
    mkdir "$kept" && cp -cp "$data"/usage.db* "$kept" || rm -rf "$kept"
    start() { turn=0; until "$@" "$app"; do turn=$((turn + 1)); [ $turn -lt 10 ] || return 1; sleep 0.5; done; }
    ready() { [ ! -d "$folder" ] || { [ -r "$record" ] && ! grep -qF "${folder##*/}" "$record"; }; }
    running() { ps -axww -o pid=,comm= | while read -r id path; do case $path in */Contents/MacOS/*) [ "$path" -ef "$app/Contents/MacOS/${path##*/}" ] && echo "$id";; esac; done; }
    writable() { mkdir -p "$folder-try" && rmdir "$folder-try"; }
    edition() { sqlite3 "$1/usage.db" 'PRAGMA user_version'; }
    start "$@"
    gone=0 turn=0 left= stopped=
    until ready || [ $gone -ge "$absent" ] || [ $turn -ge "$silent" ]; do
      sleep 0.5; turn=$((turn + 1))
      [ $((turn % ((silent + 9) / 10))) -ne 0 ] || writable || turn=0
      [ -n "$left" ] && kill -0 $left || left=$(running)
      if [ -n "$left" ]; then gone=0; else gone=$((gone + 1)); fi
    done
    if ! ready; then
      for signal in TERM KILL; do
        left=$(running); [ -n "$left" ] || break
        stopped=1; kill -$signal $left; sleep 3
      done
    fi
    if ready; then
      rm -rf "$folder"
      [ -z "$stopped" ] || start "$@"
      exit 0
    fi
    if "$old/Contents/MacOS/SessionHelper" --exchange "$old" "$app" || { mv "$app" "$folder/failed" && { mv "$old" "$app" || { mv "$folder/failed" "$app"; false; }; }; }; then
      if [ -d "$kept" ] && [ "$(edition "$data")" != "$(edition "$kept")" ]; then
        mkdir "$folder/newer" && mv "$data"/usage.db* "$folder/newer" && mv "$kept"/usage.db* "$data" || mv "$folder/newer"/* "$data"
      fi
    fi
    start "$@"
    """
}
