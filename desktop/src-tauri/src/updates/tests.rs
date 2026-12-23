use super::manifest::*;
use super::*;
use crate::settings::{defaults, usage_defaults};
use crate::sys::demo::Machine;
use base64::prelude::{Engine, BASE64_STANDARD};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

const NEW: &str = "99.0.0";
const KEY: &str = "linux-x86_64-appimage";

/// 测试用的密钥，与发布所用的无关
fn signer() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap()
}

fn digest(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn image() -> Vec<u8> {
    [b"\x7fELF\x02\x01\x01\x00AI\x02".as_slice(), &[1; 9000]].concat()
}

fn entry(key: &str, version: &str, url: &str, data: &[u8]) -> Value {
    let sha256 = digest(data);
    let proof = signer().sign(statement(key, version, &sha256, data.len() as u64).as_bytes());
    json!({ "url": url, "signature": "c2ln", "sha256": sha256, "size": data.len(), "proof": BASE64_STANDARD.encode(proof) })
}

fn feed(version: &str, key: &str, entry: Value) -> Value {
    json!({ "version": version, "notes": "x", "pub_date": "2026-12-24T00:00:00Z", "changes": { "zh-Hans": ["甲"], "en": ["A"], "fr": ["?"] }, "platforms": { key: entry } })
}

fn source() -> Source {
    Source { key: BASE64_STANDARD.encode(signer().public_key()), ..Source::released() }
}

fn decide(feed: &Value, kind: Option<Kind>) -> Result<Option<Offer>, Problem> {
    read(&serde_json::to_vec(feed).unwrap(), &source(), "0.2.0", "linux-x86_64", kind)
}

const URL: &str = "https://sakimizuki.accr.cc/web/files/app.AppImage";

#[test]
fn versions_are_numbers() {
    assert!(version("0.10.0") > version("0.9.9") && version("1.0.0") > version("0.99.99") && version("0.2.0") == Some([0, 2, 0]));
    for text in ["", "1", "1.2", "1.2.3.4", "v1.2.3", "1.2.3-beta", "1.2.x", "1..3", "01.2.3", "1.2.+3", "1.2.３", "1.2.9999999999"] {
        assert_eq!(version(text), None, "{text}");
    }
    assert!(version(VERSION).is_some());
}

/// 写入代码的公钥确是公钥
#[test]
fn the_keys_are_public_keys() {
    let released = Source::released();
    assert_eq!(BASE64_STANDARD.decode(&released.key).unwrap().len(), 32);
    let minisign = String::from_utf8(BASE64_STANDARD.decode(&released.minisign).unwrap()).unwrap();
    let key = BASE64_STANDARD.decode(minisign.lines().nth(1).unwrap()).unwrap();
    assert!(minisign.starts_with("untrusted comment: minisign public key") && key.len() == 42 && key.starts_with(b"Ed"));
    assert!(released.secure && released.trusts(&released.manifest.parse().unwrap()));
}

#[test]
fn newer_versions_are_offered() {
    let good = feed("0.2.1", KEY, entry(KEY, "0.2.1", URL, &image()));
    let offer = decide(&good, Some(Kind::AppImage)).unwrap().unwrap();
    assert_eq!((offer.version.as_str(), offer.key.as_str(), offer.size, offer.date), ("0.2.1", KEY, 9011, Some(1_798_070_400_000)));
    assert_eq!(offer.changes.keys().collect::<Vec<_>>(), ["en", "zh-Hans"]);
    assert_eq!((verify(&offer, Kind::AppImage, &image()), verify(&offer, Kind::Deb, &image())), (Ok(()), Err(Problem::Contents)));
    let mut damaged = image();
    damaged[500] = 0;
    assert_eq!((verify(&offer, Kind::AppImage, &damaged), verify(&offer, Kind::AppImage, &image()[..9000])), (Err(Problem::Package), Err(Problem::Package)));
    // 不高于现有的，以及没有本机安装包的，都只当作没有更新
    for version in ["0.2.0", "0.1.9", "0.0.300"] {
        assert_eq!(decide(&feed(version, KEY, entry(KEY, version, URL, &image())), Some(Kind::AppImage)), Ok(None), "{version}");
    }
    assert_eq!(decide(&good, Some(Kind::Deb)), Ok(None));
    assert_eq!(decide(&feed("0.2.1", "windows-x86_64-nsis", entry("windows-x86_64-nsis", "0.2.1", URL, &image())), Some(Kind::AppImage)), Ok(None));
}

/// 没有与安装方式相符的一项时采用通用的，但须是同一种安装包；得不出安装方式的只看有无新版本
#[test]
fn general_entries_are_a_fallback() {
    let general = feed("0.2.1", "linux-x86_64", entry("linux-x86_64", "0.2.1", URL, &image()));
    assert_eq!(decide(&general, Some(Kind::AppImage)).unwrap().unwrap().key, "linux-x86_64");
    assert_eq!(decide(&general, Some(Kind::Deb)), Ok(None));
    assert_eq!(decide(&general, None).unwrap().unwrap().version, "0.2.1");
    assert_eq!(decide(&feed("0.2.1", KEY, entry(KEY, "0.2.1", URL, &image())), None).unwrap().unwrap().key, KEY);
    let mut both = general;
    both["platforms"][KEY] = entry(KEY, "0.2.1", URL, &image());
    assert_eq!(decide(&both, Some(Kind::AppImage)).unwrap().unwrap().key, KEY);
}

#[test]
fn proofs_bind_everything_together() {
    let good = feed("0.2.1", KEY, entry(KEY, "0.2.1", URL, &image()));
    let changed = |edit: fn(&mut Value)| {
        let mut feed = good.clone();
        edit(&mut feed);
        decide(&feed, Some(Kind::AppImage))
    };
    // 旧的安装包冒充新版本
    assert_eq!(changed(|feed| feed["version"] = json!("0.3.0")), Err(Problem::Proof));
    assert_eq!(changed(|feed| feed["platforms"][KEY]["size"] = json!(9012)), Err(Problem::Proof));
    assert_eq!(changed(|feed| feed["platforms"][KEY]["sha256"] = json!("0".repeat(64))), Err(Problem::Proof));
    assert_eq!(changed(|feed| feed["platforms"][KEY]["proof"] = json!("?")), Err(Problem::Proof));
    // 另一平台的安装包，其 proof 所写的平台不同
    assert_eq!(changed(|feed| feed["platforms"][KEY] = entry("linux-x86_64-deb", "0.2.1", URL, &image())), Err(Problem::Proof));
    assert_eq!(read(&serde_json::to_vec(&good).unwrap(), &Source::released(), "0.2.0", "linux-x86_64", Some(Kind::AppImage)), Err(Problem::Proof), "以测试的密钥签出的，发布的版本不接受");
    // 更新内容不在其中
    assert!(changed(|feed| feed["changes"] = json!("?")).unwrap().unwrap().changes.is_empty());
}

#[test]
fn what_is_not_a_manifest_is_refused() {
    let good = feed("0.2.1", KEY, entry(KEY, "0.2.1", URL, &image()));
    let given = |data: &[u8]| read(data, &source(), "0.2.0", "linux-x86_64", Some(Kind::AppImage));
    let large = format!("{}{}", serde_json::to_string(&good).unwrap(), " ".repeat(MAXIMUM_MANIFEST as usize));
    for data in ["", "<!DOCTYPE html><title>404</title>", "[]", "{}", "null", r#"{"version":1,"platforms":{}}"#, r#"{"version":"0.2.1"}"#, r#"{"version":"latest","platforms":{}}"#, r#"{"version":"0.2.1","platforms":{"linux-x86_64-appimage":{}}}"#, &large] {
        assert_eq!(given(data.as_bytes()), Err(Problem::Feed), "{}", &data[..data.len().min(60)]);
    }
    // 其他平台的一项有误时不受影响
    let mut other = good.clone();
    other["platforms"]["windows-x86_64-nsis"] = json!(3);
    assert!(decide(&other, Some(Kind::AppImage)).unwrap().is_some());
    let huge = json!({ "url": URL, "signature": "", "sha256": "0".repeat(64), "size": MAXIMUM_PACKAGE + 1, "proof": BASE64_STANDARD.encode(signer().sign(statement(KEY, "0.2.1", &"0".repeat(64), MAXIMUM_PACKAGE + 1).as_bytes())) });
    assert_eq!(decide(&feed("0.2.1", KEY, huge), Some(Kind::AppImage)), Err(Problem::Package));
}

#[test]
fn only_one_server_is_trusted() {
    for url in ["http://sakimizuki.accr.cc/a.AppImage", "https://example.com/a.AppImage", "https://sakimizuki.accr.cc.example.com/a.AppImage", "https://x@sakimizuki.accr.cc/a.AppImage", "https://sakimizuki.accr.cc:8443/a.AppImage"] {
        assert_eq!(decide(&feed("0.2.1", KEY, entry(KEY, "0.2.1", url, &image())), Some(Kind::AppImage)), Err(Problem::Address), "{url}");
    }
}

/// 只监听本机的服务器：路径 → 应答的全文
struct Server {
    address: String,
    pages: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (pages, seen) = (Arc::new(Mutex::new(HashMap::<String, Vec<u8>>::new())), Arc::new(Mutex::new(vec![])));
        let (given, record) = (pages.clone(), seen.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let lines: Vec<String> = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|line| !line.is_empty()).collect();
                let path = lines.first().and_then(|line| line.split(' ').nth(1)).unwrap_or_default().to_string();
                record.lock().unwrap().push(path.clone());
                let answer = given.lock().unwrap().get(&path).cloned().unwrap_or_else(|| b"HTTP/1.1 302 Found\r\nLocation: /index.html\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
                let _ = stream.write_all(&answer);
            }
        });
        let server = Server { address, pages, seen };
        server.page("/index.html", b"<!DOCTYPE html>");
        server
    }

    fn page(&self, path: &str, body: &[u8]) {
        self.raw(path, [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes(), body].concat());
    }

    fn raw(&self, path: &str, answer: Vec<u8>) {
        self.pages.lock().unwrap().insert(path.into(), answer);
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.address)
    }

    fn source(&self) -> Source {
        Source { manifest: self.url("/desktop.json"), host: "127.0.0.1".into(), secure: false, ..source() }
    }

    /// 发布一个版本；data 为实际提供的内容，promised 为清单所写的
    fn publish(&self, version: &str, key: &str, name: &str, data: &[u8], promised: &[u8]) {
        self.page(name, data);
        self.page("/desktop.json", &serde_json::to_vec(&feed(version, key, entry(key, version, &self.url(name), promised))).unwrap());
    }

    fn seen(&self, path: &str) -> usize {
        self.seen.lock().unwrap().iter().filter(|seen| *seen == path).count()
    }
}

