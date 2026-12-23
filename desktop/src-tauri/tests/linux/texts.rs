//! 以真实格式的样例（`data/`）核对各处文字的解读，以及不依赖系统的计算。

use super::contract::{PressureLevel, ProcessKey};
use super::linux::parse::{Memory, Stall};
use super::linux::{desktop, draw, gpu, parse, pressure, x11};
use super::sys::TrayMark;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

macro_rules! sample {
    ($name:literal) => {
        include_str!(concat!("data/", $name))
    };
}

const GB: u64 = 1 << 30;

fn key(pid: u32, started: u64) -> ProcessKey {
    ProcessKey { pid, started }
}

#[test]
fn stat_and_status() {
    let stat = parse::stat(sample!("stat").as_bytes()).unwrap();
    // 名称中有括号与空格；恰为 15 个字节的可能已截断
    assert_eq!((stat.name.as_str(), stat.state, stat.parent, stat.session, stat.terminal), ("node (MainThr)", b'T', 48190, 48190, 34817));
    assert_eq!((stat.own, stat.total, stat.started, stat.kernel, stat.cut), (9667, 9968, 8812345, false, false));
    assert!(parse::stat(b"12 (a) S 1 1 1").is_none() && parse::stat(b"").is_none() && parse::stat(b") (").is_none());
    let kernel = "2 (kthreadd) S 0 0 0 0 -1 2129984 0 0 0 0 0 31 0 0 20 0 1 0 22 0 0 18446744073709551615 0 0 0 0 0 0 0 2147483647 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
    assert!(parse::stat(kernel.as_bytes()).unwrap().kernel);
    let cut = parse::stat("7 (编程代理的\u{fffd}) S 1 7 7 0 -1 0 0 0 0 0 1 2 -3 4 20 10 1 0 22 0".as_bytes()).unwrap();
    assert_eq!((cut.name.as_str(), cut.own, cut.total), ("编程代理的", 3, 7));

    assert_eq!(parse::status(sample!("status").as_bytes()), Some(parse::Status { user: 1000, memory: (231040 + 10240) * 1024 }));
    // 有效用户与实际用户不同的，以前者为准；没有 RssAnon 时用全部常驻内存
    assert_eq!(parse::status(b"Uid:\t1000\t0\t0\t0\nVmRSS:\t     100 kB\n"), Some(parse::Status { user: 0, memory: 102400 }));
    assert!(parse::status(b"Name:\tx\n").is_none());
    assert_eq!((parse::written(b"rchar: 5\nwchar: 1234\nwrite_bytes: 7\n"), parse::written(b"")), (Some(1234), None));
}

#[test]
fn arguments_and_environment() {
    assert_eq!(parse::arguments(b"/bin/bash\0-c\0\0source /x/shell-snapshots/snapshot-bash-1.sh\0"), ["/bin/bash", "-c", "", "source /x/shell-snapshots/snapshot-bash-1.sh"]);
    assert_eq!(parse::arguments(b"claude\0\0\0\0\0\0"), ["claude"]);
    assert!(parse::arguments(b"").is_empty() && parse::arguments(b"\0\0").is_empty());
    let text = b"PATH=/bin\0CLAUDE_CODE_SESSION_ID=a=b\0SECRET=x\0CLAUDE_PID=12\0CLAUDE_PID=13\0MY_CLAUDE_PID=14\0broken\0";
    let found = parse::environment(text, &["CLAUDE_CODE_SESSION_ID", "CLAUDE_PID", "CODEX_HOME"]);
    assert_eq!(found, HashMap::from([("CLAUDE_CODE_SESSION_ID".into(), "a=b".into()), ("CLAUDE_PID".into(), "12".into())]));
}

