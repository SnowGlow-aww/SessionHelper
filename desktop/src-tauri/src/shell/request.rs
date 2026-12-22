//! 命令行与正在运行的应用之间的往来：`--add-phone` 与 `--quit`。
//!
//! 请求与应答都是数据文件夹中的小文件，仅本用户可读，取走即删。不经由窗口系统与 D-Bus，因此远程登录时同样可用。

use crate::context::App;
use crate::contract::{Millis, QrCode, ServiceStatus};
use crate::{files, i18n, t};
use base64::prelude::{Engine, BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const REQUEST: &str = "request.json";
/// 超过此时的请求不再理会：发出者已不在等待
const FRESH: Millis = 30_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Kind {
    /// 开启手机访问并准备添加手机，minutes 为二维码的有效期
    AddPhone { minutes: u32 },
    Quit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Request {
    id: uuid::Uuid,
    at: Millis,
    #[serde(flatten)]
    kind: Kind,
}

/// 添加手机所需的内容。problem 为未能开启的原因，已译
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answer {
    pub problem: Option<String>,
    pub address: String,
    pub expires: Millis,
    pub pairing: Option<QrCode>,
    /// 下载证书的网页；没有能开启时为 `None`，此时只能使用随附的证书文件
    pub download: Option<QrCode>,
    /// 证书在手机上显示的名称、SHA-256 指纹与内容（DER，以 base64 书写）
    pub name: String,
    pub fingerprint: String,
    pub certificate: String,
}

fn answer_path(data: &Path, id: uuid::Uuid) -> PathBuf {
    data.join(format!("answer-{id}.json"))
}

/// 应用一侧：每一秒半查看一次有无请求，只核对文件是否存在
pub fn listen(app: &App) {
    // 上次没有取走的，其中有配对用的口令
    for entry in fs::read_dir(&app.paths.data).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_str().is_some_and(|name| name.starts_with("answer-") && name.ends_with(".json"))) {
        let _ = fs::remove_file(entry.path());
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let Some(request) = take(&app.paths.data, crate::demo::now()) else { continue };
            match request.kind {
                Kind::Quit => return app.shell.quit(&app),
                Kind::AddPhone { minutes } => {
                    let answer = add_phone(&app, minutes.clamp(1, 1440)).await;
                    let path = answer_path(&app.paths.data, request.id);
                    if let Err(error) = files::replace(&path, serde_json::to_string(&answer).unwrap_or_default().as_bytes()) {
                        log::warn!("{}: {error}", path.display());
                    }
                    tauri::async_runtime::spawn(async move {
                        // 无人取走时也不久留
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        let _ = fs::remove_file(path);
                    });
                }
            }
        }
    });
}

/// 取出请求。不论能否识别，一律删除
fn take(data: &Path, now: Millis) -> Option<Request> {
    let path = data.join(REQUEST);
    if !path.exists() {
        return None;
    }
    let found = fs::read(&path).ok().and_then(|text| serde_json::from_slice::<Request>(&text).ok());
    let _ = fs::remove_file(path);
    found.filter(|request| (now - request.at).abs() < FRESH)
}

