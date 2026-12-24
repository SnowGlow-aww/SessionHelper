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
use std::sync::atomic::AtomicI64;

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

type Hook = Box<dyn FnMut(&str) + Send>;

/// 只监听本机的服务器：路径 → 应答的全文
struct Server {
    address: String,
    pages: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    seen: Arc<Mutex<Vec<String>>>,
    /// 没有收完即断开的
    refused: Arc<Mutex<Vec<String>>>,
    /// 应答之前执行
    hook: Arc<Mutex<Option<Hook>>>,
    /// 缓慢发出的：先发出多少字节，此后每 0.1 秒多少
    slow: Arc<Mutex<HashMap<String, (usize, usize)>>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = Server { address, pages: Arc::default(), seen: Arc::default(), refused: Arc::default(), hook: Arc::default(), slow: Arc::default() };
        let (pages, seen, refused, hook, slow) = (server.pages.clone(), server.seen.clone(), server.refused.clone(), server.hook.clone(), server.slow.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let lines: Vec<String> = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|line| !line.is_empty()).collect();
                let path = lines.first().and_then(|line| line.split(' ').nth(1)).unwrap_or_default().to_string();
                seen.lock().unwrap().push(path.clone());
                if let Some(hook) = hook.lock().unwrap().as_mut() {
                    hook(&path);
                }
                let answer = pages.lock().unwrap().get(&path).cloned().unwrap_or_else(|| b"HTTP/1.1 302 Found\r\nLocation: /index.html\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
                if let Some((start, step)) = slow.lock().unwrap().get(&path).copied() {
                    let sent = stream.write_all(&answer[..start]).is_ok();
                    let _ = sent && answer[start..].chunks(step).all(|part| {
                        std::thread::sleep(Duration::from_millis(100));
                        stream.write_all(part).is_ok()
                    });
                    continue;
                }
                // 分段写入：Windows 会一次收下整段内容，因而无从得知对方已经断开
                if answer.chunks(64 << 10).any(|part| stream.write_all(part).is_err()) {
                    refused.lock().unwrap().push(path);
                }
            }
        });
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
        fetch::get(&server.source(), &server.url(path).parse().unwrap(), limit, Duration::from_secs(10), &mut data, |_| true).map(|()| data)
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
    assert_eq!(fetch::get(&Source::released(), &server.url("/a").parse().unwrap(), 10, Duration::from_secs(1), &mut vec![], |_| true), Err(Problem::Address));
    // 没有收完的，与没有收到任何内容的分开
    server.raw("/f", b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n01234".to_vec());
    server.raw("/g", b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n".to_vec());
    assert_eq!((get("/f", 10), get("/g", 10)), (Err(Problem::Interrupted), Err(Problem::Network)));
    // 中途作罢
    let stopped = fetch::get(&server.source(), &server.url("/a").parse().unwrap(), 10, Duration::from_secs(10), &mut vec![], |_| false);
    assert_eq!(stopped, Err(Problem::Busy));
}

/// 备用处只接受本项目在 GitHub 上发布的文件；不符合的不用，更新照常
#[test]
fn mirrors_are_ours() {
    const MIRROR: &str = "https://github.com/SnowGlow-aww/SessionHelper/releases/download/v1.1.3/app.AppImage";
    let given = |mirror: Value| {
        let mut entry = entry(KEY, "0.2.1", URL, &image());
        entry["mirror"] = mirror;
        decide(&feed("0.2.1", KEY, entry), Some(Kind::AppImage)).unwrap().unwrap().mirror
    };
    assert_eq!(given(json!(MIRROR)).unwrap().as_str(), MIRROR);
    for url in ["http://github.com/SnowGlow-aww/SessionHelper/releases/download/a", "https://github.com/other/SessionHelper/releases/download/a", "https://github.com/SnowGlow-aww/SessionHelper/releases/download/../../../../other/a", "https://github.com/SnowGlow-aww/SessionHelper/releases/download/%2e%2e/%2e%2e/a", "https://github.com.example.com/SnowGlow-aww/SessionHelper/releases/download/a", "https://x@github.com/SnowGlow-aww/SessionHelper/releases/download/a", "https://github.com:8443/SnowGlow-aww/SessionHelper/releases/download/a", "https://release-assets.githubusercontent.com/a", "", "a"] {
        assert_eq!(given(json!(url)), None, "{url}");
    }
    let (source, stores) = (Source::released(), |url: &str| Source::released().stores(&url.parse().unwrap()));
    assert!(source.mirrors(&MIRROR.parse().unwrap()) && !source.trusts(&MIRROR.parse().unwrap()) && stores(MIRROR) && stores("https://release-assets.githubusercontent.com/a?b=c"));
    assert!(!stores("http://release-assets.githubusercontent.com/a") && !stores("https://githubusercontent.com.example.com/a") && !stores("https://example.com/a") && !stores("https://x@a.githubusercontent.com/"));
}

/// 两处各为一个服务器
struct Pair {
    main: Server,
    mirror: Server,
    folder: PathBuf,
    body: Vec<u8>,
    /// 各次报告的字节数
    shown: Mutex<Vec<u64>>,
}

impl Pair {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("sessions-helper-mirror-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        Pair { main: Server::start(), mirror: Server::start(), folder, body: (0..200_000u32).map(|n| (n * 31) as u8).collect(), shown: Mutex::default() }
    }

    fn files(&self) -> [PathBuf; 2] {
        ["a.partial", "a.mirror"].map(|name| self.folder.join(name))
    }

    /// 返回采用的是哪一处；each 返回假即作罢
    fn fetch(&self, each: impl Fn(u64) -> bool) -> Result<usize, Problem> {
        let source = Source { mirror: self.mirror.url("/"), ..self.main.source() };
        let digest = digest(&self.body);
        let offer = Offer { version: NEW.into(), key: KEY.into(), url: self.main.url("/a").parse().unwrap(), mirror: self.mirror.url("/b").parse().ok(), size: self.body.len() as u64, sha256: digest.clone(), signature: String::new(), date: None, changes: Default::default() };
        let check = move |file: &PathBuf| if self::digest(&fs::read(file).unwrap()) == digest { Ok(()) } else { Err(Problem::Package) };
        self.shown.lock().unwrap().clear();
        let patience = fetch::Patience { first: Duration::from_millis(400), most: Duration::from_secs(5) };
        let file = fetch::package(&source, &offer, self.files(), patience, Arc::new(check), |count| {
            self.shown.lock().unwrap().push(count);
            each(count)
        })?;
        assert_eq!(fs::read(&file).unwrap(), self.body);
        fs::remove_file(&file).unwrap();
        Ok(self.files().iter().position(|known| *known == file).unwrap())
    }

    /// 发出 start 之后，每 0.1 秒发出 step 字节
    fn slowly(&self, server: &Server, path: &str, start: usize, step: usize) {
        server.slow.lock().unwrap().insert(path.into(), (start, step));
        server.page(path, &self.body);
    }

    /// 没有采用的一份稍后也会删去
    fn is_tidy(&self) -> bool {
        (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            fs::read_dir(&self.folder).unwrap().count() == 0
        })
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn slow_downloads_try_the_mirror_too() {
    let pair = Pair::new();
    pair.mirror.page("/b", &pair.body);
    pair.main.page("/a", &pair.body);
    assert_eq!((pair.fetch(|_| true), pair.mirror.seen("/b")), (Ok(0), 0), "正常时不向备用处取数");
    pair.slowly(&pair.main, "/a", 0, 20_000);
    assert_eq!((pair.fetch(|_| true), pair.mirror.seen("/b")), (Ok(0), 0), "稍慢而不久即可完成的，同样不用");
    let began = std::time::Instant::now();
    pair.slowly(&pair.main, "/a", 9000, 100);
    assert_eq!((pair.fetch(|_| true), pair.mirror.seen("/b")), (Ok(1), 1), "过慢时同时从备用处下载，先完成的为准");
    assert!(began.elapsed() < Duration::from_secs(5) && pair.shown.lock().unwrap().is_sorted() && pair.is_tidy());
}

#[test]
fn failed_downloads_turn_to_the_mirror() {
    let pair = Pair::new();
    pair.mirror.page("/b", &pair.body);
    let mut damaged = pair.body.clone();
    damaged[9] ^= 1;
    let missing = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
    let cut = [b"HTTP/1.1 200 OK\r\nContent-Length: 200000\r\nConnection: close\r\n\r\n".as_slice(), &pair.body[..9000]].concat();
    pair.main.page("/damaged", &damaged);
    let altered = pair.main.pages.lock().unwrap()["/damaged"].clone();
    for (answer, problem) in [(&missing, Problem::Network), (&cut, Problem::Interrupted), (&altered, Problem::Package)] {
        pair.main.raw("/a", answer.clone());
        pair.mirror.page("/b", &pair.body);
        assert_eq!(pair.fetch(|_| true), Ok(1), "{problem:?}");
        pair.mirror.raw("/b", missing.clone());
        assert_eq!(pair.fetch(|_| true), Err(problem), "两处都失败时，报告更新服务器的原因");
    }
    // 备用处的内容不符时不采用，仍以更新服务器的为准
    pair.mirror.page("/b", &damaged);
    pair.slowly(&pair.main, "/a", 0, 3200);
    let before = pair.mirror.seen("/b");
    let patient = pair.fetch(|_| true);
    assert_eq!((patient, pair.mirror.seen("/b") - before, pair.is_tidy()), (Ok(0), 1, true));
}

#[test]
fn both_downloads_can_be_stopped() {
    let pair = Pair::new();
    pair.slowly(&pair.main, "/a", 9000, 100);
    pair.slowly(&pair.mirror, "/b", 9000, 100);
    let began = std::time::Instant::now();
    assert_eq!(pair.fetch(|_| began.elapsed() < Duration::from_millis(1500)), Err(Problem::Busy));
    assert!(began.elapsed() < Duration::from_secs(5) && pair.mirror.seen("/b") == 1);
    assert_eq!(fs::read_dir(&pair.folder).unwrap().count(), 0, "返回时两处都已停下");
}

type Around = Box<dyn FnMut() -> Surroundings + Send>;

/// 完整的一套，只有安装程序除外：走到安装一步即记下启动的参数，并以 `Place` 告终；写明 guard 的，视为已经装好
struct Scene {
    server: Server,
    app: App,
    updates: Arc<Updates>,
    machine: Arc<Machine>,
    settings: Arc<Store>,
    paths: Paths,
    clock: Arc<AtomicI64>,
    around: Arc<Mutex<Around>>,
    performed: Arc<Mutex<Vec<Vec<String>>>>,
    guard: Arc<Mutex<Option<Guard>>>,
}

const T0: Millis = 1_800_000_000_000;
const DAY: i64 = 24 * 60;

impl Scene {
    fn new() -> Self {
        Self::with(Record::default())
    }

    fn with(record: Record) -> Self {
        Self::of(Kind::Nsis, false, record)
    }

    fn of(kind: Kind, aside: bool, record: Record) -> Self {
        let paths = Paths { data: std::env::temp_dir().join(format!("sessions-helper-updates-{}", uuid::Uuid::new_v4())), ..Paths::demo() };
        fs::create_dir(&paths.data).unwrap();
        if record != Record::default() {
            record.write(&paths.data).unwrap();
        }
        let machine = Machine::demo();
        let app = App::demo(machine.clone().system());
        app.shell.hide_panel();
        let (server, settings, clock) = (Server::start(), Arc::new(Store::memory(defaults(), usage_defaults())), Arc::new(AtomicI64::new(T0)));
        let updates = Self::open(&server, &machine, &settings, &paths, &clock, kind, aside);
        let around: Arc<Mutex<Around>> = Arc::new(Mutex::new(Box::new(Surroundings::default)));
        let mut scene = Scene { server, app, updates: Arc::new(updates), machine, settings, paths, clock, around, performed: Arc::default(), guard: Arc::default() };
        scene.fit();
        scene
    }

    /// 换上测试用的各项
    fn fit(&mut self) {
        let (around, performed, guard) = (self.around.clone(), self.performed.clone(), self.guard.clone());
        let parts = Arc::get_mut(&mut self.updates).unwrap().parts.as_mut().unwrap();
        parts.around = Box::new(move |_| around.lock().unwrap()());
        parts.perform = Arc::new(move |stage, _| {
            performed.lock().unwrap().push(stage.arguments);
            guard.lock().unwrap().clone().map(Some).ok_or(Problem::Place)
        });
    }

    fn open(server: &Server, machine: &Arc<Machine>, settings: &Arc<Store>, paths: &Paths, clock: &Arc<AtomicI64>, kind: Kind, aside: bool) -> Updates {
        let (alerts, clock) = (Alerts::start(&machine.clone().system(), settings.clone()), clock.clone());
        Updates::build(paths, server.source(), Pace::usual(), Some(kind), aside, settings.clone(), alerts, Box::new(move || clock.load(Ordering::Relaxed)))
    }

    /// 应用重新启动，读取留下的记录
    fn reopen(&mut self) {
        self.updates = Arc::new(Self::open(&self.server, &self.machine, &self.settings, &self.paths, &self.clock, self.parts().kind.unwrap(), self.parts().aside));
        self.fit();
    }

    fn parts(&self) -> &Parts {
        self.updates.parts.as_ref().unwrap()
    }

    fn notes(&self) -> Vec<crate::sys::Note> {
        self.machine.notes.lock().unwrap().clone()
    }

    /// 各条通知的文字与点按后的动作
    fn told(&self) -> Vec<(String, String, Option<Meaning>)> {
        self.notes().into_iter().map(|note| (note.title, note.body, note.open.and_then(|token| crate::alerts::tokens::take(&token)))).collect()
    }

    fn performed(&self) -> usize {
        self.performed.lock().unwrap().len()
    }

    fn surround(&self, around: impl FnMut() -> Surroundings + Send + 'static) {
        *self.around.lock().unwrap() = Box::new(around);
    }

    fn mode(&self, mode: UpdateMode) {
        self.settings.update(|settings, _| settings.updates.mode = mode).unwrap();
    }

    fn quiet_hours(&self, on: bool) {
        self.settings.update(|settings, _| (settings.alerts.quiet_hours, settings.alerts.quiet_from, settings.alerts.quiet_to) = (on, 0, 1439)).unwrap();
    }

    fn state(&self) -> UpdateState {
        (**self.updates.state().borrow()).clone()
    }

    fn record(&self) -> Record {
        Record::read(&self.paths.data)
    }

    fn publish(&self, version: &str, data: &[u8], promised: &[u8]) {
        let (platform, kind) = (&self.parts().platform, self.parts().kind.unwrap());
        self.server.publish(version, &format!("{platform}-{}", kind.name()), &format!("/setup.{}", ["exe", "msi", "AppImage", "deb"][kind as usize]), data, promised);
    }

    fn downloads(&self) -> usize {
        self.server.seen.lock().unwrap().iter().filter(|path| path.starts_with("/setup")).count()
    }

    /// 以脚本代替留下的一份，它记下守护进程的参数
    #[cfg(unix)]
    fn keep(&self) {
        let kept = guard::folder(&self.paths.data).unwrap().join("previous");
        fs::write(&kept, "#!/bin/sh\necho \"$@\" > \"$(dirname \"$0\")/guarded\"\n").unwrap();
        fs::set_permissions(&kept, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }

    /// 等到守护进程启动，返回给它的参数：数据文件夹与程序之后的
    #[cfg(unix)]
    async fn guarded(&self) -> String {
        let path = self.paths.data.join("update/guarded");
        until(|| fs::read_to_string(&path).is_ok_and(|text| text.ends_with('\n'))).await;
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_file(path).unwrap();
        text.trim_end().rsplit_once("/app ").unwrap().1.to_string()
    }

    /// 等到正在进行的检查或安装结束：结果写下之后才放开 turn
    async fn finished(&self) {
        drop(self.parts().turn.lock().await);
    }

    async fn step(&self, minutes: i64) {
        self.clock.store(T0 + minutes * MINUTE, Ordering::Relaxed);
        self.updates.step(&self.app).await;
    }

    /// 每 every 分钟一步，直至 minutes
    async fn pass(&self, minutes: std::ops::Range<i64>, every: usize) {
        for at in minutes.step_by(every) {
            self.step(at).await;
        }
    }
}

const PAUSED: Surroundings = Surroundings { occupied: false, paused: 2, working: false };
const OPEN: Surroundings = Surroundings { occupied: true, paused: 0, working: false };
const WORKING: Surroundings = Surroundings { occupied: false, paused: 0, working: true };

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.paths.data);
    }
}

