//! `--demo --shot <文件夹> [--scenes <清单>]`：以演示数据依次打开各场景，由网页引擎自己截取，见 DESIGN.md 第 5.3 节。
//!
//! 虚构的内容在建立各部分时即按语言写好，因此每种语言各用一个进程（`--language`），由不带此项的进程依次启动并汇总结果。
//! 清单的写法见 `scripts/scenes.json`。

use super::cli::Options;
use super::{MAIN, PANEL};
use crate::context::App;
use crate::contract::*;
use crate::i18n;
use crate::settings::UiStore;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewWindow};

/// 随附的清单，没有指定时使用
const SCENES: &str = include_str!("../../../scripts/scenes.json");
/// 页面载入与停止变化的时限
const PATIENCE: Duration = Duration::from_secs(60);
/// 视为相同的两次画面之间，一个像素的各通道最多相差多少（满值 255），以及每多少个像素中最多有一个不同
const SLIGHT: u8 = 16;
const RARE: usize = 50;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Scene {
    /// 文件名，不含扩展名
    name: String,
    /// 主窗口的页；只写其中之一
    page: Option<MainPage>,
    /// 面板的页
    panel: Option<PanelPage>,
    #[serde(default = "chinese")]
    language: Language,
    /// 任意设置，写作“节.键”
    #[serde(default)]
    set: Map<String, Value>,
    #[serde(default)]
    ui: UiPatch,
    /// 主窗口的大小（CSS 像素）；面板由内容与设置决定
    size: Option<(u32, u32)>,
    /// 画面的倍数，供说明中的配图使用；只在 Windows 上有效，其他系统一律为 1
    #[serde(default = "single")]
    scale: u32,
}

fn chinese() -> Language {
    Language::Chinese
}

fn single() -> u32 {
    1
}

fn read(path: Option<&Path>) -> Result<Vec<Scene>, String> {
    let text = path.map_or_else(|| Ok(SCENES.into()), std::fs::read_to_string).map_err(|error| error.to_string())?;
    let scenes: Vec<Scene> = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let mut names = BTreeSet::new();
    for scene in &scenes {
        let plain = !scene.name.is_empty() && scene.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !plain || !names.insert(&scene.name) || scene.page.is_some() == scene.panel.is_some() {
            return Err(format!("{}: 名称重复或不合规则，或没有写明恰好一页", scene.name)); // 不译
        }
    }
    Ok(scenes)
}

/// 每种语言各启动一个进程，全部成功时为零
pub fn each_language(folder: &Path, scenes: Option<&Path>) -> i32 {
    let started = || -> Result<i32, String> {
        let languages: BTreeSet<Language> = read(scenes)?.into_iter().map(|scene| scene.language).collect();
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        let program = std::env::current_exe().map_err(|error| error.to_string())?;
        let mut failed = 0;
        for language in languages {
            let mut command = std::process::Command::new(&program);
            command.arg("--shot").arg(folder).args(["--language", i18n::tag(language)]);
            if let Some(scenes) = scenes {
                command.arg("--scenes").arg(scenes);
            }
            let status = command.status().map_err(|error| error.to_string())?;
            failed |= i32::from(!status.success());
        }
        Ok(failed)
    };
    started().unwrap_or_else(|error| {
        eprintln!("{error}");
        1
    })
}

/// 截图所用的应用：内容为所选的语言，不随系统的明暗改变
pub fn app(system: crate::sys::System, language: Option<Language>) -> App {
    let language = language.unwrap_or(Language::Chinese);
    let app = i18n::with(language, || App::demo(system));
    let choice = if language == Language::English { LanguageChoice::English } else { LanguageChoice::Chinese };
    // 此后由命令取得的内容也用这种语言
    let _ = app.settings.update(|settings, _| (settings.appearance.language, settings.appearance.mode) = (choice, AppearanceMode::Light));
    app
}

/// 依次截取，完成后退出；任何一个场景失败时退出码不为零
pub fn start(app: &App, handle: AppHandle, options: &Options) {
    let Some(folder) = options.shot.clone() else { return };
    let (app, scenes, language) = (app.clone(), read(options.scenes.as_deref()), options.language.unwrap_or(Language::Chinese));
    tauri::async_runtime::spawn(async move {
        let failed = match scenes {
            Ok(scenes) => run(&app, &handle, &folder, scenes.into_iter().filter(|scene| scene.language == language)).await,
            Err(error) => {
                eprintln!("{error}");
                1
            }
        };
        handle.exit(i32::from(failed > 0));
    });
}

