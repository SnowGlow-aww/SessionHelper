//! Windows 一侧的各种判断与写法。不调用系统接口，任何系统上都能测试。

use super::table::EPOCH;
use crate::contract::{PressureLevel, Tool};
use crate::sys::{Note, Read};
use crate::themes::colors;
use chrono::{DateTime, TimeZone};
use std::collections::HashMap;

// ───────────── 会话记录与进程的核对 ─────────────

/// 记录中的启动时间与进程的是否相同，相差一秒以内即可；无法识别的为 `None`。
/// 有两种写法：FILETIME（UTC），或 .NET 的 Ticks（本地时间，自公元 1 年起，因此大得多）
pub fn same_start(started: u64, text: &str, zone: &impl TimeZone) -> Option<bool> {
    const SECOND: u64 = 10_000_000;
    const TICKS_BEFORE_1601: u64 = 504_911_232_000_000_000;
    let given: u64 = text.trim().parse().ok()?;
    if given < 500_000_000_000_000_000 {
        return Some(given.abs_diff(started) <= SECOND);
    }
    let local = given.checked_sub(TICKS_BEFORE_1601)?;
    let naive = DateTime::from_timestamp((local / SECOND) as i64 - EPOCH, 0)?.naive_utc();
    // 夏令时结束的那一小时有两种可能
    let moments = zone.from_local_datetime(&naive);
    let same = |moment: DateTime<_>| u64::try_from(moment.timestamp() + EPOCH).is_ok_and(|seconds| (seconds * SECOND + local % SECOND).abs_diff(started) <= SECOND);
    Some([moments.clone().earliest(), moments.latest()].into_iter().flatten().any(same))
}

/// 记录的 pidDomain 是否在别处：WSL、容器，或共用家目录的另一台电脑。首段为系统的名称，其后为电脑的标识；看不出的不算
pub fn is_elsewhere(domain: &str, machine: &str) -> bool {
    let guid = |part: &str| part.len() == 36 && part.bytes().enumerate().all(|(at, byte)| if [8, 13, 18, 23].contains(&at) { byte == b'-' } else { byte.is_ascii_hexdigit() });
    let parts: Vec<&str> = domain.split(':').map(str::trim).collect();
    if ["linux", "wsl", "darwin", "macos", "freebsd", "android"].iter().any(|system| parts[0].eq_ignore_ascii_case(system)) {
        return true;
    }
    parts.iter().any(|part| guid(part)) && !parts.iter().any(|part| part.eq_ignore_ascii_case(machine))
}

// ───────────── 更新 ─────────────

/// 是否为更新所启动的安装程序。更新插件把安装包写为临时文件夹中的 `Sessions Helper-<版本>-installer.exe`（或 .msi），后者由 msiexec 安装，
/// 须看它的参数；无权读取的视为是，宁可多等
pub fn is_installer(name: &str, arguments: impl FnOnce() -> Read<Vec<String>>) -> bool {
    let ours = |file: &str, end: &str| file.starts_with("Sessions Helper-") && file.ends_with(end);
    if !name.eq_ignore_ascii_case("msiexec.exe") {
        return ours(name, "-installer.exe");
    }
    match arguments() {
        Read::Value(arguments) => arguments.iter().any(|argument| ours(argument.rsplit('\\').next().unwrap_or_default(), "-installer.msi")),
        Read::Missing => false,
        Read::Denied => true,
    }
}

// ───────────── 窗口 ─────────────

/// 可见的顶层窗口是否供用户使用，由扩展样式与大小判断。工具窗口不在任务栏中，终端为其中的程序所建的替身也是这一种，除非另写明须在任务栏中显示
pub fn is_shown(style: u32, width: i32, height: i32) -> bool {
    const TOOL: u32 = 0x80;
    const IN_TASKBAR: u32 = 0x4_0000;
    width > 0 && height > 0 && (style & TOOL == 0 || style & IN_TASKBAR != 0)
}

