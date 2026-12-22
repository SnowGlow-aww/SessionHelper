//! 桌面环境的约定：应用的登记文件与图标、语言、设备名称、防火墙的设置。都由给出的文件夹与文字得出，可在任何系统上测试。

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// 一个应用的登记（`*.desktop`）
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// 文件名，不含扩展名
    pub id: String,
    pub icon: String,
    /// 执行的程序，不含路径与参数
    pub program: String,
    /// 能打开的协议
    pub schemes: Vec<String>,
}

pub fn entry(id: &str, text: &str) -> Entry {
    let mut entry = Entry { id: id.to_string(), ..Entry::default() };
    let lines = text.lines().map(str::trim).skip_while(|line| *line != "[Desktop Entry]").skip(1);
    for line in lines.take_while(|line| !line.starts_with('[')) {
        let Some((name, value)) = line.split_once('=') else { continue };
        let value = value.trim_start();
        match name.trim_end() {
            "Icon" => entry.icon = value.to_string(),
            "Exec" => entry.program = program(value),
            "MimeType" => entry.schemes = value.split(';').filter_map(|kind| kind.trim().strip_prefix("x-scheme-handler/")).map(str::to_string).collect(),
            _ => {}
        }
    }
    entry
}

/// 命令中的程序：路径可以加引号，之前可能以 env 设定变量
fn program(command: &str) -> String {
    let (mut words, mut word, mut quoted, mut escaped) = (Vec::new(), String::new(), false, false);
    for c in command.chars() {
        if std::mem::take(&mut escaped) {
            word.push(c);
            continue;
        }
        match c {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            ' ' if !quoted => words.push(std::mem::take(&mut word)),
            _ => word.push(c),
        }
    }
    words.push(word);
    let name = words.into_iter().find(|word| !word.is_empty() && word != "env" && !word.ends_with("/env") && !word.contains('='));
    name.and_then(|word| Some(Path::new(&word).file_name()?.to_string_lossy().into_owned())).unwrap_or_default()
}

/// 存放应用登记与图标的文件夹，按优先次序：用户的、系统的，以及 Flatpak 与 Snap 导出的
pub fn data_folders(home: &Path, variable: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let own = variable("XDG_DATA_HOME").filter(|path| path.starts_with('/')).map_or_else(|| home.join(".local/share"), PathBuf::from);
    let shared = variable("XDG_DATA_DIRS").filter(|paths| !paths.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut folders = vec![own];
    folders.extend(shared.split(':').filter(|path| path.starts_with('/')).map(PathBuf::from));
    // 会话没有载入登录时的设置时，上述变量中可能没有这几处
    folders.extend([home.join(".local/share/flatpak/exports/share"), "/var/lib/flatpak/exports/share".into(), "/var/lib/snapd/desktop".into(), "/usr/share".into()]);
    let mut unique: Vec<PathBuf> = Vec::new();
    for folder in folders {
        if !unique.contains(&folder) {
            unique.push(folder);
        }
    }
    unique
}

pub fn entries(folders: &[PathBuf]) -> Vec<Entry> {
    let files = folders.iter().flat_map(|folder| fs::read_dir(folder.join("applications")).into_iter().flatten().flatten().map(|file| file.path()));
    files.filter(|path| path.extension() == Some(OsStr::new("desktop"))).filter_map(|path| Some(entry(&path.file_stem()?.to_string_lossy(), &fs::read_to_string(&path).ok()?))).collect()
}

/// 图标文件。登记中可以是路径，也可以是名称；名称在 hicolor 中查找——应用都把自己的图标放在那里，不受用户所选图标主题的影响
pub fn icon(name: &str, folders: &[PathBuf]) -> Option<PathBuf> {
    const SIZES: [&str; 9] = ["512x512", "256x256", "scalable", "1024x1024", "192x192", "128x128", "96x96", "64x64", "48x48"];
    if name.is_empty() {
        return None;
    }
    if name.starts_with('/') {
        return Some(PathBuf::from(name)).filter(|path| path.is_file());
    }
    // 有的登记写有扩展名
    let name = name.strip_suffix(".png").or_else(|| name.strip_suffix(".svg")).unwrap_or(name);
    let in_theme = folders.iter().flat_map(|folder| SIZES.iter().map(move |size| folder.join("icons/hicolor").join(size).join("apps")));
    let others = folders.iter().flat_map(|folder| [folder.join("icons"), folder.join("pixmaps")]);
    in_theme.chain(others).flat_map(|folder| [folder.join(format!("{name}.png")), folder.join(format!("{name}.svg"))]).find(|path| path.is_file())
}

/// 系统语言，按优先次序，写成 `zh-CN` 的形式。LANGUAGE 可列多个，但语言为 C 时不起作用，与 gettext 的规则相同
pub fn languages(variable: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let set = |name: &str| variable(name).filter(|value| !value.is_empty());
    let Some(main) = set("LC_ALL").or_else(|| set("LC_MESSAGES")).or_else(|| set("LANG")) else { return vec![] };
    let tag = |locale: &str| locale.split(['.', '@']).next().unwrap_or_default().replace('_', "-");
    let main = tag(&main);
    if main == "C" || main == "POSIX" {
        return vec!["en".into()];
    }
    let mut all: Vec<String> = set("LANGUAGE").iter().flat_map(|list| list.split(':')).map(tag).filter(|tag| !tag.is_empty()).collect();
    if !all.contains(&main) {
        all.push(main);
    }
    all
}

/// `NAME=值` 形式的文件，如 `/etc/machine-info`、`/etc/locale.conf`、`/etc/ufw/ufw.conf`
pub fn assignments(text: &str) -> HashMap<String, String> {
    let lines = text.lines().map(str::trim).filter(|line| !line.starts_with('#')).filter_map(|line| line.split_once('='));
    lines.map(|(name, value)| (name.trim().to_string(), value.trim().trim_matches(['"', '\'']).to_string())).collect()
}

/// firewalld 中的一条端口规则，如 `1025-65535`、`tcp`，是否包含该端口
pub fn covers(ports: &[(String, String)], port: u16, protocol: &str) -> bool {
    ports.iter().filter(|(_, kind)| kind == protocol).any(|(range, _)| {
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        first.parse::<u16>().ok().zip(last.parse::<u16>().ok()).is_some_and(|(first, last)| (first..=last).contains(&port))
    })
}

/// 不通往局域网的网卡：容器与虚拟机的
pub fn is_virtual(interface: &str) -> bool {
    ["lo", "docker", "br-", "veth", "virbr", "vnet", "lxc", "lxd", "podman", "cni", "tun", "tap", "wg"].iter().any(|prefix| interface.starts_with(prefix))
}