async fn run(app: &App, handle: &AppHandle, folder: &Path, scenes: impl Iterator<Item = Scene>) -> usize {
    let plain = (*app.settings.get()).clone();
    let mut failed = 0;
    for scene in scenes {
        let began = Instant::now();
        let result = one(app, handle, folder, &scene, &plain).await;
        match &result {
            Ok(path) => eprintln!("{}（{:.1} 秒）", path.display(), began.elapsed().as_secs_f64()), // 不译
            Err(error) => {
                failed += 1;
                eprintln!("{}: {error}", scene.name);
            }
        }
    }
    failed
}

async fn one(app: &App, handle: &AppHandle, folder: &Path, scene: &Scene, plain: &SettingsState) -> Result<PathBuf, String> {
    let label = if scene.page.is_some() { MAIN } else { PANEL };
    // 每个场景都从头载入页面，互不影响
    for (_, window) in handle.webview_windows() {
        window.destroy().map_err(|error| error.to_string())?;
    }
    until(|| handle.webview_windows().is_empty()).await?;
    let settings = apply(plain, &scene.set)?;
    app.settings.update(|app, usage| (*app, *usage) = settings).map_err(|error| error.message)?;
    // 两者都由设置得出，页面取初值之前须已更新
    app.themes.refresh();
    app.icons.refresh();
    for patch in [untouched(), scene.ui.clone()] {
        app.ui.set(patch).map_err(|error| error.message)?;
    }

    // 截图不是测量流畅度的场合；没有显卡的机器上测得过慢，便拍不到玻璃
    let glass = if app.settings.get().app.appearance.glass { "full" } else { "off" };
    *app.shell.shot.lock().unwrap() = Some(format!("glass={glass}"));
    match (scene.page, scene.panel) {
        (Some(page), _) => app.shell.open_main(app, Some(page), None),
        (_, page) => {
            app.shell.panel.change(|state| (state.visible, state.page) = (false, None));
            app.shell.flow.lock().unwrap().height = 0;
            app.shell.open_panel(app, None, page);
        }
    }
    until(|| app.shell.ready.borrow().iter().any(|name| name == label)).await?;
    let window = handle.get_webview_window(label).ok_or("窗口已关闭")?; // 不译
    if let Some((width, height)) = scene.size.filter(|_| label == MAIN) {
        // 场景可以比屏幕还大
        let _ = window.set_min_size(None::<tauri::LogicalSize<u32>>);
        window.set_size(tauri::LogicalSize::new(width, height)).map_err(|error| error.to_string())?;
    }

    // 等到相邻两次的结果相同：数据、字体与动画都已就位
    let (began, mut last) = (Instant::now(), None::<Vec<u8>>);
    loop {
        // 没有显卡的机器上，玻璃首次绘制须先准备着色器，其间的画面也是静止的
        let first = if cfg!(target_os = "linux") { 1800 } else { 400 };
        tokio::time::sleep(Duration::from_millis(if last.is_none() { first } else { 150 })).await;
        let image = capture(&window, scene.scale).await?;
        if last.as_ref().is_some_and(|last| same(last, &image)) {
            let path = folder.join(format!("{}.{EXTENSION}", scene.name));
            std::fs::write(&path, image).map_err(|error| error.to_string())?;
            return Ok(path);
        }
        if began.elapsed() > PATIENCE {
            return Err("画面一直在变化".into()); // 不译
        }
        last = Some(image);
    }
}

/// 两次的画面是否相同。没有显卡的机器上，每次重绘时文字的边缘会有肉眼看不出的差别，来回变化而永不停止，因此容许少数像素略有不同；
/// 数据、版面与动画的变化或者差别明显，或者涉及大片的像素，都不在此列
fn same(before: &[u8], after: &[u8]) -> bool {
    if before == after {
        return true;
    }
    let (Ok(before), Ok(after)) = (image::load_from_memory(before), image::load_from_memory(after)) else { return false };
    let (before, after) = (before.into_rgb8(), after.into_rgb8());
    if before.dimensions() != after.dimensions() {
        return false;
    }
    let mut different = 0;
    for (a, b) in before.pixels().zip(after.pixels()) {
        let gap = a.0.iter().zip(b.0).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
        if gap > SLIGHT {
            return false;
        }
        different += usize::from(gap > 0);
    }
    different * RARE <= before.pixels().len()
}