// ───────────── 各工具的桌面应用 ─────────────

/// 由窗口所属程序的路径判断是哪个工具的桌面应用。命令行版的 Claude 也叫 claude.exe，因此须看位置
pub fn desktop_tool(path: &str) -> Option<Tool> {
    let path = path.to_lowercase().replace('/', "\\");
    let (folder, file) = path.rsplit_once('\\')?;
    let within = |parts: &[&str]| parts.iter().any(|part| format!("{folder}\\").contains(part));
    if file == "claude.exe" && !within(&["\\claude-code\\"]) && within(&["\\windowsapps\\claude_", "\\windowsapps\\anthropicpbc.claude_", "\\anthropicclaude\\", "\\programs\\claude\\"]) {
        return Some(Tool::Claude);
    }
    if within(&["\\windowsapps\\openai."]) || file == "codex.exe" && within(&["\\programs\\codex\\"]) {
        return Some(Tool::Codex);
    }
    if file == "ftai desktop.exe" {
        return Some(Tool::Ftai);
    }
    (file.starts_with("antigravity") && file.ends_with(".exe")).then_some(Tool::Antigravity)
}

/// “应用”文件夹（开始菜单）中的标识是否为该工具的桌面应用：商店应用为“包家族名!入口”，其余为安装时登记的名称或程序的路径
pub fn is_desktop_app(tool: Tool, id: &str) -> bool {
    let id = id.to_lowercase();
    match tool {
        Tool::Claude => ["claude_", "anthropicpbc.claude_"].iter().any(|start| id.starts_with(start) && id.contains('!')) || id == "com.squirrel.anthropicclaude.claude" || desktop_tool(&id) == Some(tool),
        Tool::Codex => id.starts_with("openai.codex_") || desktop_tool(&id) == Some(tool),
        Tool::Antigravity => id == "google.antigravity" || desktop_tool(&id) == Some(tool),
        _ => false,
    }
}

// ───────────── GPU ─────────────

/// 由各引擎的占用得出各进程的：同类引擎相加，取最忙的一类。
/// 名称如 `pid_1234_luid_0x00000000_0x0000C3E5_phys_0_eng_3_engtype_VideoDecode`
pub fn busiest(engines: impl IntoIterator<Item = (String, f64)>) -> HashMap<u32, f64> {
    let mut kinds: HashMap<(u32, String), f64> = HashMap::new();
    for (name, percent) in engines {
        let Some((pid, rest)) = name.strip_prefix("pid_").and_then(|rest| rest.split_once('_')) else { continue };
        let (Ok(pid), Some((adapter, engine))) = (pid.parse(), rest.split_once("_eng_")) else { continue };
        let kind = engine.split_once("_engtype_").map_or(engine, |(_, kind)| kind);
        // 同名的各项另加“#序号”
        let kind = format!("{adapter} {}", kind.split('#').next().unwrap_or_default());
        *kinds.entry((pid, kind)).or_default() += percent.max(0.0);
    }
    let mut result: HashMap<u32, f64> = HashMap::new();
    for ((pid, _), percent) in kinds {
        let most = result.entry(pid).or_default();
        *most = most.max(percent.min(100.0));
    }
    result
}

// ───────────── 内存压力 ─────────────

/// 物理内存的占用率、提交量与上限之比（百分比），以及系统是否发出低内存通知
#[derive(Clone, Copy, Debug)]
pub struct Memory {
    pub used: f64,
    pub commit: f64,
    pub low: bool,
}