const SETUP: &[u8] = b"MZ setup";
const SETUP_PATH: &str = "/setup.exe";

#[tokio::test]
async fn checks_follow_the_schedule() {
    let (pace, minutes) = (Pace::usual(), |minutes: u64| Duration::from_secs(minutes * 60));
    assert_eq!((pace.first, pace.step, pace.interval), (minutes(2), minutes(1), 360 * MINUTE));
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
    scene.step(30 + 361).await;
    assert_eq!(scene.server.seen("/desktop.json"), 3);
    // 休眠之后已逾期的随即补上
    scene.step(30 + 2000).await;
    assert_eq!(scene.server.seen("/desktop.json"), 4);
    scene.mode(UpdateMode::Off);
    scene.step(30 + 9000).await;
    assert_eq!(scene.server.seen("/desktop.json"), 4);
    // 手动检查不受此限，并说明原因
    scene.server.page("/desktop.json", b"<!DOCTYPE html>");
    scene.updates.check().await.unwrap();
    assert_eq!((scene.state().problem.as_deref(), scene.state().phase), (Some("更新信息无法识别"), UpdatePhase::Idle));
}

/// 清理只在每次运行的第一步进行，不检查更新时亦然：Windows 上须列出整个临时文件夹
#[tokio::test]
async fn leftovers_are_removed_once() {
    let scene = Scene::new();
    scene.mode(UpdateMode::Off);
    let program = std::env::current_exe().unwrap();
    let left = program.with_file_name(format!("{}.partial", program.file_name().unwrap().to_string_lossy()));
    fs::write(&left, "").unwrap();
    scene.step(0).await;
    // 其他测试清理的是同一处，因此以标记得知此后不再进行
    assert!(!left.exists() && scene.parts().core.lock().unwrap().swept);
}

