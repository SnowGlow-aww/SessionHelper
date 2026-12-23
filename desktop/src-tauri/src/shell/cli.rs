//! 命令行。只处理一件事便退出的在建立窗口之前执行，因此大多不需要图形环境，远程登录时同样可用。

use super::{instance, request, shot};
use crate::context::Reply;
use crate::contract::{Language, Session};
use crate::files::{self, Paths};
use crate::settings::Store;
use crate::sources::Scanner;
use crate::updates::guard;
use crate::usage::Usage;
use crate::t;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const IDENTIFIER: &str = "org.sessionshelper.desktop";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// 演示：内容虚构，不读写数据，窗口不显示
    pub demo: bool,
    /// 开机启动：不显示窗口
    pub background: bool,
    /// 与 background 一并由自动更新给出：没有托盘时，恢复先前已最小化的主窗口
    pub minimized: bool,
    /// 截图的文件夹，与场景清单
    pub shot: Option<PathBuf>,
    pub scenes: Option<PathBuf>,
    /// 演示的语言；截图时每种语言各用一个进程，见 [`shot`]
    pub language: Option<Language>,
}

impl Options {
    /// 不认识的一律略过：系统与桌面环境可能附加参数
    pub fn parse(arguments: impl Iterator<Item = String>) -> Self {
        let mut options = Options::default();
        let mut arguments = arguments.skip(1);
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--demo" => options.demo = true,
                "--background" => options.background = true,
                "--minimized" => options.minimized = true,
                "--shot" => options.shot = arguments.next().map(PathBuf::from),
                "--scenes" => options.scenes = arguments.next().map(PathBuf::from),
                "--language" => options.language = arguments.next().and_then(|language| serde_json::from_value(language.into()).ok()),
                _ => {}
            }
        }
        // 截图只在演示中进行，以免拍下真实的会话
        options.demo |= options.shot.is_some();
        options
    }
}

/// 本应用的参数。由链接启动的，只留下链接：Windows 把链接原样写进命令行，其中的引号会使其后的文字成为另外的参数，
/// 而任何程序都能打开这样的链接
pub fn arguments(given: impl Iterator<Item = String>) -> Vec<String> {
    let mut given: Vec<String> = given.collect();
    if let Some(at) = given.iter().skip(1).position(|argument| is_link(argument)) {
        given.swap(1, at + 1);
        given.truncate(2);
    }
    given
}

/// 协议的名称不分大小写
pub fn is_link(argument: &str) -> bool {
    const SCHEME: &str = "sessionshelper:";
    argument.get(..SCHEME.len()).is_some_and(|start| start.eq_ignore_ascii_case(SCHEME))
}

/// 只处理一件事便退出的命令，返回退出码；不是这样的命令时为 `None`
pub fn run(arguments: &[String]) -> Option<i32> {
    let given = |name: &str| arguments.iter().skip(1).position(|argument| argument == name).map(|at| &arguments[at + 2..]);
    // 由本应用自己启动的，不向终端输出
    if let Some(rest) = given(guard::COMMAND) {
        return Some(guard::run(rest));
    }
    #[cfg(target_os = "linux")]
    if let Some(rest) = given("--guard") {
        crate::sys::linux::guard::run(Path::new(rest.first()?));
        return Some(0);
    }
    #[cfg(windows)]
    if let Some(rest) = given("--firewall") {
        let ports: Vec<u16> = rest.iter().take(2).filter_map(|port| port.parse().ok()).collect();
        return Some(if let [first, second] = ports[..] { crate::sys::windows::firewall::run([first, second]) } else { 2 });
    }
    let demo = given("--demo").is_some();
    let command: Box<dyn FnOnce() -> i32> = if given("--help").or(given("-h")).is_some() {
        Box::new(help)
    } else if given("--version").or(given("-V")).is_some() {
        Box::new(|| say(format!("Sessions Helper {}", crate::updates::VERSION)))
    } else if given("--json").is_some() {
        Box::new(move || print_json(demo))
    } else if given("--import-cc-switch").is_some() {
        Box::new(import_cc_switch)
    } else if let Some(rest) = given("--add-phone") {
        let (folder, minutes) = (rest.first().cloned(), rest.get(1).and_then(|minutes| minutes.parse().ok()).unwrap_or(10));
        Box::new(move || folder.map_or_else(help, |folder| add_phone(Path::new(&folder), minutes)))
    } else if given("--quit").is_some() {
        Box::new(quit)
    } else {
        // 截图：每种语言各启动一个进程，由本进程汇总结果
        let options = Options::parse(arguments.iter().cloned());
        let (folder, None) = (options.shot?, options.language) else { return None };
        let scenes = options.scenes;
        Box::new(move || shot::each_language(&folder, scenes.as_deref()))
    };
    console();
    Some(command())
}