#[test]
fn applications() {
    let unit = |path: &str| parse::application(&format!("0::/user.slice/user-1000.slice/{path}\n"));
    assert_eq!(unit("user@1000.service/app.slice/app-gnome-firefox-4242.scope").as_deref(), Some("app-gnome-firefox-4242.scope"));
    assert_eq!(unit("user@1000.service/app.slice/app-org.kde.konsole@3f1.service").as_deref(), Some("app-org.kde.konsole@3f1.service"));
    // 终端的每个标签页各有自己的单元，以最内层的为准
    assert_eq!(unit("user@1000.service/app.slice/app-org.gnome.Terminal.slice/vte-spawn-1b2c.scope").as_deref(), Some("vte-spawn-1b2c.scope"));
    assert_eq!(unit("user@1000.service/app.slice/app-org.kde.konsole-9.scope/tab(12).scope").as_deref(), Some("tab(12).scope"));
    assert_eq!(unit("user@1000.service/app.slice/app-org.gnome.Terminal.slice/gnome-terminal-server.service"), None);
    assert_eq!((unit("session-3.scope"), unit("user@1000.service/app.slice/run-u12.scope"), parse::application("")), (None, None, None));
    // 两种控制组并存的系统
    let both = "12:pids:/user.slice/user-1000.slice/user@1000.service\n1:name=systemd:/user.slice/user-1000.slice/user@1000.service/app-kitty-7.scope\n0::/user.slice\n";
    assert_eq!(parse::application(both).as_deref(), Some("app-kitty-7.scope"));
}

#[test]
fn files_and_sockets() {
    // 只读、只写、读写；附有其他标志；仅取得路径（O_PATH）的不算
    for (flags, expected) in [("0100000", false), ("0100001", true), ("02102002", true), ("010000000", false), ("0100003", false)] {
        assert_eq!(parse::writable(&format!("pos:\t0\nflags:\t{flags}\nmnt_id:\t29\n")), expected, "{flags}");
    }
    assert_eq!(parse::locks(sample!("locks")), [(131234, 2211), (9876543, 48213), (131300, -1), (555, 3310)]);
    assert_eq!(parse::listeners(sample!("tcp")), [(101, 21433), (1000, 7712034)]);
    assert_eq!(parse::listeners(sample!("tcp6")), [(1000, 7712100), (0, 18812)]);
}

/// 内核的应答：依次为 X 服务器所持的一端、程序所持的一端（没有名称）、另一个服务的，与结束
#[test]
fn sockets_of_a_display() {
    let item = |kind: u16, value: &[u8]| {
        let mut out = [(value.len() as u16 + 4).to_ne_bytes(), kind.to_ne_bytes()].concat();
        out.extend(value);
        out.resize(out.len().next_multiple_of(4), 0);
        out
    };
    let message = |kind: u16, body: &[u8]| {
        let mut out = (body.len() as u32 + 16).to_ne_bytes().to_vec();
        out.extend(kind.to_ne_bytes());
        out.extend([0; 10]);
        out.extend(body);
        out
    };
    let socket = |name: Option<&[u8]>, peer: u32| {
        let mut body = vec![1, 1, 1, 0];
        body.extend([0; 12]);
        body.extend(name.map(|name| item(0, name)).unwrap_or_default());
        body.extend(item(2, &peer.to_ne_bytes()));
        message(20, &body)
    };
    let wanted = |name: &[u8]| parse::is_display(name, "/run/user/1000", Some("wayland-0"), Some(0));
    let data = [socket(Some(b"\0/tmp/.X11-unix/X0"), 71), socket(None, 70), socket(Some(b"/run/user/1000/bus\0"), 72), socket(Some(b"/run/user/1000/wayland-0\0"), 73), socket(Some(b"/tmp/.X11-unix/X0\0"), 0)].concat();
    let mut found = vec![];
    assert_eq!((parse::sockets(&data, wanted, &mut found), found.as_slice()), (Some(true), &[71, 73][..]));
    assert_eq!(parse::sockets(&[data.clone(), message(3, &[0; 4])].concat(), wanted, &mut found), Some(false));
    // 内核没有此项时报告错误；内容不完整的同样不采用
    assert_eq!(parse::sockets(&message(2, &[0xfe, 0xff, 0xff, 0xff]), wanted, &mut found), None);
    for cut in [1, 20, 40, data.len() - 1] {
        assert_eq!(parse::sockets(&data[..cut], wanted, &mut found), None, "{cut}");
    }
    let ask = parse::ask_sockets();
    assert!(ask.len() == 40 && ask[..4] == 40u32.to_ne_bytes());
    // 测试所用的虚拟显示与其他用户的不算
    for (name, expected) in [("/tmp/.X11-unix/X0", true), ("/tmp/.X11-unix/X99", false), ("/run/user/1000/wayland-1", true), ("/run/user/1001/wayland-0", false), ("/run/user/1000/bus", false), ("/srv/wayland", false), ("", false)] {
        assert_eq!(wanted(name.as_bytes()), expected, "{name}");
    }
    assert!(parse::is_display(b"/srv/wayland", "/run/user/1000", Some("/srv/wayland"), None) && !parse::is_display(b"/tmp/.X11-unix/X0", "/run/user/1000", None, None));
}