#[test]
fn downloads_are_limited() {
    let server = Server::start();
    let get = |path: &str, limit: u64| {
        let mut data = vec![];
        fetch::get(&server.source(), &server.url(path).parse().unwrap(), limit, Duration::from_secs(10), &mut data, |_| ()).map(|()| data)
    };
    server.page("/a", b"0123456789");
    assert_eq!((get("/a", 10), get("/a", 9)), (Ok(b"0123456789".to_vec()), Err(Problem::Package)));
    // 没有写明长度的，边收边限制
    server.raw("/b", [b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".as_slice(), &[b'x'; 200_000]].concat());
    assert_eq!((get("/b", 200_000).map(|data| data.len()), get("/b", 100_000)), (Ok(200_000), Err(Problem::Package)));
    server.raw("/c", b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
    assert_eq!(get("/c", 10), Err(Problem::Network));
    // 跳转之后仍在同一主机的可以，否则不接受
    server.raw("/d", b"HTTP/1.1 302 Found\r\nLocation: /a\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
    let away = server.address.replace("127.0.0.1", "localhost");
    server.raw("/e", format!("HTTP/1.1 302 Found\r\nLocation: {away}/a\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes());
    assert_eq!((get("/d", 10), get("/e", 10)), (Ok(b"0123456789".to_vec()), Err(Problem::Address)));
    assert_eq!(fetch::get(&Source::released(), &server.url("/a").parse().unwrap(), 10, Duration::from_secs(1), &mut vec![], |_| ()), Err(Problem::Address));
}

/// 完整的一套，只有安装程序除外：测试中没有 Tauri 应用，走到安装一步即以 `Place` 告终
struct Scene {
    server: Server,
    app: App,
    updates: Arc<Updates>,
    machine: Arc<Machine>,
    settings: Arc<Store>,
    paths: Paths,
}

const T0: Millis = 1_800_000_000_000;

impl Scene {
    fn new() -> Self {
        Self::with(Record::default())
    }

    fn with(record: Record) -> Self {
        let paths = Paths { data: std::env::temp_dir().join(format!("sessions-helper-updates-{}", uuid::Uuid::new_v4())), ..Paths::demo() };
        fs::create_dir(&paths.data).unwrap();
        if record != Record::default() {
            record.write(&paths.data).unwrap();
        }
        let (server, machine, settings) = (Server::start(), Machine::demo(), Arc::new(Store::memory(defaults(), usage_defaults())));
        let app = App::demo(machine.clone().system());
        app.shell.hide_panel();
        let mut updates = Self::open(&server, &machine, &settings, &paths);
        // 演示中有一个已暂停的进程，略去
        Arc::get_mut(&mut updates).unwrap().parts.as_mut().unwrap().around = |app| Surroundings { paused: 0, ..Surroundings::of(app) };
        Scene { server, app, updates, machine, settings, paths }
    }

    fn open(server: &Server, machine: &Arc<Machine>, settings: &Arc<Store>, paths: &Paths) -> Arc<Updates> {
        let alerts = Alerts::start(&machine.clone().system(), settings.clone());
        Updates::build(paths, server.source(), Pace::usual(), Some(Kind::Nsis), settings.clone(), alerts, T0)
    }

    fn notes(&self) -> Vec<crate::sys::Note> {
        self.machine.notes.lock().unwrap().clone()
    }

    fn mode(&self, mode: UpdateMode) {
        self.settings.update(|settings, _| settings.updates.mode = mode).unwrap();
    }

    fn state(&self) -> UpdateState {
        (**self.updates.state().borrow()).clone()
    }

    fn record(&self) -> Record {
        Record::read(&self.paths.data)
    }

    fn publish(&self, version: &str, data: &[u8], promised: &[u8]) {
        self.server.publish(version, &format!("{}-{}-nsis", std::env::consts::OS, std::env::consts::ARCH), "/setup.exe", data, promised);
    }

    async fn step(&self, minutes: i64) {
        self.updates.step(&self.app, T0 + minutes * MINUTE).await;
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.paths.data);
    }
}

const SETUP: &[u8] = b"MZ setup";

#[tokio::test]
async fn checks_follow_the_schedule() {
    let scene = Scene::new();
    scene.step(0).await;
    // 服务器上还没有清单，转到了网页：定时检查时不作声，半小时后再试
    assert_eq!((scene.server.seen("/desktop.json"), scene.state().problem, scene.state().last), (1, None, None));
    scene.step(29).await;
    assert_eq!(scene.server.seen("/desktop.json"), 1);
    scene.publish(VERSION, SETUP, SETUP);
    scene.step(30).await;
    assert_eq!((scene.server.seen("/desktop.json"), scene.state().last, scene.state().available), (2, Some(T0 + 30 * MINUTE), None));
    scene.step(30 + 359).await;
    assert_eq!(scene.server.seen("/desktop.json"), 2);
    // 休眠之后已逾期的随即补上
    scene.step(30 + 2000).await;
    assert_eq!(scene.server.seen("/desktop.json"), 3);
    scene.mode(UpdateMode::Off);
    scene.step(30 + 9000).await;
    assert_eq!(scene.server.seen("/desktop.json"), 3);
    // 手动检查不受此限，并说明原因
    scene.server.page("/desktop.json", b"<!DOCTYPE html>");
    scene.updates.check().await.unwrap();
    assert_eq!((scene.state().problem.as_deref(), scene.state().phase), (Some("更新信息无法识别"), UpdatePhase::Idle));
}

#[tokio::test]
async fn installing_waits_for_a_quiet_moment() {
    let scene = Scene::new();
    scene.publish(NEW, SETUP, SETUP);
    scene.app.shell.toggle_panel(&scene.app, None);
    scene.step(0).await;
    let state = scene.state();
    assert_eq!((state.available.map(|notes| notes.version), scene.server.seen("/setup.exe")), (Some(NEW.to_string()), 0), "面板开着");
    scene.app.shell.hide_panel();
    scene.step(1).await;
    assert_eq!((scene.server.seen("/setup.exe"), scene.record().failures(NEW), scene.state().problem.as_deref()), (1, 1, Some("系统不允许替换程序")));
    // 失败后依次等候一小时与十二小时，第三次之后改为提醒
    let now = (crate::demo::now() - T0) / MINUTE;
    for (minutes, failures) in [(30, 1), (61, 2), (61 + 600, 2), (61 + 730, 3), (61 + 9000, 3)] {
        // 失败的时刻取自时钟
        scene.updates.parts.as_ref().unwrap().core.lock().unwrap().record.failure.as_mut().unwrap().at = T0 + (now + if minutes > 61 { 61 } else { 0 }) * MINUTE;
        scene.step(now + minutes).await;
        assert_eq!(scene.record().failures(NEW), failures, "{minutes}");
    }
    let notes = scene.notes();
    assert_eq!((notes.len(), notes[0].title.as_str(), notes[0].body.as_str()), (1, "Sessions Helper 99.0.0 可用", "点按前往下载页。"));
    let token = notes[0].open.clone().unwrap();
    assert_eq!(crate::alerts::tokens::take(&token), Some(crate::alerts::Meaning::Link(PAGE.into())));
}

#[tokio::test]
async fn reminders_come_once() {
    let scene = Scene::new();
    scene.mode(UpdateMode::Notify);
    scene.publish(NEW, SETUP, SETUP);
    scene.settings.update(|settings, _| (settings.alerts.quiet_hours, settings.alerts.quiet_from, settings.alerts.quiet_to) = (true, 0, 1439)).unwrap();
    scene.step(0).await;
    assert!(scene.notes().is_empty() && scene.record().announced.is_none(), "免打扰时段内不提醒，留待以后");
    scene.settings.update(|settings, _| settings.alerts.quiet_hours = false).unwrap();
    for minutes in 1..4 {
        scene.step(minutes).await;
    }
    let notes = scene.notes();
    assert_eq!((notes.len(), notes[0].body.as_str(), scene.server.seen("/setup.exe")), (1, "可在“设置 › 通用”中更新。", 0));
}

/// 核对不符的不安装，也不留下
#[tokio::test]
async fn altered_packages_are_refused() {
    let scene = Scene::new();
    scene.publish(NEW, b"MZ other", SETUP);
    scene.step(0).await;
    assert_eq!((scene.state().problem.as_deref(), scene.record().failures(NEW), scene.record().pending), (Some("下载的文件与更新信息不符"), 1, None));
    scene.publish(NEW, b"#!/bin/sh", b"#!/bin/sh");
    scene.updates.check().await.unwrap();
    assert_eq!(scene.updates.install(&scene.app, false), Ok(0));
    until(|| scene.state().problem.as_deref() == Some("安装包的内容不正确")).await;
    assert_eq!(scene.record().failures(NEW), 2);
    assert_eq!(fs::read_dir(scene.paths.data.join("update")).unwrap().count(), 0);
}

async fn until(met: impl Fn() -> bool) {
    for _ in 0..500 {
        if met() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("没有等到");
}

/// 已暂停的进程会随退出恢复运行，因此须先确认
#[tokio::test]
async fn paused_processes_need_a_word() {
    let mut scene = Scene::new();
    Arc::get_mut(&mut scene.updates).unwrap().parts.as_mut().unwrap().around = Surroundings::of;
    scene.publish(NEW, SETUP, SETUP);
    let paused = Surroundings::of(&scene.app).paused;
    assert!(paused > 0);
    scene.step(0).await;
    assert_eq!(scene.server.seen("/setup.exe"), 0);
    assert_eq!((scene.updates.install(&scene.app, false), scene.state().phase), (Ok(paused), UpdatePhase::Idle));
    assert_eq!(scene.updates.install(&scene.app, true), Ok(0));
    until(|| scene.record().failures(NEW) == 1).await;
    assert_eq!(scene.server.seen("/setup.exe"), 1);
}

#[tokio::test]
async fn nothing_to_install() {
    let scene = Scene::new();
    assert_eq!(scene.updates.install(&scene.app, false).unwrap_err().code, ErrorCode::NotFound);
    scene.publish(NEW, SETUP, SETUP);
    scene.updates.check().await.unwrap();
    // 正在检查或安装
    let _busy = scene.updates.parts.as_ref().unwrap().turn.lock().await;
    assert_eq!(scene.updates.check().await.unwrap_err().code, ErrorCode::Busy);
}

/// 下次启动时得知是否成功：换上了的发一条通知，没有换上的记为失败
#[tokio::test]
async fn the_outcome_is_known_after_starting_again() {
    let changes = Changes::from([("zh-Hans".to_string(), vec!["甲".to_string()])]);
    let begun = |version: &str, problem| Record { pending: Some(Pending { version: version.into(), problem }), installed: Some(Installed { version: version.into(), changes: changes.clone() }), ..Record::default() };

    let scene = Scene::with(begun(VERSION, None));
    assert_eq!(scene.state().installed.unwrap().changes, changes);
    assert!(scene.record().pending.is_some(), "运行片刻之后才确认");
    scene.updates.settle();
    assert_eq!((scene.record().pending, scene.record().updated.as_deref()), (None, Some(VERSION)));
    scene.step(0).await;
    scene.step(1).await;
    let titles: Vec<String> = scene.notes().iter().map(|note| note.title.clone()).collect();
    assert_eq!((titles, scene.record().updated), (vec![format!("已更新到 {VERSION}")], None));

    for (given, reason) in [(None, "安装程序没有完成，仍为原来的版本"), (Some(Problem::Launch), "新版本未能启动，已恢复原来的版本")] {
        let scene = Scene::with(begun(NEW, given));
        assert_eq!((scene.record().pending, scene.record().failures(NEW), scene.state().problem.as_deref(), scene.state().installed), (None, 1, Some(reason), None));
        // 用户另行安装了更高的版本之后，先前的失败不再有意义
        let mut record = scene.record();
        record.failure.as_mut().unwrap().version = "0.0.1".into();
        record.write(&scene.paths.data).unwrap();
        let later = Scene::open(&scene.server, &scene.machine, &scene.settings, &scene.paths);
        assert_eq!((later.state().borrow().problem.clone(), scene.record().failure), (None, None));
    }
}

#[test]
fn unreadable_records_are_tolerated() {
    let folder = std::env::temp_dir().join(format!("sessions-helper-record-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(record::NAME), r#"{"last":5,"failure":{"version":"1.0.0","count":1,"at":1,"problem":"未来才有的"},"announced":"1.0.0"}"#).unwrap();
    let record = Record::read(&folder);
    assert_eq!((record.last, record.failure, record.announced.as_deref()), (Some(5), None, Some("1.0.0")));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn demonstrations_do_nothing() {
    let app = App::demo(Machine::demo().system());
    assert_eq!((app.updates.install(&app, true), app.updates.state().borrow().available.clone()), (Ok(0), None));
}