fn say(text: impl std::fmt::Display) -> i32 {
    println!("{text}");
    0
}

fn complain(text: impl std::fmt::Display) -> i32 {
    eprintln!("{text}");
    1
}

fn help() -> i32 {
    settings();
    say(t!("用法：sessions-helper [选项]

  --background                 启动而不打开窗口
  --quit                       退出正在运行的 Sessions Helper，恢复已暂停的进程
  --json                       输出一次扫描结果，便于排查；其中含有会话名称
  --add-phone <文件夹> [分钟]  开启手机访问，并把证书与二维码存入该文件夹；二维码默认十分钟内有效
  --import-cc-switch           导入 CC Switch 的用量记录、模型价格与显示设置；须先退出应用
  --version                    版本
  --help                       此说明"))
}

/// 发布版在 Windows 上没有自己的控制台；由终端启动时接到该终端。输出已改为写入文件或管道的，保持不变
fn console() {
    #[cfg(all(windows, not(debug_assertions)))]
    {
        use std::os::windows::io::AsRawHandle;
        // windows 库的这一部分没有启用，而只需要这一个函数
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        if std::io::stdout().as_raw_handle().is_null() {
            // SAFETY：没有指针参数；没有上级控制台时返回 0，不影响后续
            unsafe { AttachConsole(u32::MAX) };
        }
    }
}

/// 数据文件夹等的位置，与 Tauri 的 `app_local_data_dir()` 相同。命令行可能没有图形环境，因此自行得出
pub fn paths() -> Option<Paths> {
    let home = std::env::home_dir()?;
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let local = if cfg!(windows) {
        absolute("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local"))
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        absolute("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"))
    };
    Some(Paths { data: local.join(IDENTIFIER).join("data"), phone: PathBuf::new(), home })
}

/// 系统语言。界面运行时由系统层得出，这里只需分出中文与其他
fn languages() -> Vec<String> {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // 低十位为语言：4 为中文。SAFETY：没有参数
        vec![if unsafe { GetUserDefaultUILanguage() } & 0x3ff == 4 { "zh" } else { "en" }.into()]
    }
    #[cfg(not(windows))]
    {
        let found = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|name| std::env::var(name).ok()).find(|value| !value.is_empty());
        found.map(|value| if value.starts_with("zh") { "zh".into() } else { value }).into_iter().collect()
    }
}

/// 读取设置，并使此后的文字采用设置中的语言
fn settings() -> Option<(Paths, Arc<Store>)> {
    let paths = paths()?;
    let store = Arc::new(Store::open(&paths.data, languages()));
    Some((paths, store))
}

/// `--json`：与 macOS 版的输出相同
fn print_json(demo: bool) -> i32 {
    let Some((_, store)) = settings() else { return complain(t!("无法得知家目录的位置")) };
    if cfg!(target_os = "linux") && ["DISPLAY", "WAYLAND_DISPLAY"].iter().all(|name| std::env::var_os(name).is_none()) {
        return complain(t!("须在图形会话中运行"));
    }
    // 系统层须由应用取得；只建立，不运行，因此不会出现窗口与托盘
    let app = match tauri::Builder::default().build(crate::assets()) {
        Ok(app) => app,
        Err(error) => return complain(error),
    };
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();
    let mut scanner = Scanner::new(&crate::sys::connect(app.handle(), events, demo));
    let settings = store.get();
    let mut scan = || {
        let began = Instant::now();
        (scanner.scan(&settings.app, crate::demo::now()), format!("{:.3} seconds", began.elapsed().as_secs_f64()))
    };
    let ((_, first), (snapshot, next)) = (scan(), scan());
    let summary = crate::sources::summary(&snapshot.sessions);
    let output = json!({
        "firstScan": first, "nextScan": next, "runningAgents": summary.agents, "runningSessions": summary.running, "waitingSessions": summary.waiting.len(),
        "sessions": snapshot.sessions.iter().map(session).collect::<Vec<_>>(),
    });
    say(format!("{output:#}"))
}