#[test]
fn paused_lists() {
    // 桌面版的写法：启动时间为文字，holders 为成对的列表
    let list = r#"[{"id":"x","keys":[{"pid":12,"started":"900"},{"pid":13,"started":"901"}],"holders":[[{"pid":12,"started":"900"},[{"pid":10,"started":"800"},{"pid":9,"started":"799"}]]],"root":{"pid":1000,"started":"5"},"reason":"r"}]"#;
    assert_eq!(parse::held(list.as_bytes()), (vec![key(12, 900), key(13, 901)], vec![key(10, 800), key(9, 799)]));
    // 另有外层，或启动时间为数字
    let nested = r#"{"version":2,"items":[{"keys":[{"pid":7,"started":70}],"holders":{"7:70":[{"pid":6,"started":60}]}},{"keys":"?"}]}"#;
    assert_eq!(parse::held(nested.as_bytes()), (vec![key(7, 70)], vec![key(6, 60)]));
    assert_eq!((parse::held(b"[]"), parse::held(b"{\"keys\":")), ((vec![], vec![]), (vec![], vec![])));
}

#[test]
fn memory_and_stall() {
    let memory = parse::memory(sample!("meminfo"));
    assert_eq!(memory, Memory { total: 32564120 << 10, available: 14887212 << 10, swap: 8388604 << 10, swap_free: 6291452 << 10 });
    assert_eq!(parse::memory("MemTotal: 100 kB\nMemFree: 10 kB\nCached: 20 kB\n"), Memory { total: 100 << 10, available: 30 << 10, swap: 0, swap_free: 0 });
    assert_eq!(parse::stall(sample!("pressure")), Some(Stall { some: 12.45, full: 8.01 }));
    // 较早的内核没有 full；没有开启时为空
    assert_eq!(parse::stall("some avg10=0.50 avg60=0.00 avg300=0.00 total=1\n"), Some(Stall { some: 0.5, full: 0.0 }));
    assert_eq!(parse::stall(""), None);
}

#[test]
fn pressure_levels() {
    use PressureLevel::{Critical, Normal, Warning};
    let memory = |available: u64, swap_free: u64, swap: u64| Memory { total: 100 * GB, available: available * GB, swap: swap * GB, swap_free: swap_free * GB };
    let stall = |some: f64, full: f64| Some(Stall { some, full });
    let level = |memory: &Memory, stall, before| pressure::assess(memory, stall, before).1;
    let ample = memory(60, 10, 10);
    assert_eq!(pressure::assess(&ample, stall(0.0, 0.0), Normal), (40, Normal));
    // 一有停顿即不低于 60
    assert_eq!(pressure::assess(&ample, stall(5.0, 1.0), Normal), (72, Normal));
    assert_eq!(pressure::assess(&ample, stall(12.45, 8.01), Normal), (100, Warning));
    assert_eq!(level(&ample, stall(30.0, 10.0), Normal), Critical);
    // 降级须宽裕五个百分点
    assert_eq!([12.0, 5.0, 4.9].map(|full| level(&ample, stall(9.0, full), Critical)), [Critical, Critical, Warning]);
    assert_eq!([(9.0, Warning), (4.9, Warning), (9.0, Normal)].map(|(some, before)| level(&ample, stall(some, 0.0), before)), [Warning, Normal, Normal]);
    // 可用内存与交换空间都不足才算；没有交换空间时视其余下为零
    assert_eq!(level(&memory(4, 5, 10), None, Normal), Normal);
    assert_eq!(level(&memory(4, 4, 10), None, Normal), Warning);
    assert_eq!(level(&memory(4, 0, 10), None, Normal), Critical);
    assert_eq!(level(&memory(9, 0, 0), None, Normal), Warning);
    assert_eq!(pressure::assess(&memory(4, 0, 0), None, Normal), (96, Critical));
    assert_eq!([(9, Critical), (11, Critical), (14, Warning), (15, Warning)].map(|(available, before)| level(&memory(available, 0, 0), None, before)), [Critical, Warning, Warning, Normal]);
    // 读不到任何内容时不误报
    assert_eq!(pressure::assess(&Memory::default(), None, Normal), (0, Normal));
}