/// 界面的各项选择回到默认，前面的场景所选的不会留下
fn untouched() -> UiPatch {
    serde_json::from_value(serde_json::json!(UiStore::memory().get())).unwrap_or_default()
}

async fn until(done: impl Fn() -> bool) -> Result<(), String> {
    let began = Instant::now();
    while !done() {
        if began.elapsed() > PATIENCE {
            return Err("页面没有就绪".into()); // 不译
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

/// 写入各项设置。清单中有误的即报错，以免拍下与名称不符的画面
fn apply(plain: &SettingsState, set: &Map<String, Value>) -> Result<(AppSettings, UsageSettings), String> {
    let whole = |app: &AppSettings, usage: &UsageSettings| serde_json::json!({ "app": app, "usage": usage });
    let pointer = |path: &str| format!("/{}{}", if path.starts_with("usage.") { "" } else { "app/" }, path.replace('.', "/"));
    let mut all = whole(&plain.app, &plain.usage);
    for (path, value) in set {
        let at = pointer(path);
        let (parent, key) = at.rsplit_once('/').unwrap_or_default();
        let parent = all.pointer_mut(parent).and_then(Value::as_object_mut).ok_or_else(|| format!("没有此项设置：{path}"))?; // 不译
        parent.insert(key.into(), value.clone());
    }
    let read = |error: serde_json::Error| error.to_string();
    let result = (serde_json::from_value(all["app"].take()).map_err(read)?, serde_json::from_value(all["usage"].take()).map_err(read)?);
    // 不认识的键在读入时略去，写出后便不再有
    let written = whole(&result.0, &result.1);
    match set.iter().find(|(path, value)| written.pointer(&pointer(path)) != Some(value)) {
        Some((path, _)) => Err(format!("没有此项设置：{path}")), // 不译
        None => Ok(result),
    }
}

// ───────────── 截取：由网页引擎给出，与窗口是否被遮挡无关 ─────────────

#[cfg(any(windows, target_os = "linux"))]
const EXTENSION: &str = "png";
/// 在 macOS 上只供开发，不截图，写出页面的文字以供核对
#[cfg(not(any(windows, target_os = "linux")))]
const EXTENSION: &str = "txt";

type Image = Result<Vec<u8>, String>;

async fn capture(window: &WebviewWindow, scale: u32) -> Image {
    #[cfg(windows)]
    if scale > 1 {
        return enlarged(window, scale).await;
    }
    #[cfg(not(windows))]
    let _ = scale;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    request(window, sender).map_err(|error| error.to_string())?;
    match tokio::time::timeout(Duration::from_secs(20), receiver).await {
        Ok(Ok(image)) => image,
        _ => Err("网页引擎没有给出画面".into()), // 不译
    }
}

#[cfg(windows)]
fn request(window: &WebviewWindow, sender: tokio::sync::oneshot::Sender<Image>) -> tauri::Result<()> {
    use ::windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
    use ::windows::Win32::UI::Shell::SHCreateMemStream;
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;

    fn contents(stream: &IStream) -> ::windows::core::Result<Vec<u8>> {
        let (mut data, mut part) = (vec![], vec![0u8; 1 << 16]);
        // SAFETY：缓冲区在调用期间有效，长度如实给出
        unsafe {
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            loop {
                let mut count = 0u32;
                stream.Read(part.as_mut_ptr().cast(), part.len() as u32, Some(&mut count)).ok()?;
                if count == 0 {
                    return Ok(data);
                }
                data.extend_from_slice(&part[..count as usize]);
            }
        }
    }

    window.with_webview(move |webview| {
        // 完成时与未能开始时都要用到
        let sender = std::rc::Rc::new(std::cell::Cell::new(Some(sender)));
        let answer = {
            let sender = sender.clone();
            move |image: Image| drop(sender.take().map(|sender| sender.send(image)))
        };
        let done = answer.clone();
        // SAFETY：with_webview 在主线程执行，各对象在此期间有效；完成的回调同样在主线程
        let begun = unsafe {
            (|| -> ::windows::core::Result<()> {
                let stream = SHCreateMemStream(None).ok_or_else(::windows::core::Error::from_thread)?;
                let target = stream.clone();
                let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                    done(result.and_then(|()| contents(&target)).map_err(|error| error.to_string()));
                    Ok(())
                }));
                webview.controller().CoreWebView2()?.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler)
            })()
        };
        if let Err(error) = begun {
            answer(Err(error.to_string()));
        }
    })
}