fn session(session: &Session) -> Value {
    let agent = |agent: &crate::contract::Agent| {
        json!({
            "id": agent.id, "title": agent.title, "model": agent.usage.model.clone().unwrap_or_default(), "effort": agent.usage.effort.clone().unwrap_or_default(),
            "phase": agent.phase.clone().unwrap_or_default(), "depth": agent.depth, "started": agent.started_at.unwrap_or(0) as f64 / 1000.0,
        })
    };
    json!({
        "id": session.id, "tool": session.tool, "name": session.name, "state": session.label, "model": session.usage.model.clone().unwrap_or_default(),
        "effort": session.usage.effort.clone().unwrap_or_default(), "ultracode": session.ultracode, "commands": session.commands, "agents": session.agents.iter().map(agent).collect::<Vec<_>>(),
        "workflows": session.workflows.iter().map(|flow| json!({ "id": flow.id, "name": flow.name, "finished": flow.finished, "failed": flow.failed, "running": crate::sources::running(&flow.agents).map(agent).collect::<Vec<_>>() })).collect::<Vec<_>>(),
    })
}

/// `--import-cc-switch`：与设置中的导入相同。请先退出应用
fn import_cc_switch() -> i32 {
    let Some((paths, store)) = settings() else { return complain(t!("无法得知家目录的位置")) };
    let Some(_lock) = instance::acquire(&paths.data, Duration::ZERO) else { return complain(t!("Sessions Helper 正在运行，请先退出，或在设置中导入")) };
    // 待恢复的备份须在打开数据库之前换入；其中可能有设置，因此重新读取
    crate::backup::finish_restore(&paths);
    drop(store);
    let store = Arc::new(Store::open(&paths.data, languages()));
    let usage = Usage::start(&paths, store);
    let work = async {
        let result = usage.import_cc_switch().await?;
        say(t!("请求 {0}，每日合计 {1}，价格 {2}，日志进度 {3}", result.requests, result.days, result.pricing, result.files));
        if !result.offer.is_empty() {
            usage.adopt_cc_switch().await?;
            say(t!("已采用 CC Switch 的显示设置"));
        }
        Reply::Ok(())
    };
    tauri::async_runtime::block_on(work).map_or_else(|error| complain(t!("导入失败：{0}", error.message)), |()| 0)
}

/// `--add-phone <文件夹> [分钟]`：请正在运行的应用开启手机访问并准备添加手机，把证书、二维码与说明存入该文件夹。供不在电脑前时使用
fn add_phone(folder: &Path, minutes: u32) -> i32 {
    let Some((paths, _)) = settings() else { return complain(t!("无法得知家目录的位置")) };
    if !instance::held(&paths.data) {
        return complain(t!("Sessions Helper 没有运行，请先打开"));
    }
    let id = match request::send(&paths.data, request::Kind::AddPhone { minutes: minutes.clamp(1, 1440) }) {
        Ok(id) => id,
        Err(error) => return complain(t!("写入失败：{0}", error)),
    };
    let Some(answer) = request::wait(&paths.data, id, Duration::from_secs(20)) else { return complain(t!("没有收到应答，请重试")) };
    if let Some(problem) = &answer.problem {
        return complain(t!("无法开启：{0}", problem));
    }
    match save(folder, &answer) {
        Ok(()) => {
            say(t!("已存入 {0}", folder.display()));
            answer.pairing.map_or(0, |code| say(t!("登记：{0}", code.text)))
        }
        Err(error) => complain(t!("写入失败：{0}", error)),
    }
}

