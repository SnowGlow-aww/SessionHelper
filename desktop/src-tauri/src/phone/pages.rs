//! 手机页面的文件（仓库根目录的 `phone/`，与 macOS 版相同）。启动时一次读入；只提供清单中的，请求的路径从不用于访问磁盘。

use super::digest;
use super::server::Response;
use crate::contract::Language;
use crate::i18n;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::collections::BTreeMap;
use std::path::Path;

const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; worker-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const FILES: [(&str, &str); 13] = [
    ("index.html", "text/html"),
    ("certificate.html", "text/html"),
    ("certificate.en.html", "text/html"),
    ("app.css", "text/css"),
    ("app.js", "text/javascript"),
    ("push.js", "text/javascript"),
    ("sw.js", "text/javascript"),
    ("glass.js", "text/javascript"),
    ("glass.css", "text/css"),
    ("manifest.webmanifest", "application/manifest+json"),
    ("apple-touch-icon.png", "image/png"),
    ("icon-512.png", "image/png"),
    ("en.json", "application/json"),
];
/// 不直接提供：译文随 strings.js 给出，两个证书页在下载证书的端口
const HIDDEN: [&str; 3] = ["en.json", "certificate.html", "certificate.en.html"];
/// 系统与浏览器按惯例的名称索取图标，不一定依照页面所写
const ICONS: [&str; 3] = ["apple-touch-icon-precomposed.png", "apple-touch-icon-180x180.png", "favicon.ico"];

pub struct Pages {
    files: BTreeMap<&'static str, Response>,
    /// 全部文件的摘要
    version: String,
}

impl Pages {
    pub fn load(folder: &Path) -> Self {
        let mut files = BTreeMap::new();
        for (name, kind) in FILES {
            match std::fs::read(folder.join(name)) {
                Ok(data) => {
                    let headers: &[(&str, &str)] = if kind == "image/png" { &[("Cache-Control", "max-age=86400")] } else { &[("Cache-Control", "no-cache"), ("Content-Security-Policy", POLICY), ("X-Frame-Options", "DENY")] };
                    files.insert(name, Response::new(kind, headers, data));
                }
                Err(error) => log::warn!("{name}: {error}"),
            }
        }
        let version = digest(&files.values().flat_map(|file| file.body.iter().copied()).collect::<Vec<u8>>());
        Pages { files, version }
    }

    /// path 以 / 开头
    pub fn file(&self, path: &str) -> Option<&Response> {
        let name = path.strip_prefix('/')?;
        let name = if ICONS.contains(&name) { "apple-touch-icon.png" } else { name };
        self.files.get(name).filter(|_| !HIDDEN.contains(&name))
    }

    /// 页面的版本：文件、对本机的称呼与语言改变后，手机都须重新载入
    pub fn mark(&self, device: &str) -> String {
        format!("{}-{}", digest(format!("{} {device}", self.version).as_bytes()), i18n::tag(i18n::current()))
    }

    /// 首页写明所载入的页面与主题的版本，供其日后比较
    pub fn index(&self, device: &str, theme: &str) -> Option<Response> {
        let language = format!("lang=\"{}\"", i18n::tag(i18n::current()));
        // 图标直接写在页面中：iOS 添加到主屏幕时另由一个下载器取图标，它找不到 .local 的地址，取不到即为空白
        let icon = self.files.get("apple-touch-icon.png").map_or_else(String::new, |file| format!("data:image/png;base64,{}", STANDARD.encode(&file.body)));
        Some(edited(self.files.get("index.html")?, &[("@icon@", &icon), ("@page@", &self.mark(device)), ("@theme@", theme), ("lang=\"zh-Hans\"", &language)]))
    }

    /// 页面自身文字的译文，与对本机的称呼；原文即为中文，不需要译文
    pub fn strings(&self, device: &str) -> Response {
        let table = self.files.get("en.json").filter(|_| i18n::current() == Language::English).map_or_else(|| "{}".into(), |file| String::from_utf8_lossy(&file.body));
        let name = serde_json::Value::from(device);
        Response::new("text/javascript", &[("Cache-Control", "no-cache")], format!("window.DEVICE = {name};\nwindow.STRINGS = {table};\n"))
    }

