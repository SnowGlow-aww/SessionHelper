import Darwin
import Foundation

struct FileStamp: Equatable {
    var inode: UInt64
    var size: UInt64
    var modified: Date
    var created: Date

    init?(_ path: String) {
        var s = stat()
        guard stat(path, &s) == 0 else { return nil }
        inode = UInt64(s.st_ino)
        size = UInt64(max(0, s.st_size))
        modified = Date(timespec: s.st_mtimespec)
        created = Date(timespec: s.st_birthtimespec)
    }
}

extension Date {
    init(timespec t: timespec) {
        self.init(timeIntervalSince1970: Double(t.tv_sec) + Double(t.tv_nsec) / 1e9)
    }

    init?(milliseconds value: Any?) {
        guard let ms = (value as? NSNumber)?.doubleValue, ms > 0 else { return nil }
        self.init(timeIntervalSince1970: ms / 1000)
    }
}

enum Files {
    static func names(in directory: String) -> [String] {
        (try? FileManager.default.contentsOfDirectory(atPath: directory)) ?? []
    }

    static func json(_ path: String) -> [String: Any]? {
        guard let data = FileManager.default.contents(atPath: path) else { return nil }
        return json(data)
    }

    static func json(_ data: Data) -> [String: Any]? {
        (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    }

    /// 读取 [from, to) 的内容。
    static func read(_ path: String, from: UInt64, to: UInt64) -> Data? {
        guard to > from, let handle = FileHandle(forReadingAtPath: path) else { return nil }
        defer { try? handle.close() }
        do {
            try handle.seek(toOffset: from)
            return try handle.read(upToCount: Int(to - from))
        } catch {
            return nil
        }
    }
}

extension Data {
    func holds(_ needle: StaticString) -> Bool {
        withUnsafeBytes { hay in
            guard let base = hay.baseAddress else { return false }
            return memmem(base, hay.count, needle.utf8Start, needle.utf8CodeUnitCount) != nil
        }
    }

    /// 以换行结尾的完整行，以及这些行占用的字节数。末尾不完整的一行留待下次。
    func completeLines() -> (lines: [Data], consumed: Int) {
        var lines: [Data] = []
        var consumed = 0
        withUnsafeBytes { bytes in
            guard let base = bytes.baseAddress else { return }
            while consumed < bytes.count, let hit = memchr(base + consumed, 0x0A, bytes.count - consumed) {
                let end = UnsafeRawPointer(hit) - base
                if end > consumed { lines.append(self[(startIndex + consumed)..<(startIndex + end)]) }
                consumed = end + 1
            }
        }
        return (lines, consumed)
    }
}

enum Processes {
    /// 进程的启动时间；进程不存在或已成为僵尸进程时返回 nil。
    static func startTime(of pid: Int32) -> Date? {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        guard pid > 0, sysctl(&mib, 4, &info, &size, nil, 0) == 0, size > 0,
              info.kp_proc.p_pid == pid, Int32(info.kp_proc.p_stat) != SZOMB else { return nil }
        let t = info.kp_proc.p_starttime
        return Date(timeIntervalSince1970: Double(t.tv_sec) + Double(t.tv_usec) / 1e6)
    }

    static func children(of pid: Int32) -> [Int32] {
        var capacity = 64
        while true {
            var pids = [Int32](repeating: 0, count: capacity)
            let count = Int(proc_listchildpids(pid, &pids, Int32(capacity * MemoryLayout<Int32>.stride)))
            if count < capacity { return Array(pids.prefix(max(0, count))) }
            capacity *= 2
        }
    }

    /// 进程的命令行参数；无权读取或进程已退出时返回 nil。
    static func arguments(of pid: Int32) -> [String]? {
        launch(of: pid) { count, strings in strings.split(separator: 0, maxSplits: count, omittingEmptySubsequences: false).prefix(count).map { String(decoding: $0, as: UTF8.self) } }
    }

    /// 进程启动时的环境变量，只取列明的
    static func environment(of pid: Int32, _ names: [String]) -> [String: String]? {
        launch(of: pid) { count, strings in
            var found: [String: String] = [:]
            for entry in strings.split(separator: 0, omittingEmptySubsequences: false).dropFirst(count) {
                guard let at = entry.firstIndex(of: 0x3D) else { continue }
                let name = String(decoding: entry[..<at], as: UTF8.self)
                if names.contains(name) { found[name] = String(decoding: entry[entry.index(after: at)...], as: UTF8.self) }
            }
            return found
        }
    }

    /// 内核记录的启动参数与环境变量，各项以零结尾，参数在前。
    private static func launch<Value>(of pid: Int32, _ read: (Int, ArraySlice<UInt8>) -> Value) -> Value? {
        var mib: [Int32] = [CTL_KERN, KERN_PROCARGS2, pid]
        var size = 0
        guard sysctl(&mib, 3, nil, &size, nil, 0) == 0, size > 4 else { return nil }
        var buffer = [UInt8](repeating: 0, count: size)
        guard sysctl(&mib, 3, &buffer, &size, nil, 0) == 0, size > 4 else { return nil }
        // 布局：参数个数（Int32）、可执行文件路径、若干补齐的零、各参数、各环境变量。
        let count = buffer.withUnsafeBytes { Int($0.loadUnaligned(as: Int32.self)) }
        var at = 4
        while at < size, buffer[at] != 0 { at += 1 }
        while at < size, buffer[at] == 0 { at += 1 }
        return read(count, buffer[at..<size])
    }
}