/// 以更高的像素密度重新绘制后截取，窗口的大小不变。CapturePreview 只给出屏幕上的像素，因此改用网页引擎的开发者协议
#[cfg(windows)]
async fn enlarged(window: &WebviewWindow, scale: u32) -> Image {
    use base64::Engine;
    let ratio = window.scale_factor().map_err(|error| error.to_string())?;
    let size = window.inner_size().map_err(|error| error.to_string())?.to_logical::<f64>(ratio);
    // 宽与高写作 0，即仍随窗口而定
    let density = serde_json::json!({ "width": 0, "height": 0, "deviceScaleFactor": scale, "mobile": false });
    protocol(window, "Emulation.setDeviceMetricsOverride", density).await?;
    let whole = serde_json::json!({ "x": 0, "y": 0, "width": size.width, "height": size.height, "scale": 1 });
    let answer = protocol(window, "Page.captureScreenshot", serde_json::json!({ "format": "png", "clip": whole })).await?;
    let image = answer["data"].as_str().ok_or("网页引擎没有给出画面")?; // 不译
    base64::engine::general_purpose::STANDARD.decode(image).map_err(|error| error.to_string())
}

#[cfg(windows)]
async fn protocol(window: &WebviewWindow, method: &'static str, options: Value) -> Result<Value, String> {
    use ::windows::core::HSTRING;
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;

    let (sender, receiver) = tokio::sync::oneshot::channel();
    let asked = window.with_webview(move |webview| {
        // 未能开始时不会回调，sender 随之销毁，等待的一方即得知
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, answer| {
            let _ = sender.send(result.map(|()| answer).map_err(|error| error.to_string()));
            Ok(())
        }));
        // SAFETY：with_webview 在主线程执行，各对象在此期间有效；完成的回调同样在主线程
        let begun = unsafe { webview.controller().CoreWebView2().and_then(|view| view.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(options.to_string()), &handler)) };
        if let Err(error) = begun {
            eprintln!("{method}: {error}");
        }
    });
    asked.map_err(|error| error.to_string())?;
    match tokio::time::timeout(Duration::from_secs(20), receiver).await {
        Ok(Ok(answer)) => serde_json::from_str(&answer?).map_err(|error| error.to_string()),
        _ => Err(format!("{method}: 网页引擎没有回答")), // 不译
    }
}