#[test]
fn gpu_usage() {
    let busy = |client: &gpu::Client, name: &str| client.engines.iter().find(|(engine, ..)| engine == name).map(|(_, busy, capacity)| (*busy, *capacity));
    let intel = gpu::client(sample!("i915")).unwrap();
    assert_eq!((intel.device.as_str(), intel.id, intel.engines.len()), ("0000:00:02.0", 71, 4));
    assert_eq!(busy(&intel, "video"), Some((gpu::Busy::Nanoseconds(4_000_000_000), 2)));
    let recent = gpu::client(sample!("xe")).unwrap();
    assert_eq!((busy(&recent, "rcs"), busy(&recent, "vcs")), (Some((gpu::Busy::Cycles(28257900, 7655183225), 1)), Some((gpu::Busy::Cycles(0, 7655183225), 2))));
    // 不写占用的驱动
    assert!(gpu::client("pos:\t0\nflags:\t02100002\ndrm-driver:\tnouveau\n").is_none() && gpu::client("").is_none());

    let read = |clients: &[(u32, gpu::Client)]| {
        let mut readings = gpu::Readings::default();
        clients.iter().for_each(|(pid, client)| readings.add(*pid, client.clone()));
        readings
    };
    let with = |text: &str, from: &str, to: &str| {
        assert!(text.contains(from));
        gpu::client(&text.replace(from, to)).unwrap()
    };
    let amd = gpu::client(sample!("amdgpu")).unwrap();
    let before = read(&[(10, intel.clone()), (11, amd.clone()), (12, recent.clone())]);
    let after = read(&[
        // render 忙 0.5 秒（25%），video 忙 2 秒而有两个（50%）；同一客户的另一描述符与另一进程不重复计
        (10, with(&sample!("i915").replace("4000000000 ns", "6000000000 ns"), "9288864723 ns", "9788864723 ns")),
        (10, with(&sample!("i915").replace("4000000000 ns", "6000000000 ns"), "9288864723 ns", "9788864723 ns")),
        (13, with(sample!("i915"), "9288864723 ns", "9988864723 ns")),
        (11, with(sample!("amdgpu"), "50215412398 ns", "52215412398 ns")),
        (12, with(&sample!("xe").replace("7655183225", "7656183225"), "28257900", "28507900")),
        (14, with(sample!("amdgpu"), "drm-client-id:\t213", "drm-client-id:\t214")),
    ]);
    let usage = after.since(&before, Duration::from_secs(2));
    let expected = HashMap::from([(10, 50.0), (11, 100.0), (12, 25.0), (14, 0.0)]);
    assert_eq!(usage.keys().collect::<std::collections::BTreeSet<_>>(), expected.keys().collect());
    for (pid, percent) in expected {
        assert!((usage[&pid] - percent).abs() < 0.01, "{pid}: {}", usage[&pid]);
    }
    // 驱动重新载入后计数归零
    assert_eq!(before.since(&after, Duration::from_secs(2))[&11], 0.0);
}