/// 以下阈值为初值，须以实际负载校准。降级须低于阈值五个百分点，以免在边缘反复
pub fn pressure(memory: Memory, previous: PressureLevel) -> PressureLevel {
    let critical = |margin: f64| memory.low || memory.commit >= 95.0 - margin || memory.used >= 95.0 - margin && memory.commit >= 85.0 - margin;
    let warning = |margin: f64| memory.used >= 90.0 - margin || memory.commit >= 85.0 - margin;
    let margin = |level: PressureLevel| if previous as u8 >= level as u8 { 5.0 } else { 0.0 };
    if critical(margin(PressureLevel::Critical)) {
        PressureLevel::Critical
    } else if warning(margin(PressureLevel::Warning)) {
        PressureLevel::Warning
    } else {
        PressureLevel::Normal
    }
}

pub fn pressure_percent(memory: Memory) -> u32 {
    memory.used.max(memory.commit).clamp(0.0, 100.0).round() as u32
}

// ───────────── 由一组文件的持有者查出各文件的 ─────────────

/// probe 只能给出一组文件合计的持有者。没有持有者的一组不再细分，因此大多数文件没有持有者时次数很少
pub fn separate<T>(count: usize, probe: &mut impl FnMut(std::ops::Range<usize>) -> Vec<T>) -> HashMap<usize, Vec<T>> {
    let (mut found, mut waiting) = (HashMap::new(), vec![]);
    waiting.push(0..count);
    while let Some(range) = waiting.pop() {
        let holders = if range.is_empty() { vec![] } else { probe(range.clone()) };
        if holders.is_empty() {
            continue;
        }
        if range.len() == 1 {
            found.insert(range.start, holders);
        } else {
            let middle = range.start + range.len() / 2;
            waiting.extend([range.start..middle, middle..range.end]);
        }
    }
    found
}

// ───────────── 通知 ─────────────

const SCHEME: &str = "sessionshelper://";

/// 系统提示音的名称；空为无声，不认识的（如由 macOS 版导入的）按系统默认
pub fn sound(name: &str) -> Option<&'static str> {
    match name {
        "" => None,
        "im" => Some("Notification.IM"),
        "mail" => Some("Notification.Mail"),
        "reminder" => Some("Notification.Reminder"),
        "sms" => Some("Notification.SMS"),
        _ => Some("Notification.Default"),
    }
}

/// 通知的标记至多 64 个字符，过长的改以摘要区分
pub fn tag(id: &str) -> String {
    if id.encode_utf16().count() <= 64 {
        return id.to_string();
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, id.as_bytes());
    digest.as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 转义，并去掉 XML 不允许的控制字符
fn escaped(text: &str) -> String {
    let mut result = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&apos;"),
            '\t' | '\n' | '\r' => result.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => result.push(c),
        }
    }
    result
}