    /// 说明如何信任证书的页面。名称即证书在手机的信任设置中显示的
    pub fn certificate(&self, name: &str, device: &str) -> Option<Response> {
        let file = if i18n::current() == Language::English { "certificate.en.html" } else { "certificate.html" };
        Some(edited(self.files.get(file)?, &[("@name@", &escape(name)), ("@device@", &escape(device))]))
    }
}

fn edited(file: &Response, changes: &[(&str, &str)]) -> Response {
    let text = changes.iter().fold(String::from_utf8_lossy(&file.body).into_owned(), |text, (old, new)| text.replace(old, new));
    Response { body: text.into_bytes(), ..file.clone() }
}

/// 设备名称由用户自定，写入 HTML 之前须转义
fn escape(text: &str) -> String {
    text.chars().map(|c| match c {
        '&' => "&amp;".to_string(),
        '<' => "&lt;".to_string(),
        '>' => "&gt;".to_string(),
        '"' => "&quot;".to_string(),
        '\'' => "&#39;".to_string(),
        other => other.to_string(),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_files_are_given() {
        let pages = Pages::load(&crate::files::phone_pages(None));
        assert_eq!(pages.files.len(), FILES.len());
        for path in ["/app.js", "/sw.js", "/glass.css", "/manifest.webmanifest", "/favicon.ico"] { assert!(pages.file(path).is_some(), "{path}"); }
        for path in ["/", "", "/en.json", "/certificate.html", "/certificate.en.html", "/../Cargo.toml", "/glass/app.ts", "/phone.json"] { assert!(pages.file(path).is_none(), "{path}"); }
        assert!(pages.file("/sw.js").unwrap().header("content-security-policy").unwrap().contains("worker-src 'self'"));
    }

    #[test]
    fn the_home_screen_icon_is_part_of_the_page() {
        let pages = Pages::load(&crate::files::phone_pages(None));
        let page = String::from_utf8(pages.index("PC", "t").unwrap().body).unwrap();
        let icon = STANDARD.encode(&pages.file("/apple-touch-icon.png").unwrap().body);
        assert!(page.contains(&format!("<link rel=\"apple-touch-icon\" sizes=\"180x180\" href=\"data:image/png;base64,{icon}\">")) && !page.contains("@icon@"));
    }

    #[test]
    fn the_device_name_is_written_safely() {
        let pages = Pages::load(&crate::files::phone_pages(None));
        let device = "小明的 <b>\"PC\" & 'x'"; // 不译
        let text = |response: Response| String::from_utf8(response.body).unwrap();
        let page = text(pages.certificate("Sessions Helper a.local", device).unwrap());
        assert!(page.contains("小明的 &lt;b&gt;&quot;PC&quot; &amp; &#39;x&#39;") && page.contains("“Sessions Helper a.local”") && !page.contains('@')); // 不译
        let strings = text(pages.strings(device));
        assert!(strings.starts_with("window.DEVICE = \"小明的 <b>\\\"PC\\\" & 'x'\";\nwindow.STRINGS = {};"), "{strings}"); // 不译
        i18n::with(Language::English, || {
            assert!(text(pages.strings("PC")).starts_with("window.DEVICE = \"PC\";\nwindow.STRINGS = {\n"));
            assert!(text(pages.certificate("n", "PC").unwrap()).contains("lang=\"en\""));
            assert!(text(pages.index("PC", "t").unwrap()).contains("lang=\"en\" data-page=\""));
        });
        // 称呼与语言改变后，页面的版本随之改变
        assert_ne!(pages.mark("PC"), pages.mark("PC 2"));
        assert_ne!(pages.mark("PC"), i18n::with(Language::English, || pages.mark("PC")));
        assert!(text(pages.index("PC", "theme-1").unwrap()).contains(&format!("data-page=\"{}\" data-theme=\"theme-1\"", pages.mark("PC"))));
    }

    /// 页面中对本机的称呼由程序给出，不写明是什么电脑
    #[test]
    fn pages_name_no_computer() {
        let folder = crate::files::phone_pages(None);
        for name in ["certificate.html", "certificate.en.html", "app.js", "push.js", "en.json"] {
            let text = std::fs::read_to_string(folder.join(name)).unwrap();
            assert!(text.contains(if name.starts_with("certificate") { "@device@" } else { "{device}" }), "{name}");
            assert!(!text.lines().any(|line| !line.contains("//") && line.contains("Mac ")), "{name}");
        }
    }
}