#[test]
fn desktop_entries() {
    let entry = desktop::entry("claude-desktop", sample!("claude-desktop.desktop"));
    assert_eq!((entry.icon.as_str(), entry.program.as_str(), &entry.schemes[..]), ("claude-desktop", "claude-desktop", &["claude".to_string()][..]));
    let program = |exec: &str| desktop::entry("x", &format!("[Desktop Entry]\nExec={exec}\n")).program;
    assert_eq!([program("sessions-helper --background"), program("/usr/bin/a\\ b %U"), program("env"), program("")], ["sessions-helper", "a b", "", ""]);

    let folder = super::machine::folder("desktop");
    let (own, shared) = (folder.join("own"), folder.join("shared"));
    let put = |path: PathBuf| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, sample!("claude-desktop.desktop")).unwrap();
    };
    put(shared.join("applications/claude-desktop.desktop"));
    put(shared.join("applications/readme.txt"));
    put(shared.join("icons/hicolor/48x48/apps/claude-desktop.png"));
    put(shared.join("icons/hicolor/256x256/apps/claude-desktop.png"));
    put(own.join("icons/hicolor/scalable/apps/other.svg"));
    put(shared.join("pixmaps/old.png"));
    let folders = [own.clone(), shared.clone()];
    assert_eq!(desktop::entries(&folders).len(), 1);
    assert_eq!(desktop::icon("claude-desktop", &folders), Some(shared.join("icons/hicolor/256x256/apps/claude-desktop.png")));
    assert_eq!(desktop::icon("other.svg", &folders), Some(own.join("icons/hicolor/scalable/apps/other.svg")));
    assert_eq!(desktop::icon("old", &folders), Some(shared.join("pixmaps/old.png")));
    let direct = shared.join("pixmaps/old.png");
    assert_eq!((desktop::icon(direct.to_str().unwrap(), &folders), desktop::icon("/nowhere.png", &folders), desktop::icon("", &folders)), (Some(direct), None, None));

    let names = |pairs: &'static [(&str, &str)]| move |name: &str| pairs.iter().find(|(known, _)| *known == name).map(|(_, value)| value.to_string());
    let found = desktop::data_folders(Path::new("/home/a"), names(&[("XDG_DATA_DIRS", "/usr/share/gnome:/usr/share:relative:/var/lib/snapd/desktop")]));
    let expected = ["/home/a/.local/share", "/usr/share/gnome", "/usr/share", "/var/lib/snapd/desktop", "/home/a/.local/share/flatpak/exports/share", "/var/lib/flatpak/exports/share"];
    assert_eq!(found, expected.map(PathBuf::from));
    assert_eq!(desktop::data_folders(Path::new("/home/a"), names(&[("XDG_DATA_HOME", "/data")]))[..3], ["/data", "/usr/local/share", "/usr/share"].map(PathBuf::from));
}

#[test]
fn languages_names_and_firewalls() {
    let languages = |pairs: &[(&str, &str)]| desktop::languages(|name| pairs.iter().find(|(known, _)| *known == name).map(|(_, value)| value.to_string()));
    assert_eq!(languages(&[("LANG", "zh_CN.UTF-8")]), ["zh-CN"]);
    assert_eq!(languages(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "zh_CN:zh:en_US")]), ["zh-CN", "zh", "en-US"]);
    assert_eq!(languages(&[("LANG", "zh_CN.UTF-8"), ("LC_ALL", "de_DE@euro"), ("LANGUAGE", "")]), ["de-DE"]);
    assert_eq!(languages(&[("LANG", "C.UTF-8"), ("LANGUAGE", "zh_CN")]), ["en"]);
    assert!(languages(&[("LANGUAGE", "zh_CN")]).is_empty() && languages(&[]).is_empty());

    let values = desktop::assignments("# 说明\nPRETTY_HOSTNAME=\"书房的电脑\"\nICON_NAME=computer\nENABLED=yes\n\n");
    assert_eq!((values["PRETTY_HOSTNAME"].as_str(), values["ENABLED"].as_str(), values.len()), ("书房的电脑", "yes", 3));

    // Fedora 工作站默认放行 1025 以上的全部端口
    let ports = [("1025-65535".to_string(), "tcp".to_string()), ("443".to_string(), "udp".to_string())];
    assert_eq!([desktop::covers(&ports, 8443, "tcp"), desktop::covers(&ports, 8443, "udp"), desktop::covers(&ports, 443, "udp"), desktop::covers(&ports, 80, "tcp"), desktop::covers(&[], 1, "tcp")], [true, false, true, false, false]);
    assert_eq!(["wlp3s0", "enp0s31f6", "eth0", "docker0", "br-12ab", "virbr0", "lo", "bridge0"].map(desktop::is_virtual), [false, false, false, true, true, true, true, false]);
}