/// 点按与按钮都以打开链接的方式转交，因此通知进入通知中心之后、本应用退出之后仍可点按。只打开网页的由系统直接打开
pub fn toast(note: &Note) -> String {
    let texts: String = [Some(&note.title), note.subtitle.as_ref(), Some(&note.body)].into_iter().flatten().filter(|text| !text.is_empty()).map(|text| format!("<text>{}</text>", escaped(text))).collect();
    let link = note.page.clone().or_else(|| note.open.as_ref().map(|token| format!("{SCHEME}{token}")));
    let launch = link.map(|link| format!(r#" activationType="protocol" launch="{}""#, escaped(&link))).unwrap_or_default();
    // 要求作出选择的多停留一会儿
    let duration = if note.urgent { r#" duration="long""# } else { "" };
    let buttons: String = note.buttons.iter().take(5).map(|(title, token)| format!(r#"<action activationType="protocol" content="{}" arguments="{SCHEME}{}"/>"#, escaped(title), escaped(token))).collect();
    let actions = if buttons.is_empty() { String::new() } else { format!("<actions>{buttons}</actions>") };
    let audio = sound(&note.sound).map_or(r#"<audio silent="true"/>"#.to_string(), |name| format!(r#"<audio src="ms-winsoundevent:{name}"/>"#));
    format!(r#"<toast{launch}{duration}><visual><binding template="ToastGeneric">{texts}</binding></visual>{actions}{audio}</toast>"#)
}

// ───────────── 托盘与窗口 ─────────────

/// 截至 limit 个 UTF-16 单位，被截断的以省略号结尾
pub fn fit(text: &str, limit: usize) -> String {
    if text.encode_utf16().count() <= limit {
        return text.to_string();
    }
    let mut room = limit.saturating_sub(1);
    let kept: String = text.chars().take_while(|c| room.checked_sub(c.len_utf16()).map(|left| room = left).is_some()).collect();
    kept + "…"
}

/// 菜单中的 & 表示其后的字母为快捷键，须写两遍；制表符之后会当作快捷键的说明
pub fn menu_text(text: &str) -> String {
    fit(&text.split_whitespace().collect::<Vec<_>>().join(" "), 80).replace('&', "&&")
}

/// `#rrggbb` → 系统所用的 0x00BBGGRR
pub fn color_ref(text: &str) -> Option<u32> {
    let [red, green, blue] = colors::rgb(text)?.map(|part| (part * 255.0).round() as u32);
    Some(blue << 16 | green << 8 | red)
}

/// 系统给出的图片（自上而下的 BGRA）→ RGBA。透明度有的已乘入颜色，有的没有，有的全部为零（其实不透明），须分别处理
pub fn picture(pixels: &mut [u8]) {
    let opaque = pixels.chunks_exact(4).all(|pixel| pixel[3] == 0);
    let multiplied = !opaque && pixels.chunks_exact(4).all(|pixel| pixel[..3].iter().all(|part| *part <= pixel[3]));
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        if opaque {
            pixel[3] = 255;
        } else if multiplied && pixel[3] > 0 {
            let alpha = u32::from(pixel[3]);
            pixel[..3].iter_mut().for_each(|part| *part = ((u32::from(*part) * 255 + alpha / 2) / alpha) as u8);
        }
    }
}

// ───────────── 防火墙 ─────────────

/// 应答本机名称所用的 UDP 端口（mDNS）
pub const MDNS: u16 = 5353;
/// 网络的种类：域、专用、公用
pub const PRIVATE: i32 = 2;

/// 注册表中的一条规则，格式见 [MS-GPFAS] 2.2.2，如 `v2.31|Action=Allow|Active=TRUE|Dir=In|Protocol=6|Profile=Private|LPort=8443|App=C:\…|Name=…|`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    pub name: String,
    pub allows: bool,
    pub active: bool,
    pub inbound: bool,
    /// 没有写明的为全部
    protocol: Option<u16>,
    profiles: Option<i32>,
    ports: Option<Vec<(u16, u16)>>,
    app: Option<String>,
    /// 另限定了服务、网卡或来源等，不能据以认定已放行
    limited: bool,
}

impl Rule {
    pub fn parse(text: &str) -> Option<Self> {
        let mut rule = Rule::default();
        let mut parts = text.split('|');
        parts.next().filter(|version| version.starts_with('v'))?;
        for (key, value) in parts.filter_map(|part| part.split_once('=')) {
            match key {
                "Action" => rule.allows = value.eq_ignore_ascii_case("Allow"),
                "Active" => rule.active = value.eq_ignore_ascii_case("TRUE"),
                "Dir" => rule.inbound = value.eq_ignore_ascii_case("In"),
                "Protocol" => rule.protocol = value.parse().ok().filter(|protocol| *protocol != 256),
                "Profile" => *rule.profiles.get_or_insert(0) |= match value.to_ascii_lowercase().as_str() { "domain" => 1, "private" => 2, "public" => 4, _ => 0 },
                "LPort" | "LPort2_10" => {
                    let (from, to) = value.split_once('-').unwrap_or((value, value));
                    let ports = rule.ports.get_or_insert_default();
                    // “RPC”一类不是具体的端口
                    if let (Ok(from), Ok(to)) = (from.parse(), to.parse()) { ports.push((from, to)) }
                }
                "App" => rule.app = Some(value.to_string()),
                "Name" => rule.name = value.to_string(),
                "Svc" | "IF" | "IFType" | "LA4" | "RMauth" | "RUAuth" | "LUOwn" | "Security" | "Security2" | "Security2_9" | "AppPkgId" => rule.limited = true,
                _ => {}
            }
        }
        Some(rule)
    }

    /// 只针对此程序的入站规则
    pub fn is_about(&self, app: &str) -> bool {
        self.active && self.inbound && self.app.as_deref().is_some_and(|given| given.eq_ignore_ascii_case(app))
    }

    fn applies(&self, protocol: u16, port: u16) -> bool {
        self.protocol.is_none_or(|given| given == protocol) && self.ports.as_ref().is_none_or(|ports| ports.iter().any(|(from, to)| (*from..=*to).contains(&port)))
    }

    /// 适用于 profiles 中的任何一种
    fn within(&self, profiles: i32) -> bool {
        self.profiles.is_none_or(|given| given & profiles != 0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// 还没有针对本程序的规则：首次监听时系统会询问
    Unasked,
    Open,
    Blocked,
}

/// 手机能否连入：TCP 的两个端口与 mDNS 都须放行，且没有阻止本程序的规则（阻止优先于放行）
pub fn reach(rules: &[Rule], app: &str, profiles: i32, ports: [u16; 2]) -> Reach {
    let own: Vec<&Rule> = rules.iter().filter(|rule| rule.is_about(app)).collect();
    let needed = [(6, ports[0]), (6, ports[1]), (17, MDNS)];
    if own.iter().any(|rule| !rule.allows && rule.within(profiles) && needed.iter().any(|(protocol, port)| rule.applies(*protocol, *port))) {
        return Reach::Blocked;
    }
    let general = rules.iter().filter(|rule| rule.active && rule.inbound && rule.app.is_none());
    let allowing: Vec<&Rule> = own.iter().copied().chain(general).filter(|rule| rule.allows && !rule.limited && rule.within(profiles)).collect();
    if needed.iter().all(|(protocol, port)| allowing.iter().any(|rule| rule.applies(*protocol, *port))) {
        return Reach::Open;
    }
    if own.is_empty() { Reach::Unasked } else { Reach::Blocked }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Utc};

    #[test]
    fn start_times() {
        // 2026-12-01 08:00:00.5 UTC
        let started = 134_408_016_005_000_000;
        let ticks = |hours: u64| (started + 504_911_232_000_000_000 + hours * 36_000_000_000).to_string();
        let east = FixedOffset::east_opt(8 * 3600).unwrap();
        assert_eq!(same_start(started, "134408016005000000", &Utc), Some(true));
        assert_eq!(same_start(started, " 134408016014999999 ", &Utc), Some(true), "相差不到一秒");
        assert_eq!(same_start(started, "134408016025000001", &Utc), Some(false));
        assert_eq!(same_start(started, &ticks(8), &east), Some(true));
        assert_eq!(same_start(started, &ticks(8), &Utc), Some(false), "时区不同");
        assert_eq!(same_start(started, &ticks(0), &Utc), Some(true));
        for text in ["", "abc", "-5", "2026-12-01T08:00:00Z"] {
            assert_eq!(same_start(started, text, &Utc), None);
        }
        assert_eq!(same_start(started, &u64::MAX.to_string(), &Utc), Some(false));
    }

    #[test]
    fn other_machines() {
        const HERE: &str = "0A1b2c3d-0000-1111-2222-333344445555";
        for (domain, elsewhere) in [
            ("linux:0123456789abcdef:pid:[4026531836]", true),
            ("wsl:Ubuntu", true),
            ("win32:0a1b2c3d-0000-1111-2222-333344445555", false),
            ("win32:ffffffff-0000-1111-2222-333344445555", true),
            ("win32", false),
            ("DESKTOP-1234", false),
            ("", false),
        ] {
            assert_eq!(is_elsewhere(domain, HERE), elsewhere, "{domain}");
        }
    }

    #[test]
    fn windows_for_the_user() {
        const TOP: u32 = 0x100;
        assert!(is_shown(TOP, 800, 600) && is_shown(TOP | 0x4_0080, 800, 600));
        assert!(!is_shown(0x80, 800, 600), "工具窗口");
        assert!(!is_shown(TOP, 0, 0) && !is_shown(TOP, 100, 0));
    }

    #[test]
    fn desktop_apps() {
        for (path, tool) in [
            (r"C:\Program Files\WindowsApps\Claude_1.2.3.0_x64__pzs8sxrjxfjjc\app\Claude.exe", Some(Tool::Claude)),
            (r"C:\Users\x\AppData\Local\AnthropicClaude\app-1.0.0\claude.exe", Some(Tool::Claude)),
            (r"C:\Users\x\.local\bin\claude.exe", None),
            (r"C:\Users\x\AppData\Local\AnthropicClaude\claude-code\2.1.0\claude.exe", None),
            (r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1.0.0_x64__2p2nqsd0c76g0\app\Codex.exe", Some(Tool::Codex)),
            (r"C:\Users\x\AppData\Local\Programs\Antigravity\Antigravity.exe", Some(Tool::Antigravity)),
            (r"C:\Users\x\AppData\Local\Programs\FtAi Desktop\FtAi Desktop.exe", Some(Tool::Ftai)),
            (r"C:\Users\x\AppData\Local\Programs\FtAi Desktop\resources\binaries\ftai-rust-host.exe", None),
            (r"C:\Windows\explorer.exe", None),
            ("", None),
        ] {
            assert_eq!(desktop_tool(path), tool, "{path}");
        }
        assert!(is_desktop_app(Tool::Claude, "Claude_pzs8sxrjxfjjc!Claude") && is_desktop_app(Tool::Claude, "com.squirrel.AnthropicClaude.claude"));
        assert!(is_desktop_app(Tool::Codex, "OpenAI.Codex_2p2nqsd0c76g0!App") && !is_desktop_app(Tool::Codex, "OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0!ChatGPT"));
        assert!(is_desktop_app(Tool::Antigravity, "Google.Antigravity") && !is_desktop_app(Tool::Antigravity, "Google.Chrome"));
    }

    #[test]
    fn graphics() {
        let name = |pid: u32, engine: u32, kind: &str| format!("pid_{pid}_luid_0x00000000_0x0000C3E5_phys_0_eng_{engine}_engtype_{kind}");
        let result = busiest([(name(10, 0, "3D"), 20.0), (name(10, 1, "Copy"), 15.0), (name(10, 2, "Copy"), 25.0), (name(11, 0, "3D"), 130.0), (name(12, 0, "3D"), 0.0), ("_Total".into(), 90.0), ("pid_x_luid".into(), 1.0)]);
        assert_eq!(result, HashMap::from([(10, 40.0), (11, 100.0), (12, 0.0)]));
    }

    #[test]
    fn memory_pressure() {
        use PressureLevel::*;
        let at = |used, commit, previous| pressure(Memory { used, commit, low: false }, previous);
        assert_eq!([at(50.0, 60.0, Normal), at(90.0, 60.0, Normal), at(80.0, 85.0, Normal), at(96.0, 80.0, Normal), at(96.0, 85.0, Normal), at(50.0, 95.0, Normal)], [Normal, Warning, Warning, Warning, Critical, Critical]);
        assert_eq!(pressure(Memory { used: 10.0, commit: 10.0, low: true }, Normal), Critical);
        // 降级须低于阈值五个百分点
        assert_eq!([at(86.0, 60.0, Warning), at(84.9, 79.9, Warning), at(50.0, 91.0, Critical), at(50.0, 89.0, Critical), at(91.0, 81.0, Critical)], [Warning, Normal, Critical, Warning, Critical]);
        assert_eq!(at(86.0, 60.0, Critical), Warning, "自告急降下的，同样以降级的界线判断是否偏高");
        assert_eq!(pressure_percent(Memory { used: 61.4, commit: 72.6, low: false }), 73);
    }

    #[test]
    fn holders_are_separated() {
        let held = [3, 4, 90];
        let mut calls = 0;
        let found = separate(100, &mut |range| {
            calls += 1;
            held.into_iter().filter(|at| range.contains(at)).collect::<Vec<usize>>()
        });
        assert_eq!(found, HashMap::from(held.map(|at| (at, vec![at]))));
        assert!(calls < 40, "{calls}");
        assert!(separate(0, &mut |_| vec![1]).is_empty());
        assert_eq!(separate(1, &mut |_| vec![1]), HashMap::from([(0, vec![1])]));
    }

    #[test]
    fn installers() {
        let none = || -> Read<Vec<String>> { panic!("只有 msiexec 须看参数") };
        assert!(is_installer("Sessions Helper-0.2.1-installer.exe", none) && !is_installer("sessions-helper.exe", none) && !is_installer("Sessions Helper_0.2.1_x64-setup.exe", none));
        let msi = |read: Read<&str>| is_installer("msiexec.exe", || match read {
            Read::Value(path) => Read::Value([r"C:\Windows\System32\msiexec.exe", "/i", path, "/passive"].map(String::from).to_vec()),
            Read::Missing => Read::Missing,
            Read::Denied => Read::Denied,
        });
        assert!(msi(Read::Value(r"C:\Users\x\AppData\Local\Temp\Sessions Helper-0.2.1-updater-AbCdEf\Sessions Helper-0.2.1-installer.msi")) && msi(Read::Denied));
        assert!(!msi(Read::Value(r"C:\Users\x\Downloads\other.msi")) && !msi(Read::Missing));
    }

    #[test]
    fn toasts() {
        let token = "0123456789abcdef0123456789abcdef";
        let note = Note { title: "修复 <登录> & “测试”".into(), subtitle: Some(String::new()), body: "需要\u{1}操作".into(), sound: "Glass".into(), urgent: true, open: Some(token.into()), buttons: vec![("继续'运行'".into(), token.into())], ..Note::default() };
        assert_eq!(
            toast(&note),
            format!(
                r#"<toast activationType="protocol" launch="sessionshelper://{token}" duration="long"><visual><binding template="ToastGeneric"><text>修复 &lt;登录&gt; &amp; “测试”</text><text>需要操作</text></binding></visual><actions><action activationType="protocol" content="继续&apos;运行&apos;" arguments="sessionshelper://{token}"/></actions><audio src="ms-winsoundevent:Notification.Default"/></toast>"#
            )
        );
        assert_eq!(toast(&Note { title: "a".into(), ..Note::default() }), r#"<toast><visual><binding template="ToastGeneric"><text>a</text></binding></visual><audio silent="true"/></toast>"#);
        let page = toast(&Note { title: "a".into(), open: Some(token.into()), page: Some("https://example.com/a?b&c".into()), ..Note::default() });
        assert!(page.starts_with(r#"<toast activationType="protocol" launch="https://example.com/a?b&amp;c">"#), "{page}");
        assert_eq!(tag("action-1"), "action-1");
        let (long, other) = (tag(&"工".repeat(65)), tag(&"作".repeat(65)));
        assert!(long.len() == 64 && long != other);
    }

    #[test]
    fn labels() {
        assert_eq!(fit("短", 5), "短");
        assert_eq!(fit("abcdef", 5), "abcd…");
        assert_eq!(fit("ab😀cd", 4), "ab…", "不拆开占两个单位的字符");
        assert_eq!(menu_text("  a & b\tc\nd "), "a && b c d");
        assert_eq!((color_ref("#102030"), color_ref("red")), (Some(0x0030_2010), None));
    }

    #[test]
    fn pictures() {
        let mut multiplied = [10, 20, 40, 128, 0, 0, 0, 0];
        picture(&mut multiplied);
        assert_eq!(multiplied, [80, 40, 20, 128, 0, 0, 0, 0]);
        let mut straight = [10, 20, 200, 128, 1, 2, 3, 255];
        picture(&mut straight);
        assert_eq!(straight, [200, 20, 10, 128, 3, 2, 1, 255]);
        let mut opaque = [10, 20, 30, 0];
        picture(&mut opaque);
        assert_eq!(opaque, [30, 20, 10, 255]);
    }

    #[test]
    fn firewall_rules() {
        const APP: &str = r"C:\Users\x\AppData\Local\Sessions Helper\sessions-helper.exe";
        let rule = |text: &str| Rule::parse(&format!("v2.32|{text}|")).unwrap();
        let asked = |action: &str, protocol: u16, profile: &str| rule(&format!(r"Action={action}|Active=TRUE|Dir=In|Protocol={protocol}|{profile}App=C:\users\x\appdata\local\sessions helper\sessions-helper.exe|Name=Sessions Helper"));
        let check = |rules: &[Rule], profiles| reach(rules, APP, profiles, [8443, 8444]);
        assert_eq!(check(&[], PRIVATE), Reach::Unasked);
        // 用户在系统的询问中允许：两条规则，不限端口
        let allowed = [asked("Allow", 6, "Profile=Private|"), asked("Allow", 17, "Profile=Private|")];
        assert_eq!((check(&allowed, PRIVATE), check(&allowed, 4), check(&allowed, 6)), (Reach::Open, Reach::Blocked, Reach::Open));
        assert_eq!(check(&allowed[..1], PRIVATE), Reach::Blocked, "名称的应答没有放行");
        assert_eq!(check(&[allowed[0].clone(), allowed[1].clone(), asked("Block", 6, "")], PRIVATE), Reach::Blocked, "阻止优先");
        assert_eq!(check(&[asked("Block", 6, "Profile=Public|"), asked("Block", 17, "Profile=Public|")], PRIVATE), Reach::Blocked, "已作答而没有允许");
        // 由本应用写下的，限定端口
        let own = [
            rule(&format!("Action=Allow|Active=TRUE|Dir=In|Protocol=6|Profile=Private|LPort=8443|LPort=8444|App={APP}|Name=a")),
            rule(&format!("Action=Allow|Active=TRUE|Dir=In|Protocol=17|Profile=Private|LPort=5353|App={APP}|Name=b")),
        ];
        assert_eq!(check(&own, PRIVATE), Reach::Open);
        assert_eq!(reach(&own, APP, PRIVATE, [9000, 9001]), Reach::Blocked, "端口改变之后");
        assert_eq!(reach(&own, r"D:\sessions-helper.exe", PRIVATE, [8443, 8444]), Reach::Unasked, "另一处的程序");
        // 用户自行按端口放行；停用的、出站的、只限某项服务的都不算
        let general = [rule("Action=Allow|Active=TRUE|Dir=In|Protocol=6|LPort2_10=8000-9000|Name=dev"), rule("Action=Allow|Active=TRUE|Dir=In|Protocol=17|Name=udp")];
        assert_eq!(check(&general, 4), Reach::Open);
        for text in ["Action=Allow|Active=FALSE|Dir=In|Name=a", "Action=Allow|Active=TRUE|Dir=Out|Name=a", "Action=Allow|Active=TRUE|Dir=In|Svc=dnscache|Name=a", "Action=Allow|Active=TRUE|Dir=In|Protocol=6|LPort=RPC|Name=a"] {
            assert_eq!(check(&[rule(text)], PRIVATE), Reach::Unasked, "{text}");
        }
        assert_eq!(Rule::parse("nonsense"), None);
    }
}