/// 二维码与说明中有登记所用的口令，因此只有本用户可以读取
fn save(folder: &Path, answer: &request::Answer) -> std::io::Result<()> {
    use base64::prelude::{Engine, BASE64_STANDARD};
    #[allow(unused_mut)]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(folder)?;
    let certificate = BASE64_STANDARD.decode(&answer.certificate).unwrap_or_default();
    if !certificate.is_empty() {
        files::replace(&folder.join("Sessions Helper.cer"), &certificate)?;
    }
    files::replace(&folder.join(t!("添加手机.html")), request::card(answer).as_bytes())?;
    for (code, name) in [(&answer.download, t!("1 下载证书.png")), (&answer.pairing, t!("2 登记通行密钥.png"))] {
        if let Some(image) = code.as_ref().and_then(request::png) {
            files::replace(&folder.join(name), &image)?;
        }
    }
    Ok(())
}

/// `--quit`：请正在运行的应用退出，等到确已退出。没有在运行的，视为已经完成
fn quit() -> i32 {
    let Some((paths, _)) = settings() else { return complain(t!("无法得知家目录的位置")) };
    if !instance::held(&paths.data) {
        return 0;
    }
    if let Err(error) = request::send(&paths.data, request::Kind::Quit) {
        return complain(t!("写入失败：{0}", error));
    }
    if instance::acquire(&paths.data, Duration::from_secs(20)).is_some() { 0 } else { complain(t!("没有收到应答，请重试")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(text: &str) -> Vec<String> {
        super::arguments(std::iter::once("sessions-helper").chain(text.split_whitespace()).map(String::from))
    }

    /// 链接中的引号夹带的命令一概不执行
    #[test]
    fn links_carry_no_commands() {
        for text in ["sessionshelper:x --version", "SessionsHelper://0123 --add-phone /tmp/x", "--version sessionshelper:x", "sessionshelper:x --shot /tmp/x --demo"] {
            let given = arguments(text);
            assert!(given.len() == 2 && is_link(&given[1]), "{given:?}");
            assert_eq!((run(&given), Options::parse(given.iter().cloned())), (None, Options::default()), "{text}");
        }
        assert_eq!(arguments("--demo --background").len(), 3);
        assert!(!is_link("会话") && !is_link("sessionshelper"));
    }

    #[test]
    #[cfg(unix)]
    fn pairing_codes_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("sessions-helper-phone-{}", uuid::Uuid::new_v4()));
        let code = crate::contract::QrCode { text: "https://x/#0123".into(), size: 21, path: "M0 0h1v1z".into() };
        let answer = request::Answer { pairing: Some(code.clone()), download: Some(code), certificate: "AAAA".into(), ..Default::default() };
        let folder = base.join("里层");
        // 先前留下的同名文件，其权限不沿用
        std::fs::create_dir_all(&base).unwrap();
        for _ in 0..2 {
            save(&folder, &answer).unwrap();
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            let files: Vec<PathBuf> = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path()).collect();
            assert!(files.len() == 4 && mode(&folder) == 0o700 && files.iter().all(|path| mode(path) == 0o600), "{files:?}");
            files.iter().for_each(|path| std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap());
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn options() {
        let parse = |text: &str| Options::parse(arguments(text).into_iter());
        assert_eq!(parse(""), Options::default());
        assert_eq!(parse("--unknown x --background"), Options { background: true, ..Options::default() });
        assert_eq!(parse("--background --minimized"), Options { background: true, minimized: true, ..Options::default() });
        let shot = parse("--shot out --scenes a.json --language en");
        assert_eq!(shot, Options { demo: true, shot: Some("out".into()), scenes: Some("a.json".into()), language: Some(Language::English), ..Options::default() });
        assert_eq!(parse("--demo --language xx").language, None);
        assert_eq!(parse("--shot"), Options::default());
    }

    #[test]
    fn ordinary_starts_are_not_commands() {
        for text in ["", "--background", "--demo", "sessionshelper://0123", "--shot out --language en", "--unknown"] {
            assert_eq!(run(&arguments(text)), None, "{text}");
        }
        assert_eq!(run(&arguments("--version")), Some(0));
    }

    #[test]
    fn data_is_kept_for_the_user() {
        let paths = paths().unwrap();
        assert!(paths.data.is_absolute() && paths.data.ends_with("org.sessionshelper.desktop/data") && !instance::held(Path::new("/没有/此处")));
        assert!(include_str!("../../tauri.conf.json").contains(&format!("\"identifier\": \"{IDENTIFIER}\"")));
    }
}