#[test]
fn x11_displays_and_cookies() {
    assert_eq!([":0", ":1.0", "unix:2", "localhost:10.0", "", ":x"].map(x11::display), [Some(0), Some(1), Some(2), None, None, None]);
    let entry = |family: u16, address: &str, number: &str, name: &str, data: &[u8]| {
        let mut out = family.to_be_bytes().to_vec();
        for part in [address.as_bytes(), number.as_bytes(), name.as_bytes(), data] {
            out.extend((part.len() as u16).to_be_bytes());
            out.extend(part);
        }
        out
    };
    let name = "MIT-MAGIC-COOKIE-1";
    let data = [entry(256, "other", "0", name, b"1111"), entry(256, "here", "1", name, b"2222"), entry(256, "here", "0", "XDM-AUTHORIZATION-1", b"3333"), entry(256, "here", "0", name, b"4444")].concat();
    assert_eq!(x11::cookie(&data, "here", 0).as_deref(), Some(&b"4444"[..]));
    assert_eq!(x11::cookie(&data, "renamed", 0).as_deref(), Some(&b"1111"[..]));
    assert_eq!(x11::cookie(&entry(65535, "", "", name, b"5555"), "here", 7).as_deref(), Some(&b"5555"[..]));
    // 残缺的文件
    assert_eq!((x11::cookie(&data[..data.len() - 2], "here", 0).as_deref(), x11::cookie(b"", "here", 0), x11::cookie(&[1, 0, 255, 255, 1], "here", 0)), (Some(&b"1111"[..]), None, None));
}

/// 虚构的 X 服务器：依次给出准备好的应答，并记下收到的请求
struct Server {
    replies: io::Cursor<Vec<u8>>,
    requests: Vec<u8>,
}

impl Read for &mut Server {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.replies.read(buffer)
    }
}

