//! 解读 `/proc` 等处的文字。都不读取文件、不依赖系统，因此可在任何系统上以样例测试（`tests/linux/main.rs`）。

use crate::contract::ProcessKey;
use std::collections::HashMap;

/// `/proc/<pid>/stat` 的时间单位：每秒的滴答数。内核对外固定为 100（x86 与 ARM 相同），与编译时的 HZ 无关
pub const TICKS: u64 = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Stat {
    /// 至多 15 个字节，可能截断；其中可以有空格与括号
    pub name: String,
    pub state: u8,
    pub parent: u32,
    /// 进程会话号（getsid）
    pub session: i32,
    /// 控制终端；没有时为零
    pub terminal: i32,
    pub kernel: bool,
    /// 以下三项为滴答数
    pub own: u64,
    pub total: u64,
    pub started: u64,
    /// 名称恰为 15 个字节，可能已截断
    pub cut: bool,
}

/// 向内核询问全部已连接的 UNIX 套接字，附名称与对方的编号（sock_diag(7)）。编号即 `/proc/<pid>/fd` 中 `socket:[…]` 的一个
pub fn ask_sockets() -> Vec<u8> {
    const SOCK_DIAG_BY_FAMILY: u16 = 20;
    const REQUEST_ALL: u16 = 0x301;
    const UNIX: u8 = 1;
    const CONNECTED: u32 = 1 << 1;
    const NAME_AND_PEER: u32 = 1 | 4;
    let mut out = Vec::new();
    out.extend(40u32.to_ne_bytes());
    out.extend(SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    out.extend(REQUEST_ALL.to_ne_bytes());
    out.extend([0; 8]);
    out.extend([UNIX, 0, 0, 0]);
    for value in [CONNECTED, 0, NAME_AND_PEER, 0, 0] {
        out.extend(value.to_ne_bytes());
    }
    out
}

/// 解读应答的一段：把名称符合 wanted 的一端的对方加入 found。返回是否还有后续；内核报告错误或内容不完整时为 `None`
pub fn sockets(mut data: &[u8], wanted: impl Fn(&[u8]) -> bool, found: &mut Vec<u64>) -> Option<bool> {
    const ERROR: u16 = 2;
    const DONE: u16 = 3;
    const NAME: u16 = 0;
    const PEER: u16 = 2;
    let short = |data: &[u8], at: usize| Some(u16::from_ne_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let long = |data: &[u8], at: usize| Some(u32::from_ne_bytes(data.get(at..at + 4)?.try_into().ok()?));
    while !data.is_empty() {
        let length = long(data, 0)? as usize;
        let message = data.get(..length).filter(|_| length >= 16)?;
        match short(message, 4)? {
            DONE => return Some(false),
            ERROR => return None,
            _ => {}
        }
        // 各项之前有 16 字节的开头与 16 字节的 unix_diag_msg；各项的长度含其自身的 4 字节，补足四字节后为下一项
        let (mut rest, mut named, mut peer) = (message.get(32..)?, false, None);
        while rest.len() >= 4 {
            let size = usize::from(short(rest, 0)?);
            let value = rest.get(4..size)?;
            match short(rest, 2)? {
                NAME => named = wanted(value.strip_suffix(b"\0").unwrap_or(value)),
                PEER => peer = long(value, 0),
                _ => {}
            }
            rest = rest.get(size.next_multiple_of(4)..).unwrap_or_default();
        }
        found.extend(peer.filter(|peer| named && *peer != 0).map(u64::from));
        data = data.get(length.next_multiple_of(4)..).unwrap_or_default();
    }
    Some(true)
}

/// 套接字的名称是否为桌面的显示服务：运行时文件夹中的 `wayland-…`，或 `DISPLAY` 所指的 X 服务器。后者也可以是抽象的名称，以零开头。
/// 测试所用的虚拟显示（Xvfb）另有编号，不在其中
pub fn is_display(name: &[u8], runtime: &str, wayland: Option<&str>, screen: Option<u32>) -> bool {
    let Ok(name) = std::str::from_utf8(name) else { return false };
    let in_runtime = name.strip_prefix(runtime.trim_end_matches('/')).is_some_and(|rest| rest.starts_with("/wayland-"));
    in_runtime || wayland.is_some_and(|wayland| wayland.starts_with('/') && wayland == name) || screen.is_some_and(|screen| name.trim_start_matches('\0') == format!("/tmp/.X11-unix/X{screen}"))
}

fn number<T: std::str::FromStr>(text: &[u8]) -> Option<T> {
    std::str::from_utf8(text).ok()?.trim().parse().ok()
}

pub fn stat(text: &[u8]) -> Option<Stat> {
    // 名称中可能有括号，因此以最后一个右括号为界
    let (open, close) = (text.iter().position(|b| *b == b'(')?, text.iter().rposition(|b| *b == b')')?);
    let name = text.get(open + 1..close)?;
    let mut fields = [&b""[..]; 20];
    let mut rest = text[close + 1..].split(|b| b.is_ascii_whitespace()).filter(|part| !part.is_empty());
    for field in &mut fields {
        *field = rest.next()?;
    }
    // fields[0] 为手册中的第 3 项
    let at = |index: usize| number::<u64>(fields[index - 3]);
    let own = at(14)? + at(15)?;
    const KERNEL_THREAD: u64 = 0x0020_0000;
    Some(Stat {
        name: String::from_utf8_lossy(name).trim_end_matches('\u{fffd}').to_string(),
        state: *fields[0].first()?,
        parent: number(fields[1])?,
        session: number(fields[3])?,
        terminal: number(fields[4])?,
        kernel: at(9)? & KERNEL_THREAD != 0,
        own,
        // 已回收的子进程的时间为有符号数，旧内核上偶有负值
        total: own + number::<i64>(fields[13])?.max(0) as u64 + number::<i64>(fields[14])?.max(0) as u64,
        started: at(22)?,
        cut: name.len() == 15,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Status {
    /// 有效用户
    pub user: u32,
    /// 独占的内存，含已换出的（字节）
    pub memory: u64,
}

/// `io` 中写入的字节数，含写往管道与套接字的
pub fn written(text: &[u8]) -> Option<u64> {
    text.split(|b| *b == b'\n').find_map(|line| line.strip_prefix(b"wchar: ")).and_then(number)
}

pub fn status(text: &[u8]) -> Option<Status> {
    let (mut user, mut anonymous, mut swapped, mut resident) = (None, None, 0, 0);
    let kilobytes = |value: &[u8]| number::<u64>(value.strip_suffix(b" kB").unwrap_or(value)).unwrap_or(0) * 1024;
    for line in text.split(|b| *b == b'\n') {
        match line.first() {
            Some(b'U') => {
                if let Some(value) = line.strip_prefix(b"Uid:") {
                    user = value.split(|b| b.is_ascii_whitespace()).filter(|part| !part.is_empty()).nth(1).and_then(number);
                }
            }
            Some(b'R') => {
                if let Some(value) = line.strip_prefix(b"RssAnon:") {
                    anonymous = Some(kilobytes(value));
                }
            }
            Some(b'V') => {
                if let Some(value) = line.strip_prefix(b"VmSwap:") {
                    swapped = kilobytes(value);
                } else if let Some(value) = line.strip_prefix(b"VmRSS:") {
                    resident = kilobytes(value);
                }
            }
            _ => {}
        }
    }
    // 个别容器中没有 RssAnon，以全部常驻内存代替
    Some(Status { user: user?, memory: anonymous.unwrap_or(resident) + swapped })
}

/// 参数以 NUL 分隔。程序改写自己的名称后，末尾会留下许多空项
pub fn arguments(text: &[u8]) -> Vec<String> {
    let end = text.iter().rposition(|b| *b != 0).map_or(0, |last| last + 1);
    if end == 0 {
        return vec![];
    }
    text[..end].split(|b| *b == 0).map(|part| String::from_utf8_lossy(part).into_owned()).collect()
}

/// 只取列明的变量；同名的以在前的为准
pub fn environment(text: &[u8], names: &[&str]) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for entry in text.split(|b| *b == 0) {
        let Some(at) = entry.iter().position(|b| *b == b'=') else { continue };
        if let Some(name) = names.iter().find(|name| name.as_bytes() == &entry[..at]) {
            found.entry(name.to_string()).or_insert_with(|| String::from_utf8_lossy(&entry[at + 1..]).into_owned());
        }
    }
    found
}

/// 由桌面环境单独启动的应用所在的单元。除 app-* 外，终端的每个标签页、tmux 的每个窗格与 Snap 应用也各有自己的单元；
/// 登录会话（session-*.scope）与 `systemd-run` 建立的不在此列
pub fn application(cgroup: &str) -> Option<String> {
    const PREFIXES: [&str; 7] = ["app-", "vte-spawn-", "tmux-spawn-", "tab(", "snap.", "kitty-", "dbus-:"];
    let unit = |part: &&str| PREFIXES.iter().any(|prefix| part.starts_with(prefix)) && (part.ends_with(".scope") || part.ends_with(".service"));
    cgroup.lines().filter_map(|line| line.splitn(3, ':').nth(2)).find_map(|path| path.rsplit('/').find(unit)).map(str::to_string)
}

/// `fdinfo` 中的 flags 为八进制，末两位为 1 或 2 时可写
pub fn writable(fdinfo: &str) -> bool {
    let flags = fdinfo.lines().find_map(|line| line.strip_prefix("flags:")).and_then(|value| u64::from_str_radix(value.trim(), 8).ok());
    flags.is_some_and(|flags| matches!(flags & 3, 1 | 2))
}

/// `/proc/locks` 中已取得的锁：文件的编号与持有者。以打开的文件为单位的锁（OFDLCK）不知道是谁，进程号为 -1
pub fn locks(text: &str) -> Vec<(u64, i32)> {
    let one = |line: &str| {
        let mut parts = line.split_ascii_whitespace().skip(1);
        // “->”开头的正在等待
        if parts.next()? == "->" {
            return None;
        }
        let owner = parts.nth(2)?.parse().ok()?;
        Some((parts.next()?.rsplit(':').next()?.parse().ok()?, owner))
    };
    text.lines().filter_map(one).collect()
}

/// `/proc/net/tcp` 与 `tcp6` 中正在监听的：用户与套接字的编号
pub fn listeners(text: &str) -> Vec<(u32, u64)> {
    let one = |line: &str| {
        let mut parts = line.split_ascii_whitespace().skip(3);
        if parts.next()? != "0A" {
            return None;
        }
        let user = parts.nth(3)?.parse().ok()?;
        Some((user, parts.nth(1)?.parse().ok()?))
    };
    text.lines().skip(1).filter_map(one).collect()
}

/// 系统的内存（字节）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub swap: u64,
    pub swap_free: u64,
}

pub fn memory(text: &str) -> Memory {
    let value = |name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':'));
        line.and_then(|line| line.split_ascii_whitespace().next()?.parse::<u64>().ok()).map(|kilobytes| kilobytes * 1024)
    };
    let available = value("MemAvailable").or_else(|| Some(value("MemFree")? + value("Cached")?));
    Memory { total: value("MemTotal").unwrap_or(0), available: available.unwrap_or(0), swap: value("SwapTotal").unwrap_or(0), swap_free: value("SwapFree").unwrap_or(0) }
}