#[cfg(target_os = "linux")]
fn request(window: &WebviewWindow, sender: tokio::sync::oneshot::Sender<Image>) -> tauri::Result<()> {
    use gtk::cairo::{Format, ImageSurface, Surface};
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};

    /// 画面为预乘透明度的 BGRA；网页有底色，因此总是不透明的
    fn encode(surface: Surface) -> Image {
        let mut surface = ImageSurface::try_from(surface).map_err(|_| "画面的格式不符")?; // 不译
        if !matches!(surface.format(), Format::ARgb32 | Format::Rgb24) {
            return Err("画面的格式不符".into()); // 不译
        }
        let (width, height, stride) = (surface.width() as usize, surface.height() as usize, surface.stride() as usize);
        let data = surface.data().map_err(|error| error.to_string())?;
        let mut pixels = Vec::with_capacity(width * height * 3);
        for row in data.chunks(stride).take(height) {
            pixels.extend(row[..width * 4].chunks_exact(4).flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]));
        }
        let image = image::RgbImage::from_raw(width as u32, height as u32, pixels).ok_or("画面的大小不符")?; // 不译
        let mut output = std::io::Cursor::new(vec![]);
        image.write_to(&mut output, image::ImageFormat::Png).map_err(|error| error.to_string())?;
        Ok(output.into_inner())
    }

    window.with_webview(move |webview| {
        webview.inner().snapshot(SnapshotRegion::Visible, SnapshotOptions::NONE, None::<&gtk::gio::Cancellable>, move |result| {
            let _ = sender.send(result.map_err(|error| error.to_string()).and_then(encode));
        });
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
fn request(window: &WebviewWindow, sender: tokio::sync::oneshot::Sender<Image>) -> tauri::Result<()> {
    let sender = std::sync::Mutex::new(Some(sender));
    let script = "JSON.stringify({ size: [innerWidth, innerHeight], address: location.href, language: document.documentElement.lang, data: { ...document.documentElement.dataset }, text: document.body.innerText }, null, 1)";
    window.eval_with_callback(script, move |text| {
        if let Some(sender) = sender.lock().unwrap().take() {
            let _ = sender.send(Ok(serde_json::from_str::<String>(&text).unwrap_or(text).into_bytes()));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 清单可读，各项设置都存在，两种窗口的每一页都有
    #[test]
    fn the_list_is_complete() {
        let scenes = read(None).unwrap();
        let plain = crate::demo::settings();
        for scene in &scenes {
            let (app, usage) = apply(&plain, &scene.set).unwrap_or_else(|error| panic!("{}: {error}", scene.name));
            let mut limited = app.clone();
            crate::settings::clamp(&mut limited);
            assert!(limited == app && usage.today_items.len() <= 2, "{}: 超出范围的设置", scene.name);
        }
        let standard = |scene: &&Scene| scene.language == Language::Chinese && !scene.set.contains_key("appearance.mode");
        assert_eq!(scenes.iter().filter(standard).filter_map(|scene| scene.page).collect::<BTreeSet<_>>().len(), 12);
        assert_eq!(scenes.iter().filter(standard).filter_map(|scene| scene.panel).collect::<BTreeSet<_>>().len(), 3);
        assert!(scenes.iter().any(|scene| scene.language == Language::English));
    }

    /// 文字边缘的细微差别视为相同；明显的变化、大片的渐变、大小的改变都不是
    #[test]
    fn only_slight_differences_are_ignored() {
        let picture = |width: u32, change: &dyn Fn(u32, u32) -> u8| {
            let image = image::RgbImage::from_fn(width, 100, |x, y| image::Rgb([200 - change(x, y), 200, 200]));
            let mut file = std::io::Cursor::new(vec![]);
            image.write_to(&mut file, image::ImageFormat::Png).unwrap();
            file.into_inner()
        };
        let still = picture(100, &|_, _| 0);
        assert!(same(&still, &still));
        // 一万个像素中至多两百个
        assert!(same(&still, &picture(100, &|_, y| if y < 2 { SLIGHT } else { 0 })));
        assert!(!same(&still, &picture(100, &|x, y| if y < 2 || (x, y) == (0, 2) { SLIGHT } else { 0 })));
        assert!(!same(&still, &picture(100, &|x, y| if (x, y) == (5, 5) { SLIGHT + 1 } else { 0 })));
        // 渐显的最后几帧：每个像素只差一点，但涉及整个画面
        assert!(!same(&still, &picture(100, &|_, _| 1)));
        assert!(!same(&still, &picture(101, &|_, _| 0)));
        // 不是图片的（macOS 上为文字）须逐字节相同
        assert!(same(b"text", b"text") && !same(b"text", b"texts"));
    }

    #[test]
    fn choices_do_not_carry_over() {
        let (store, plain) = (UiStore::memory(), UiStore::memory().get());
        for scene in read(None).unwrap() {
            store.set(scene.ui).unwrap();
        }
        assert_ne!(store.get(), plain);
        store.set(untouched()).unwrap();
        assert_eq!(store.get(), plain);
    }

    #[test]
    fn mistakes_in_the_list_are_reported() {
        let plain = crate::demo::settings();
        let set = |path: &str, value: Value| [(path.to_string(), value)].into_iter().collect::<Map<_, _>>();
        assert!(apply(&plain, &set("panel.unknown", 1.into())).unwrap_err().contains("panel.unknown"));
        assert!(apply(&plain, &set("panel.width", "宽".into())).is_err());
        assert_eq!(apply(&plain, &set("usage.trendChart", "area".into())).unwrap().1.trend_chart, TrendChart::Area);
        let folder = std::env::temp_dir().join(format!("sessions-helper-scenes-{}.json", uuid::Uuid::new_v4()));
        for text in [r#"[{"name":"a/b","page":"usage"}]"#, r#"[{"name":"a"}]"#, r#"[{"name":"a","page":"usage","panel":"usage"}]"#, r#"[{"name":"a","page":"usage"},{"name":"a","page":"usage"}]"#, r#"[{"name":"a","page":"usage","other":1}]"#] {
            std::fs::write(&folder, text).unwrap();
            assert!(read(Some(&folder)).is_err(), "{text}");
        }
        std::fs::remove_file(folder).unwrap();
    }
}