impl Write for &mut Server {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.requests.extend(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn x11_requests() {
    // 建立连接：厂商名称 5 个字节（补足 8），两种像素格式，一个屏幕
    let mut setup = vec![0; 32];
    setup[16..18].copy_from_slice(&5u16.to_le_bytes());
    (setup[20], setup[21]) = (1, 2);
    setup.extend(b"Xorg!\0\0\0");
    setup.extend([0; 16]);
    setup.extend(0x5e1u32.to_le_bytes());
    setup.extend([0; 36]);
    let mut replies = vec![1, 0, 11, 0, 0, 0];
    replies.extend((setup.len() as u16 / 4).to_le_bytes());
    replies.extend(&setup);
    let reply = |second: u8, words: &[(usize, u32)], more: &[u8]| {
        let mut out = vec![0; 32];
        (out[0], out[1]) = (1, second);
        out[4..8].copy_from_slice(&(more.len().div_ceil(4) as u32).to_le_bytes());
        words.iter().for_each(|(at, value)| out[*at..at + 4].copy_from_slice(&value.to_le_bytes()));
        out.extend(more);
        out.resize(32 + more.len().div_ceil(4) * 4, 0);
        out
    };
    let event = { let mut event = vec![0; 32]; event[0] = 28; event };
    let mut query = reply(0, &[], &[]);
    (query[8], query[9]) = (1, 144);
    let class = b"claude\0Claude\0";
    for part in [
        reply(0, &[(8, 300)], &[]),                                  // InternAtom _NET_ACTIVE_WINDOW
        event,                                                       // 其间的事件略过
        reply(32, &[(8, 33), (16, 1)], &0x2a00007u32.to_le_bytes()), // 前台窗口
        reply(8, &[(8, 31), (16, class.len() as u32)], class),       // WM_CLASS
        reply(0, &[(8, 301)], &[]),
        reply(32, &[(8, 6), (16, 1)], &4242u32.to_le_bytes()), // 进程号
        query,
        reply(0, &[(16, 61_500)], &[]), // 空闲的毫秒数
        reply(0, &[(8, 300)], &[]),
        reply(32, &[(16, 1)], &0x2a00008u32.to_le_bytes()),
        vec![0; 32], // 窗口恰好已关闭：BadWindow
        reply(0, &[(8, 301)], &[]),
        vec![0; 32],
        reply(0, &[(8, 0)], &[]), // 没有窗口管理器
        reply(0, &[], &[]),       // 没有该扩展
    ] {
        replies.extend(part);
    }
    let mut server = Server { replies: io::Cursor::new(replies), requests: vec![] };
    let mut client = x11::Client::open(&mut server, Some(&[7; 16])).unwrap();
    assert_eq!(client.active().unwrap(), Some((vec!["claude".to_string(), "Claude".to_string()], Some(4242))));
    assert_eq!(client.idle().unwrap(), Some(Duration::from_millis(61_500)));
    assert_eq!(client.active().unwrap(), Some((vec![], None)));
    assert_eq!((client.active().unwrap(), client.idle().unwrap()), (None, None));
    // 服务器断开
    assert!(client.idle().is_err());
    let sent = &server.requests;
    assert_eq!(sent[..12], [b'l', 0, 11, 0, 0, 0, 18, 0, 16, 0, 0, 0]);
    assert_eq!(&sent[12..32], b"MIT-MAGIC-COOKIE-1\0\0");
    // 每个请求的长度都是四的倍数，且与其中写明的一致
    let (mut at, mut kinds) = (48, vec![]);
    while at < sent.len() {
        kinds.push(sent[at]);
        at += usize::from(u16::from_le_bytes([sent[at + 2], sent[at + 3]])) * 4;
    }
    assert_eq!((at, &kinds[..8]), (sent.len(), &[16, 20, 20, 16, 20, 98, 144, 16][..]));

    let mut refused = Server { replies: io::Cursor::new(vec![0, 3, 11, 0, 0, 0, 1, 0, b'n', b'o', b'!', 0]), requests: vec![] };
    assert_eq!(x11::Client::open(&mut refused, None).err().unwrap().kind(), io::ErrorKind::PermissionDenied);
}

/// 设定 TRAY_SHEET 为一个文件夹时，另把各种图标画在一张图上，供目视核对
#[test]
fn tray_icons() {
    let marks = [TrayMark::Normal, TrayMark::Waiting, TrayMark::Paused];
    let pixels = |mark, count| draw::argb(&draw::draw(mark, count, 22).unwrap());
    // 四角透明，中间不透明；三种状态与各数字互不相同，超过两位的写作 99
    for mark in marks {
        let data = pixels(mark, 0);
        assert_eq!((data.len(), data[0], data[4 * (22 * 4 + 11)]), (22 * 22 * 4, 0, 255));
        let all: std::collections::HashSet<Vec<u8>> = (0..=99).map(|count| pixels(mark, count)).collect();
        assert_eq!((all.len(), pixels(mark, 100) == pixels(mark, 99)), (100, true));
    }
    assert!(pixels(marks[0], 3) != pixels(marks[1], 3) && pixels(marks[1], 3) != pixels(marks[2], 3));
    assert!(draw::SIZES.iter().all(|size| draw::draw(TrayMark::Normal, 42, *size).is_some()));

    let Ok(folder) = std::env::var("TRAY_SHEET") else { return };
    use tiny_skia::{Color, Paint, Pixmap, PixmapPaint, Rect, Transform};
    let mut sheet = Pixmap::new(1500, 380).unwrap();
    sheet.fill(Color::from_rgba8(24, 24, 28, 255));
    let mut light = Paint::default();
    light.set_color_rgba8(240, 240, 240, 255);
    sheet.fill_rect(Rect::from_xywh(0.0, 190.0, 1500.0, 190.0).unwrap(), &light, Transform::identity(), None);
    for top in [10, 200] {
        let mut y = top;
        for size in [22, 32, 64] {
            let mut x = 10;
            for mark in marks {
                for count in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 23, 48, 99].into_iter().filter(|count| size == 22 || [0, 3, 6, 10, 23, 99].contains(count)) {
                    sheet.draw_pixmap(x, y, draw::draw(mark, count, size).unwrap().as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                    x += size as i32 + 6;
                }
                x += 14;
            }
            y += size as i32 + 16;
        }
    }
    sheet.save_png(Path::new(&folder).join("tray.png")).unwrap();
}
