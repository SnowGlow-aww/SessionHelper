import Darwin
import Foundation

/// 当前用户的一个进程。
struct RunningProcess: Hashable {
    var pid: Int32
    /// 可执行文件名，系统只保留前 16 个字节。
    var name: String
    var started: Date
    var parent: Int32 = 0
}

/// 查询进程打开的文件。只读取内核记录，不打开也不锁定相应文件，因此不影响对方。
enum OpenFiles {
    /// 名称符合条件的进程。一次系统调用取得全部，每两秒执行一次也可忽略不计。
    static func processes(where matches: (String) -> Bool) -> [RunningProcess] {
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_UID, Int32(bitPattern: getuid())]
        let stride = MemoryLayout<kinfo_proc>.stride
        var size = 0
        guard sysctl(&mib, 4, nil, &size, nil, 0) == 0, size > 0 else { return [] }
        // 两次调用之间可能又有新进程，留出余量。
        var list = [kinfo_proc](repeating: kinfo_proc(), count: size / stride + 32)
        size = list.count * stride
        guard sysctl(&mib, 4, &list, &size, nil, 0) == 0 else { return [] }
        return list.prefix(size / stride).compactMap { info in
            guard Int32(info.kp_proc.p_stat) != SZOMB else { return nil }
            let name = withUnsafeBytes(of: info.kp_proc.p_comm) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
            guard matches(name) else { return nil }
            let t = info.kp_proc.p_starttime
            return RunningProcess(pid: info.kp_proc.p_pid, name: name,
                                  started: Date(timeIntervalSince1970: Double(t.tv_sec) + Double(t.tv_usec) / 1e6), parent: info.kp_eproc.e_ppid)
        }
    }

    /// 进程以可写方式打开的普通文件。仅用于监视变化而打开的文件是只读的，不在其中。
    static func writable(by pid: Int32) -> [String] {
        let stride = MemoryLayout<proc_fdinfo>.stride
        var list: [proc_fdinfo] = []
        var capacity = 256
        while true {
            list = [proc_fdinfo](repeating: proc_fdinfo(), count: capacity)
            let used = Int(proc_pidinfo(pid, PROC_PIDLISTFDS, 0, &list, Int32(capacity * stride)))
            guard used > 0 else { return [] }
            if used < capacity * stride {
                list.removeLast(capacity - used / stride)
                break
            }
            capacity *= 2
        }
        var paths: [String] = []
        for fd in list where fd.proc_fdtype == UInt32(PROX_FDTYPE_VNODE) {
            var info = vnode_fdinfowithpath()
            let size = Int32(MemoryLayout<vnode_fdinfowithpath>.stride)
            guard proc_pidfdinfo(pid, fd.proc_fd, PROC_PIDFDVNODEPATHINFO, &info, size) == size,
                  info.pfi.fi_openflags & UInt32(FWRITE) != 0,
                  info.pvip.vip_vi.vi_stat.vst_mode & S_IFMT == S_IFREG else { continue }
            paths.append(path(in: info.pvip))
        }
        return paths
    }

    /// 内核记录的路径不含符号链接，比较之前须先将给定的路径化为同样的形式。
    static func resolved(_ path: String) -> String {
        guard let found = realpath(path, nil) else { return path }
        defer { free(found) }
        return String(cString: found)
    }

    static func contains(_ folder: String, _ path: String) -> Bool {
        path == folder || path.hasPrefix(folder + "/")
    }

    /// 进程的当前文件夹。
    static func workingDirectory(of pid: Int32) -> String? {
        var info = proc_vnodepathinfo()
        let size = Int32(MemoryLayout<proc_vnodepathinfo>.stride)
        guard proc_pidinfo(pid, PROC_PIDVNODEPATHINFO, 0, &info, size) == size else { return nil }
        let found = path(in: info.pvi_cdir)
        return found.isEmpty ? nil : found
    }

    static func executable(of pid: Int32) -> String? {
        var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        return proc_pidpath(pid, &buffer, UInt32(buffer.count)) > 0 ? String(cString: buffer) : nil
    }

    private static func path(in info: vnode_info_path) -> String {
        withUnsafeBytes(of: info.vip_path) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
    }
}