/// 上次退出时没有下载完的，下次启动时删去；已核对的留着
#[tokio::test]
async fn partial_downloads_are_removed_on_starting() {
    let mut scene = Scene::new();
    let package = package_path(&scene.paths.data);
    fs::create_dir_all(package.parent().unwrap()).unwrap();
    for file in partial(&package).iter().chain([&package]) {
        fs::write(file, "").unwrap();
    }
    scene.reopen();
    assert!(partial(&package).iter().all(|file| !file.exists()) && package.exists());
}

/// 更新服务器没有安装包时，自清单所写的备用处取得并安装
#[tokio::test]
async fn updates_install_from_the_mirror() {
    let mut scene = Scene::new();
    let mirror = Server::start();
    mirror.page("/setup.exe", SETUP);
    Arc::get_mut(&mut scene.updates).unwrap().parts.as_mut().unwrap().source.mirror = mirror.url("/");
    let key = format!("{}-nsis", scene.parts().platform);
    let mut entry = entry(&key, NEW, &scene.server.url("/setup.exe"), SETUP);
    entry["mirror"] = json!(mirror.url("/setup.exe"));
    scene.server.page("/desktop.json", &serde_json::to_vec(&feed(NEW, &key, entry)).unwrap());
    scene.server.raw("/setup.exe", b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
    scene.step(0).await;
    assert_eq!((scene.downloads(), mirror.seen("/setup.exe"), scene.performed()), (1, 1, 1));
    assert!(partial(&package_path(&scene.paths.data)).iter().all(|file| !file.exists()));
}

/// 哪些情形使自动安装等候，哪些连手动更新也不进行
#[test]
fn surroundings() {
    let (mut phone, mut performance, mut backup, mut usage) = (crate::demo::phone(), crate::demo::performance(), crate::demo::backup(), crate::demo::usage_status());
    (phone.pairing, performance.paused, backup.working, usage.job) = (None, vec![], false, None);
    let weigh = |open, phone: &PhoneState, performance: &PerformanceState, backup: &BackupState, usage: &UsageStatus| Surroundings::from(open, phone, performance, backup, usage);
    assert!(weigh(false, &phone, &performance, &backup, &usage).quiet());
    assert_eq!(weigh(true, &phone, &performance, &backup, &usage), OPEN);
    assert_eq!(weigh(false, &PhoneState { pairing: Some(crate::demo::phone_codes().pairing), ..phone.clone() }, &performance, &backup, &usage), OPEN, "正在添加手机");
    assert_eq!(weigh(false, &phone, &performance, &BackupState { working: true, ..backup.clone() }, &usage), WORKING);
    for (job, expected) in [(UsageJob::Rebuild, WORKING), (UsageJob::Import, WORKING), (UsageJob::Rates, Surroundings::default())] {
        assert_eq!(weigh(false, &phone, &performance, &backup, &UsageStatus { job: Some(job), ..usage.clone() }), expected, "{job:?}");
    }
    let paused = weigh(false, &phone, &crate::demo::performance(), &backup, &usage);
    assert!(paused.paused > 0 && !paused.quiet());

    // 由应用得出的与此相同：主窗口与面板都算
    let app = App::demo(Machine::demo().system());
    assert!(Surroundings::of(&app).occupied && Surroundings::of(&app).paused == paused.paused, "演示中面板开着");
    app.shell.hide_panel();
    assert!(!Surroundings::of(&app).occupied);
    app.shell.ready(&app, shell::MAIN);
    assert!(Surroundings::of(&app).occupied, "主窗口开着");
}

#[tokio::test]
async fn installing_waits_for_a_quiet_moment() {
    let scene = Scene::new();
    scene.publish(NEW, SETUP, SETUP);
    for (minute, around) in [OPEN, PAUSED, WORKING].into_iter().enumerate() {
        scene.surround(move || around);
        scene.step(minute as i64).await;
        assert_eq!((scene.state().available.map(|notes| notes.version), scene.downloads()), (Some(NEW.to_string()), 0), "{around:?}");
    }
    scene.surround(Surroundings::default);
    scene.step(3).await;
    assert_eq!((scene.downloads(), scene.record().failures(NEW), scene.state().problem.as_deref()), (1, 1, Some("系统不允许替换程序")));
    assert_eq!(*scene.performed.lock().unwrap(), [["--background"]], "在后台重新启动");
    // 失败后依次等候一小时与十二小时，第三次之后改为提醒
    for (minutes, failures) in [(3 + 59, 1), (3 + 61, 2), (64 + 719, 2), (64 + 721, 3), (64 + 9000, 3)] {
        scene.step(minutes).await;
        assert_eq!(scene.record().failures(NEW), failures, "{minutes}");
    }
    scene.step(64 + 9001).await;
    assert_eq!(scene.told(), [("Sessions Helper 99.0.0 可用".into(), "点按前往下载页。".into(), Some(Meaning::Link(PAGE.into())))]);
}

/// 下载可能很久：其间情形或设置改变的，不安装
#[tokio::test]
async fn things_may_change_while_downloading() {
    let scene = Scene::new();
    scene.publish(NEW, SETUP, SETUP);
    let mut calls = 0;
    scene.surround(move || {
        calls += 1;
        if calls == 1 { Surroundings::default() } else { OPEN }
    });
    scene.step(0).await;
    assert_eq!((scene.downloads(), scene.performed(), scene.record().failure, scene.state().problem), (1, 0, None, None));
    // 已下载的不再下载
    scene.surround(Surroundings::default);
    scene.step(1).await;
    assert_eq!((scene.downloads(), scene.performed()), (1, 1));

    for mode in [UpdateMode::Off, UpdateMode::Notify] {
        let scene = Scene::new();
        scene.publish(NEW, SETUP, SETUP);
        let settings = scene.settings.clone();
        *scene.server.hook.lock().unwrap() = Some(Box::new(move |path| {
            if path.starts_with("/setup") {
                settings.update(|settings, _| settings.updates.mode = mode).unwrap();
            }
        }));
        scene.step(0).await;
        assert_eq!((scene.downloads(), scene.performed(), scene.record().failure, scene.state().phase), (1, 0, None, UpdatePhase::Idle), "{mode:?}");
        // 用户要求的不受此限
        assert_eq!(scene.updates.install(&scene.app, false), Ok(0));
        until(|| scene.performed() == 1).await;
    }
}

/// 总在途中断开的，不会不停地从头下载；没有连上的不计入次数
#[tokio::test]
async fn interrupted_downloads_are_counted() {
    let scene = Scene::new();
    scene.publish(NEW, SETUP, SETUP);
    scene.server.raw(SETUP_PATH, [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", SETUP.len()).as_bytes(), &SETUP[..5]].concat());
    scene.pass(0..3 * DAY, 10).await;
    assert_eq!((scene.downloads(), scene.record().failures(NEW), scene.state().problem.as_deref()), (3, 3, Some("下载中断")));
    assert_eq!(scene.told().iter().map(|(_, body, _)| body.as_str()).collect::<Vec<_>>(), ["点按前往下载页。"]);

    let scene = Scene::new();
    scene.publish(NEW, SETUP, SETUP);
    scene.server.raw(SETUP_PATH, b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
    scene.pass(0..61, 1).await;
    assert_eq!((scene.downloads(), scene.record().failure, scene.state().problem), (3, None, None), "每半小时一次");
}

/// 超出清单所写大小的，收到足够得知时即断开
#[tokio::test]
async fn oversized_packages_are_cut_off() {
    let scene = Scene::new();
    scene.publish(NEW, SETUP, SETUP);
    scene.server.raw(SETUP_PATH, [b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".as_slice(), &vec![b'x'; 64 << 20]].concat());
    scene.step(0).await;
    until(|| scene.server.refused.lock().unwrap().iter().any(|path| path == SETUP_PATH)).await;
    assert_eq!(scene.state().problem.as_deref(), Some("下载的文件与更新信息不符"));
}

/// 时钟曾被调快时记下的时刻，在时钟恢复之后不使更新停住
#[tokio::test]
async fn a_clock_set_back_does_not_stop_updates() {
    let ahead = T0 + 400 * DAY * MINUTE;
    let failure = record::Failure { version: NEW.into(), count: 1, at: ahead, problem: Problem::Disk };
    let found = Found { version: NEW.into(), at: ahead, date: None, changes: Changes::default() };
    let scene = Scene::with(Record { failure: Some(failure), found: Some(found), ..Record::default() });
    scene.publish(NEW, SETUP, SETUP);
    scene.parts().core.lock().unwrap().hold = ahead;
    scene.step(0).await;
    assert_eq!((scene.performed(), scene.record().found.unwrap().at), (1, T0));
}

#[tokio::test]
async fn reminders_come_once() {
    let scene = Scene::new();
    scene.mode(UpdateMode::Notify);
    scene.publish(NEW, SETUP, SETUP);
    scene.quiet_hours(true);
    scene.step(0).await;
    assert!(scene.notes().is_empty() && scene.record().announced.is_none(), "免打扰时段内不提醒，留待以后");
    scene.quiet_hours(false);
    scene.pass(1..4, 1).await;
    let available = |body: &str, to| ("Sessions Helper 99.0.0 可用".to_string(), body.to_string(), Some(to));
    let first = available("可在“设置 › 通用”中更新。", Meaning::Page(MainPage::General));
    assert_eq!((scene.told(), scene.downloads()), (vec![first], 0));
    // 改为自动安装而三次没有成功的，另提醒一次须到下载页取得
    scene.mode(UpdateMode::Install);
    scene.machine.notes.lock().unwrap().clear();
    scene.pass(4..3 * DAY, 10).await;
    assert_eq!((scene.told(), scene.record().failures(NEW)), (vec![available("点按前往下载页。", Meaning::Link(PAGE.into()))], 3));
}

/// 主窗口一直开着时等不到空闲：一天之后提醒一次
#[tokio::test]
async fn a_long_wait_is_mentioned() {
    let scene = Scene::new();
    scene.publish(NEW, SETUP, SETUP);
    scene.surround(|| OPEN);
    scene.pass(0..DAY, 30).await;
    assert!(scene.notes().is_empty());
    scene.pass(DAY..60 * DAY, 30).await;
    assert_eq!((scene.told().iter().map(|(_, body, _)| body.as_str()).collect::<Vec<_>>(), scene.downloads()), (vec!["可在“设置 › 通用”中更新。"], 0));
}

/// 须管理员权限的只提醒：自行开始会突然弹出授权窗口
#[tokio::test]
async fn packages_that_ask_only_remind() {
    for (kind, data) in [(Kind::Msi, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".as_slice()), (Kind::Deb, b"!<arch>\ndebian-binary")] {
        let scene = Scene::of(kind, false, Record::default());
        scene.publish(NEW, data, data);
        scene.pass(0..2 * DAY, 60).await;
        assert_eq!((scene.downloads(), scene.performed(), scene.notes().len(), scene.state().way), (0, 0, 1, UpdateWay::Asks), "{kind:?}");
        assert_eq!(scene.updates.install(&scene.app, false), Ok(0));
        until(|| scene.performed() == 1).await;
        assert!(scene.performed.lock().unwrap()[0].is_empty(), "用户要求的照常打开窗口");
    }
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
    assert_eq!((scene.record().failures(NEW), scene.performed()), (2, 0));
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
    let scene = Scene::new();
    scene.surround(|| PAUSED);
    scene.publish(NEW, SETUP, SETUP);
    scene.step(0).await;
    assert_eq!(scene.downloads(), 0);
    assert_eq!((scene.updates.install(&scene.app, false), scene.state().phase), (Ok(2), UpdatePhase::Idle));
    assert_eq!(scene.updates.install(&scene.app, true), Ok(0));
    until(|| scene.record().failures(NEW) == 1).await;
    assert_eq!((scene.downloads(), scene.performed()), (1, 1));
    scene.surround(|| WORKING);
    assert_eq!(scene.updates.install(&scene.app, true).unwrap_err().code, ErrorCode::Busy);
}

/// .deb 等候授权时有进程被暂停：已经装好，但不随即退出
#[tokio::test]
async fn a_long_prompt_does_not_release_processes() {
    let scene = Scene::of(Kind::Deb, false, Record::default());
    let data = b"!<arch>\ndebian-binary";
    scene.publish(NEW, data, data);
    scene.updates.check().await.unwrap();
    let (lock, program) = (shell::instance::acquire(&scene.paths.data, Duration::from_secs(5)).unwrap(), scene.paths.data.join("app"));
    fs::write(&program, "原来的").unwrap();
    *scene.guard.lock().unwrap() = Some(guard::prepare(&scene.paths.data, &program, &scene.paths.phone, Kind::Deb, Duration::ZERO, vec![]).unwrap());
    #[cfg(unix)]
    scene.keep();
    let mut calls = 0;
    // 点按时、下载之后都没有，授权期间才出现
    scene.surround(move || {
        calls += 1;
        if calls <= 2 { Surroundings::default() } else { PAUSED }
    });
    assert_eq!(scene.updates.install(&scene.app, false), Ok(0));
    until(|| scene.state().ready).await;
    scene.finished().await;
    let kept = scene.paths.data.join("update").join(if cfg!(windows) { "previous.exe" } else { "previous" });
    scene.pass(0..DAY, 60).await;
    let state = scene.state();
    assert_eq!((state.phase, state.problem, state.available.unwrap().version, scene.record().pending, scene.performed()), (UpdatePhase::Idle, None, NEW.into(), None, 1));
    assert!(kept.exists() && scene.notes().is_empty(), "原来的程序留待重新启动；由新版本启动后才通知");
    // 确认之后，或到了空闲时，重新启动，不再安装一遍
    assert_eq!(scene.updates.install(&scene.app, false), Ok(2));
    scene.surround(Surroundings::default);
    let _ = tokio::time::timeout(Duration::from_secs(2), scene.updates.step(&scene.app)).await;
    assert_eq!((scene.record().pending.map(|pending| pending.version), scene.performed(), scene.record().updated.as_deref()), (Some(NEW.into()), 1, Some(NEW)));
    #[cfg(unix)]
    assert_eq!(scene.guarded().await, "0 --background", "主窗口早已关闭，不自行打开");
    drop(lock);
}

/// 安装途中由用户退出的，不再安装，也不由守护进程重新启动
#[test]
fn quitting_comes_first() {
    let scene = Scene::new();
    let (parts, course) = (scene.parts(), &scene.parts().course);
    begin(course, &parts.data, scene.record(), NEW).unwrap();
    assert!(scene.record().pending.is_some());
    scene.updates.stop();
    assert_eq!((scene.record().pending, hand_over(course), begin(course, &parts.data, scene.record(), NEW)), (None, false, Err(Problem::Busy)));
    // 由更新使应用退出的，守护进程凭记录使其重新运行
    let scene = Scene::new();
    begin(&scene.parts().course, &scene.parts().data, scene.record(), NEW).unwrap();
    assert!(hand_over(&scene.parts().course));
    scene.updates.stop();
    assert!(scene.record().pending.is_some());
}

#[tokio::test]
async fn nothing_to_install() {
    let scene = Scene::new();
    assert_eq!(scene.updates.install(&scene.app, false).unwrap_err().code, ErrorCode::NotFound);
    scene.publish(NEW, SETUP, SETUP);
    scene.updates.check().await.unwrap();
    // 正在检查或安装
    let _busy = scene.parts().turn.lock().await;
    assert_eq!(scene.updates.check().await.unwrap_err().code, ErrorCode::Busy);
}

/// 重新启动之后、再次检查之前，仍显示上次得知的版本，也可以由此更新
#[tokio::test]
async fn what_was_found_is_remembered() {
    let mut scene = Scene::new();
    scene.mode(UpdateMode::Off);
    scene.publish(NEW, SETUP, SETUP);
    scene.updates.check().await.unwrap();
    let before = scene.state();
    scene.reopen();
    let after = scene.state();
    assert_eq!((after.available.as_ref().unwrap().version.as_str(), &after), (NEW, &before));
    assert_eq!(scene.updates.install(&scene.app, false), Ok(0));
    until(|| scene.performed() == 1).await;
    scene.finished().await;
    assert_eq!(scene.server.seen("/desktop.json"), 2, "先重新取得清单");
    scene.publish(VERSION, SETUP, SETUP);
    scene.updates.check().await.unwrap();
    scene.reopen();
    assert_eq!((scene.state().available, scene.record().found), (None, None));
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
    scene.quiet_hours(true);
    scene.step(0).await;
    assert!(scene.notes().is_empty() && scene.record().updated.is_some(), "免打扰时段内留待以后");
    scene.quiet_hours(false);
    scene.pass(1..3, 1).await;
    assert_eq!((scene.told(), scene.record().updated), (vec![(format!("已更新到 {VERSION}"), "更新内容见“设置 › 通用”。".into(), Some(Meaning::Page(MainPage::General)))], None));

    for (given, reason) in [(None, "安装程序没有完成，仍为原来的版本"), (Some(Problem::Launch), "新版本未能启动，已恢复原来的版本")] {
        // 新版本启动过，记下了更新完成，随后才失败
        let mut scene = Scene::with(Record { updated: Some(NEW.into()), ..begun(NEW, given) });
        assert_eq!((scene.record().pending, scene.record().failures(NEW), scene.state().problem.as_deref(), scene.state().installed), (None, 1, Some(reason), None));
        scene.step(0).await;
        assert!(scene.notes().is_empty() && scene.record().updated.is_none(), "不可说成已经更新");
        // 用户另行安装了更高的版本之后，先前的失败不再有意义
        let mut record = scene.record();
        record.failure.as_mut().unwrap().version = "0.0.1".into();
        record.write(&scene.paths.data).unwrap();
        scene.reopen();
        assert_eq!((scene.state().problem, scene.record().failure), (None, None));
    }
}

/// 本版启动后又崩溃的，由原来的版本接着计次；确认之后才清除关于它的记录
#[tokio::test]
async fn failures_are_kept_until_the_version_is_confirmed() {
    let (failure, found) = (record::Failure { version: VERSION.into(), count: 1, at: T0, problem: Problem::Launch }, record::Found { version: VERSION.into(), at: T0, date: None, changes: Changes::default() });
    let scene = Scene::with(Record { pending: Some(Pending { version: VERSION.into(), problem: None }), failure: Some(failure.clone()), found: Some(found.clone()), ..Record::default() });
    assert_eq!((scene.record().failure, scene.record().found), (Some(failure), Some(found)));
    assert_eq!((scene.state().problem, scene.state().available), (None, None), "不在本版中显示");
    scene.updates.settle();
    assert_eq!((scene.record().pending, scene.record().failure, scene.record().found), (None, None, None));
}

/// 不能换回原处，以留下的一份运行：说明一次，不删去它，也不由它更新
#[tokio::test]
async fn running_from_the_kept_copy() {
    let mut scene = Scene::of(Kind::Msi, true, Record { pending: Some(Pending { version: NEW.into(), problem: Some(Problem::Stranded) }), ..Record::default() });
    let kept = scene.paths.data.join("update/previous");
    fs::create_dir(scene.paths.data.join("update")).unwrap();
    fs::write(&kept, "").unwrap();
    let data = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
    scene.publish(NEW, data, data);
    scene.pass(0..3 * DAY, 60).await;
    assert_eq!(scene.told(), [("Sessions Helper 99.0.0 未能启动".into(), "暂以原来的版本运行。点按前往下载页，重新安装。".into(), Some(Meaning::Link(PAGE.into())))]);
    assert_eq!(scene.notes()[0].page.as_deref(), Some(PAGE), "链接由安装后的程序转交，而它不能启动");
    assert_eq!((scene.state().way, scene.state().problem.as_deref()), (UpdateWay::Locked, Some("新版本未能启动，暂以原来的版本运行，请到下载页重新安装")));
    assert_eq!((scene.updates.install(&scene.app, true).unwrap_err().code, scene.downloads()), (ErrorCode::Unsupported, 0));
    assert!(kept.exists());
    scene.reopen();
    scene.step(3 * DAY).await;
    assert_eq!(scene.notes().len(), 2, "每次如此运行都说明");
}

/// 以留下的一份运行时，用户已重新安装的，换用安装的一份：再次打开应用的随即进行，否则等到空闲
#[cfg(unix)]
#[tokio::test]
async fn a_reinstalled_program_takes_over() {
    let failure = record::Failure { version: NEW.into(), count: 1, at: T0, problem: Problem::Stranded };
    let stranded = || {
        let mut scene = Scene::of(Kind::Msi, true, Record { failure: Some(failure.clone()), ..Record::default() });
        let program = scene.paths.data.join("app");
        fs::write(&program, "不能运行的").unwrap();
        Arc::get_mut(&mut scene.updates).unwrap().parts.as_mut().unwrap().installed = Some((program.clone(), guard::mark(&program)));
        scene.keep();
        (scene, program)
    };
    let (scene, program) = stranded();
    scene.pass(0..3, 1).await;
    assert!(!scene.updates.renewed(true) && !scene.state().ready && scene.state().problem.is_some(), "没有重新安装的，再次打开只唤出窗口");
    let told = scene.notes().len();
    // 先卸载，再安装；安装期间不换用
    fs::remove_file(&program).unwrap();
    scene.pass(3..6, 1).await;
    fs::write(&program, "装到一半").unwrap();
    scene.step(6).await;
    fs::write(&program, "重新安装的程序").unwrap();
    scene.surround(|| OPEN);
    scene.step(7).await;
    assert!(!scene.state().ready);
    scene.pass(8..10, 1).await;
    let state = scene.state();
    assert_eq!((state.ready, state.available, state.problem, state.phase, scene.record().pending), (true, None, None, UpdatePhase::Idle, None), "窗口开着，等到空闲");
    scene.surround(Surroundings::default);
    let _ = tokio::time::timeout(Duration::from_secs(2), scene.updates.step(&scene.app)).await;
    assert_eq!((scene.guarded().await.as_str(), scene.record().pending, scene.notes().len()), ("0 --background", Some(Pending { version: String::new(), problem: None }), told));

    let (mut scene, program) = stranded();
    fs::write(&program, "重新安装的程序").unwrap();
    // 有已暂停的进程，须先确认
    scene.surround(|| PAUSED);
    assert_eq!((scene.updates.renewed(true), scene.updates.install(&scene.app, false), scene.state().ready), (true, Ok(2), true));
    scene.surround(Surroundings::default);
    assert_eq!((scene.updates.renewed(true), scene.updates.install(&scene.app, false)), (true, Ok(0)));
    assert_eq!(scene.guarded().await, "0", "由用户打开的，照常打开窗口");

    // 仍不能启动的，回到留下的一份：记录不变，另说明一次
    scene.around = Arc::new(Mutex::new(Box::new(Surroundings::default)));
    Record { pending: Some(Pending { version: String::new(), problem: Some(Problem::Stranded) }), ..scene.record() }.write(&scene.paths.data).unwrap();
    scene.reopen();
    assert_eq!((scene.record().pending, scene.record().failure, scene.state().way), (None, Some(failure.clone()), UpdateWay::Locked));
    // 由安装的一份接替：运行片刻之后才确认。所装的仍低于没有启动的版本时，不再说暂以原来的版本运行，也不说已更新
    let begun = Record { pending: Some(Pending { version: String::new(), problem: None }), ..scene.record() };
    let scene = Scene::with(begun);
    assert_eq!(scene.record().pending.unwrap().version, VERSION);
    scene.updates.settle();
    scene.step(0).await;
    assert_eq!((scene.record().pending, scene.state().problem.as_deref(), scene.notes().len()), (None, Some("新版本未能启动，已恢复原来的版本"), 0));
}

#[test]
fn unreadable_records_are_tolerated() {
    let folder = std::env::temp_dir().join(format!("sessions-helper-record-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join(record::NAME), r#"{"last":5,"failure":{"version":"1.0.0","count":1,"at":1,"problem":"未来才有的"},"announced":"1.0.0","found":{"version":"1.0.0"}}"#).unwrap();
    let record = Record::read(&folder);
    assert_eq!((record.last, record.failure, record.found, record.announced.as_deref()), (Some(5), None, None, Some("1.0.0")));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn demonstrations_do_nothing() {
    let app = App::demo(Machine::demo().system());
    assert_eq!((app.updates.install(&app, true), app.updates.state().borrow().available.clone()), (Ok(0), None));
}