async fn add_phone(app: &App, minutes: u32) -> Answer {
    // 命令行显示的文字用应用的语言
    let problem = |text: String| Answer { problem: Some(text), ..Answer::default() };
    if !app.settings.get().app.phone.enabled {
        let _ = app.settings.update(|settings, _| settings.phone.enabled = true);
    }
    let settled = |status: ServiceStatus| matches!(status, ServiceStatus::Running | ServiceStatus::Failed);
    let state = app.phone.state();
    for _ in 0..80 {
        if settled(state.borrow().status) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let started = state.borrow().clone();
    if started.status != ServiceStatus::Running {
        return problem(started.problem.clone().unwrap_or_else(|| t!("未能启动")));
    }
    if let Err(error) = app.phone.pair(minutes, true).and_then(|()| app.phone.offer(true)) {
        return problem(error.message);
    }
    for _ in 0..30 {
        if state.borrow().pairing.is_some() && settled(state.borrow().offering.status) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let now = state.borrow().clone();
    let Some(pairing) = now.pairing.clone() else { return problem(t!("未能启动")) };
    let certificate = now.certificate.clone();
    Answer {
        problem: None,
        address: now.address.clone(),
        expires: pairing.expires,
        pairing: Some(pairing.code),
        download: now.offering.code.clone().filter(|_| now.offering.status == ServiceStatus::Running),
        name: certificate.as_ref().map(|item| item.name.clone()).unwrap_or_default(),
        fingerprint: certificate.map(|item| item.fingerprint).unwrap_or_default(),
        certificate: app.phone.certificate().map(|data| BASE64_STANDARD.encode(data)).unwrap_or_default(),
    }
}

/// 命令行一侧：发出请求
pub fn send(data: &Path, kind: Kind) -> std::io::Result<uuid::Uuid> {
    let request = Request { id: uuid::Uuid::new_v4(), at: crate::demo::now(), kind };
    files::replace(&data.join(REQUEST), serde_json::to_string(&request)?.as_bytes())?;
    Ok(request.id)
}

/// 等待应答；到达时限仍没有的为 `None`，并收回请求
pub fn wait(data: &Path, id: uuid::Uuid, limit: Duration) -> Option<Answer> {
    let (began, path) = (Instant::now(), answer_path(data, id));
    while began.elapsed() < limit {
        if let Ok(text) = fs::read(&path) {
            let _ = fs::remove_file(&path);
            return serde_json::from_slice(&text).ok();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = fs::remove_file(data.join(REQUEST));
    None
}

/// 二维码的 PNG，每格 12 像素
pub fn png(code: &QrCode) -> Option<Vec<u8>> {
    let edge = code.size.checked_mul(12).filter(|edge| (1..=8192).contains(edge))?;
    let tree = resvg::usvg::Tree::from_str(&svg(code, edge), &Default::default(), &Default::default()).ok()?;
    let mut image = tiny_skia::Pixmap::new(edge, edge)?;
    resvg::render(&tree, tiny_skia::Transform::identity(), &mut image.as_mut());
    image.encode_png().ok()
}

fn svg(code: &QrCode, edge: u32) -> String {
    let size = code.size;
    format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" width="{edge}" height="{edge}" shape-rendering="crispEdges"><rect width="{size}" height="{size}" fill="#fff"/><path d="{}" fill="#000"/></svg>"##, escape(&code.path))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 添加手机的说明：两个二维码与步骤，可在浏览器中打开、打印，或发到别处查看。不引用其他文件，始终为浅色。
pub fn card(answer: &Answer) -> String {
    use crate::usage::format;
    let step = |number: u32, title: String, code: &Option<QrCode>, lines: &[String]| {
        let code = code.as_ref().map(|code| svg(code, 240)).unwrap_or_default();
        let lines: String = lines.iter().map(|line| format!("<li>{}</li>", escape(line))).collect();
        format!("<section><h2>{number}　{}</h2>{code}<ol>{lines}</ol></section>", escape(&title))
    };
    let trust = step(1, t!("信任证书"), &answer.download, &[
        t!("用相机扫码，下载证书（已收到证书文件的，直接打开即可）。"),
        t!("设置 › 通用 › VPN 与设备管理：打开描述文件，在“更多详细信息”中核对指纹，与下方一致再安装。"),
        t!("设置 › 通用 › 关于本机 › 证书信任设置：打开“{0}”。", answer.name),
    ]);
    let register = step(2, t!("登记通行密钥"), &answer.pairing, &[t!("完成第一步后，用相机扫码。"), t!("点“创建通行密钥”，用面容或指纹确认。"), t!("以后打开 {0} 登录即可。", answer.address)]);
    let (title, language) = (escape(&t!("添加手机")), i18n::tag(i18n::current()));
    let note = escape(&t!("手机须与此电脑连接同一局域网。{0} 前有效，第二个二维码只能使用一次。", format::moment(answer.expires, crate::demo::now())));
    let (heading, fingerprint) = (escape(&t!("证书的 SHA-256 指纹")), escape(&answer.fingerprint));
    format!(r#"<!doctype html>
<html lang="{language}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="color-scheme" content="light"><title>Sessions Helper</title><style>
body {{ margin: 0; padding: 28px; background: #edf0f4; color: #14181f; font: 15px/1.6 "Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI", system-ui, "Noto Sans CJK SC", sans-serif }}
main {{ max-width: 760px; margin: auto }} h1 {{ margin: 0 0 4px; font-size: 26px }} h2 {{ margin: 0 0 14px; font-size: 18px }} p {{ margin: 0; color: #59626e }}
div {{ display: flex; flex-wrap: wrap; gap: 18px; margin: 20px 0 }} section {{ flex: 1 1 300px; padding: 18px; background: #fff; border-radius: 20px }} svg {{ display: block; margin: auto }} ol {{ margin: 14px 0 0; padding-left: 22px }}
code {{ font: 13px/1.6 Consolas, "DejaVu Sans Mono", monospace; overflow-wrap: anywhere }}
</style></head><body><main><h1>{title}</h1><p>{note}</p><div>{trust}{register}</div><p>{heading}</p><code>{fingerprint}</code></main></body></html>
"#)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::demo::Machine;

    fn folder() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("sessions-helper-request-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn requests_are_taken_once() {
        let folder = folder();
        let now = crate::demo::now();
        assert_eq!(take(&folder, now), None);
        let id = send(&folder, Kind::AddPhone { minutes: 30 }).unwrap();
        let found = take(&folder, now).unwrap();
        assert_eq!((found.id, found.kind), (id, Kind::AddPhone { minutes: 30 }));
        assert_eq!(take(&folder, now), None, "取走即删");
        send(&folder, Kind::Quit).unwrap();
        assert_eq!(take(&folder, now + 60_000), None, "过时的不理会");
        fs::write(folder.join(REQUEST), r#"{"id":"../x","at":0,"kind":"quit"}"#).unwrap();
        assert!(take(&folder, 0).is_none() && !folder.join(REQUEST).exists());
        assert!(wait(&folder, id, Duration::from_millis(120)).is_none());
        fs::write(answer_path(&folder, id), r#"{"address":"https://x"}"#).unwrap();
        assert_eq!(wait(&folder, id, Duration::from_secs(1)).unwrap().address, "https://x");
        assert!(fs::read_dir(&folder).unwrap().next().is_none(), "应答取走即删");
        fs::remove_dir_all(folder).unwrap();
    }

    /// 演示的手机服务总在运行，因此可以走完全部步骤
    #[tokio::test]
    async fn a_phone_can_be_added() {
        let app = App::demo(Machine::demo().system());
        let _ = app.settings.update(|settings, _| settings.phone.enabled = false);
        let answer = add_phone(&app, 10).await;
        assert!(answer.problem.is_none() && app.settings.get().app.phone.enabled, "{:?}", answer.problem);
        let (pairing, download) = (answer.pairing.clone().unwrap(), answer.download.clone().unwrap());
        assert!(!answer.fingerprint.is_empty() && answer.expires > 0);
        for code in [&pairing, &download] {
            let image = image::load_from_memory(&png(code).unwrap()).unwrap().to_luma8();
            assert_eq!(image.width(), code.size * 12);
            // 四周留白，左上角的定位图案由此开始
            assert_eq!(image.get_pixel(1, 1).0, [255]);
            assert!(image.pixels().any(|pixel| pixel.0 == [0]));
        }
        let page = card(&Answer { name: "<b>\"本机\"</b>".into(), ..answer });
        assert!(page.contains("&lt;b&gt;&quot;本机&quot;&lt;/b&gt;") && !page.contains("<b>") && page.matches("<svg").count() == 2);
    }
}