/// 近十秒内，部分（some）或全部（full）任务因等待内存而停顿的时间占比
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stall {
    pub some: f64,
    pub full: f64,
}

pub fn stall(text: &str) -> Option<Stall> {
    let value = |kind: &str| {
        let line = text.lines().find(|line| line.split_ascii_whitespace().next() == Some(kind))?;
        line.split_ascii_whitespace().find_map(|part| part.strip_prefix("avg10="))?.parse::<f64>().ok()
    };
    Some(Stall { some: value("some")?, full: value("full").unwrap_or(0.0) })
}

/// 暂停清单中的进程，与为它们一并停下的 shell。只看各项的 keys 与 holders，不论其余的写法，因此清单的格式增减内容不影响守护
pub fn held(list: &[u8]) -> (Vec<ProcessKey>, Vec<ProcessKey>) {
    fn key(value: &serde_json::Value) -> Option<ProcessKey> {
        let whole = |value: &serde_json::Value| value.as_u64().or_else(|| value.as_str()?.parse().ok());
        Some(ProcessKey { pid: whole(value.get("pid")?)?.try_into().ok()?, started: whole(value.get("started")?)? })
    }
    fn gather(value: &serde_json::Value, found: &mut Vec<ProcessKey>) {
        if let Some(key) = key(value) {
            return found.push(key);
        }
        match value {
            serde_json::Value::Array(items) => items.iter().for_each(|item| gather(item, found)),
            serde_json::Value::Object(fields) => fields.values().for_each(|item| gather(item, found)),
            _ => {}
        }
    }
    fn walk(value: &serde_json::Value, keys: &mut Vec<ProcessKey>, holders: &mut Vec<ProcessKey>) {
        match value {
            serde_json::Value::Array(items) => items.iter().for_each(|item| walk(item, keys, holders)),
            serde_json::Value::Object(fields) => {
                for (name, item) in fields {
                    match name.as_str() {
                        "keys" => gather(item, keys),
                        "holders" => gather(item, holders),
                        _ => walk(item, keys, holders),
                    }
                }
            }
            _ => {}
        }
    }
    let (mut keys, mut holders) = (vec![], vec![]);
    if let Ok(value) = serde_json::from_slice(list) {
        walk(&value, &mut keys, &mut holders);
    }
    holders.retain(|holder| !keys.contains(holder));
    (keys, holders)
}
