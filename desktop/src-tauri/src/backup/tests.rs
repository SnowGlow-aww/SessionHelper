use super::archive::*;
use super::*;
use crate::sys::demo::Machine;
use rusqlite::Connection;
use std::fs;
use std::io::Write;
use std::sync::LazyLock;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

const EVERYTHING: Contents = Contents { settings: true, usage: true, history: true };
const SCHEMA: &str = "PRAGMA user_version = 31; CREATE TABLE proxy_request_logs(x); CREATE TABLE usage_daily_rollups(x);";
/// 换入的结果存于全局，相关的测试依次进行
static ORDER: LazyLock<Mutex<()>> = LazyLock::new(Mutex::default);

/// 临时的数据文件夹与备份文件夹，用后删除
struct Place {
    base: PathBuf,
    paths: Paths,
}

impl Place {
    fn new() -> Self {
        let base = std::env::temp_dir().join(format!("sessions-helper-backup-{}", uuid::Uuid::new_v4()));
        let place = Place { paths: Paths { data: base.join("data"), phone: PathBuf::new(), home: base.join("home") }, base };
        fs::create_dir_all(&place.paths.data).unwrap();
        fs::create_dir_all(&place.paths.home).unwrap();
        fs::create_dir_all(place.cloud()).unwrap();
        place
    }

    fn cloud(&self) -> PathBuf {
        self.base.join("cloud")
    }

    fn vault(&self, machine: &str) -> Vault {
        Vault { data: self.paths.data.clone(), folder: self.cloud(), machine: machine.into() }
    }

    fn sql(&self, text: &str) {
        Connection::open(self.paths.data.join(DATABASE)).unwrap().execute_batch(text).unwrap();
    }

    fn rows(&self) -> i64 {
        rows(&self.paths.data.join(DATABASE))
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.paths.data.join(name)).ok()
    }

    /// “恢复前 …”文件夹
    fn previous(&self) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = fs::read_dir(&self.paths.data).unwrap().flatten().map(|entry| entry.path()).filter(|path| path.file_name().unwrap().to_string_lossy().starts_with("恢复前")).collect();
        found.sort();
        found
    }

    fn names(&self, folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn pending(&self) -> PathBuf {
        self.paths.data.join(restore::PENDING)
    }

    /// 一份自行写成的压缩文件，名称符合要求
    fn craft(&self, build: impl FnOnce(&mut ZipWriter<fs::File>)) -> Item {
        let name = "SessionHelper 2026-01-01 000000+0800.zip";
        let mut output = ZipWriter::new(fs::File::create(self.cloud().join(name)).unwrap());
        build(&mut output);
        output.finish().unwrap();
        self.vault("甲 aaaaaa").list().unwrap().into_iter().find(|item| item.id == name).unwrap()
    }

    fn refusal(&self, item: &Item) -> String {
        let reason = self.vault("甲 aaaaaa").prepare(item, EVERYTHING, &self.pending(), |_| ()).expect_err("应予拒绝").0;
        assert!(!self.pending().exists() && self.names(&self.paths.data).iter().all(|name| !name.starts_with(WORK)), "不留下痕迹：{:?}", self.names(&self.paths.data));
        reason
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn rows(path: &Path) -> i64 {
    Connection::open(path).unwrap().query_row("SELECT count(*) FROM proxy_request_logs", [], |row| row.get(0)).unwrap()
}

fn put(output: &mut ZipWriter<fs::File>, name: &str, data: &[u8]) {
    output.start_file(name, SimpleFileOptions::default()).unwrap();
    output.write_all(data).unwrap();
}

/// 移植自原版 tests/settings.swift 的 testBackup
#[test]
fn a_backup_is_made_and_restored() {
    let _order = ORDER.lock().unwrap();
    let place = Place::new();
    place.sql(&format!("PRAGMA journal_mode = WAL; {SCHEMA} INSERT INTO proxy_request_logs VALUES (1),(2),(3);"));
    fs::write(place.paths.data.join(HISTORY), "旧记录\n").unwrap();
    let vault = place.vault("甲 aaaaaa");
    let settings = r#"{"app":{}}"#;
    fs::create_dir(place.cloud().join("甲 aaaaaa")).unwrap();
    fs::write(place.cloud().join("甲 aaaaaa/.0123.sessions-helper-partial"), "上次中断时留下的").unwrap();
    let first = vault.create(EVERYTHING, settings, 1_000_000_000).unwrap();
    assert!(first.is_file() && vault.list().unwrap().len() == 1);
    assert_eq!(place.names(&place.cloud().join("甲 aaaaaa")).len(), 1, "不留下临时文件");
    assert!(place.names(&place.paths.data).iter().all(|name| !name.starts_with(WORK)));

    // 使用中的数据库另有 -wal，恢复时须一并移走
    let busy = Connection::open(place.paths.data.join(DATABASE)).unwrap();
    busy.execute("INSERT INTO proxy_request_logs VALUES (4)", []).unwrap();
    fs::write(place.paths.data.join(SETTINGS), "现有设置").unwrap();
    fs::write(place.paths.data.join(HISTORY), "新记录\n").unwrap();
    vault.prepare(&vault.list().unwrap()[0], EVERYTHING, &place.pending(), |_| ()).unwrap();
    assert_eq!(place.names(&place.pending()), [HISTORY, SETTINGS, DATABASE], "数据库的 -wal、-shm 不在其中");
    assert!(place.rows() == 4 && place.read(SETTINGS).unwrap() == "现有设置", "恢复先作准备，不影响正在使用的");
    drop(busy);

    fs::create_dir(place.paths.data.join(format!("{WORK}残留"))).unwrap();
    finish_restore(&place.paths);
    assert_eq!(restore::outcome(), Some(restore::Outcome::Restored));
    assert_eq!((place.rows(), place.read(HISTORY).unwrap().as_str()), (3, "旧记录\n"), "下次启动时换入备份中的");
    assert_eq!(serde_json::from_str::<Value>(&place.read(SETTINGS).unwrap()).unwrap(), json!({ "app": {} }));
    assert!(place.names(&place.paths.data).iter().all(|name| !name.starts_with(WORK)) && !place.pending().exists(), "一并清除残留的工作文件");
    let previous = place.previous();
    assert_eq!(previous.len(), 1);
    assert!(rows(&previous[0].join(DATABASE)) == 4 && fs::read_to_string(previous[0].join(SETTINGS)).unwrap() == "现有设置", "原有数据与设置保留在“恢复前”文件夹");

    assert!(undo_restore(&place.paths) && place.rows() == 4 && !undo_restore(&place.paths), "恢复的数据库无法打开时可换回原有的，且只换一次");
    assert_eq!(restore::outcome(), None);
    finish_restore(&place.paths);
    assert!(restore::outcome().is_none() && place.rows() == 4, "没有待恢复的，不作更改");
}

#[test]
fn old_backups_are_pruned() {
    let place = Place::new();
    place.sql(SCHEMA);
    let (vault, other) = (place.vault("甲 aaaaaa"), place.vault("乙 bbbbbb"));
    vault.create(EVERYTHING, "{}", 1_000_000_000).unwrap();
    for day in 1..=4 {
        other.create(EVERYTHING, "{}", 2_000_000_000 + day * 86_400_000).unwrap();
    }
    let older = vault.create(EVERYTHING, "{}", 500_000_000).unwrap();
    vault.prune(1, &older).unwrap();
    let left = vault.list().unwrap();
    assert_eq!(left.iter().filter(|item| vault.is_local(item)).map(|item| &item.path).collect::<Vec<_>>(), [&older], "不删除刚建立的，即使它的时间较早");
    assert_eq!(left.iter().filter(|item| other.is_local(item)).count(), 4, "清理只涉及本机的备份");
    assert!(left.windows(2).all(|pair| pair[0].at > pair[1].at), "新的在前");
    assert!(place.vault("改名后 aaaaaa").is_local(left.iter().find(|item| item.path == older).unwrap()), "更改电脑名称后仍能认出本机的备份");
    // 同一秒内再次备份，不覆盖先前的
    let twice = [vault.create(EVERYTHING, "{}", 500_000_000).unwrap(), vault.create(EVERYTHING, "{}", 500_000_000).unwrap()];
    assert!(twice[0] != twice[1] && !twice.contains(&older) && twice[1].to_string_lossy().ends_with(" 3.zip"));

    fs::write(place.cloud().join("别的文件.zip"), "x").unwrap();
    fs::write(place.cloud().join("SessionHelper 随手写的.zip"), "x").unwrap();
    fs::write(place.cloud().join("乙 bbbbbb/.SessionHelper 2026-02-01 000000+0800.zip.icloud"), "x").unwrap();
    assert_eq!(vault.list().unwrap().len(), 7, "只识别本应用建立的备份");
    fs::write(place.cloud().join("SessionHelper 2026-02-01 000000.zip"), "x").unwrap();
    assert!(vault.is_local(&vault.list().unwrap()[0]), "较早的版本没有时差，也没有子文件夹");
}

/// 上级文件夹也不存在时，磁盘多半没有接上，不另建一份
#[test]
fn a_missing_disk_is_reported() {
    let place = Place::new();
    let mut vault = place.vault("甲 aaaaaa");
    vault.folder = place.base.join("没有接上的磁盘/备份");
    assert!(vault.list().unwrap().is_empty());
    assert!(vault.create(EVERYTHING, "{}", 0).unwrap_err().0.contains("无法使用备份文件夹"));
    assert!(!place.base.join("没有接上的磁盘").exists());
    vault.folder = place.base.join("新建的");
    assert!(vault.create(EVERYTHING, "{}", 0).is_ok());
    let nothing = Contents { settings: false, usage: true, history: true };
    assert_eq!(vault.create(nothing, "{}", 0).unwrap_err().0, "没有可备份的内容");
}

#[test]
fn unusable_databases_are_refused() {
    let place = Place::new();
    place.sql(&format!("{SCHEMA} INSERT INTO proxy_request_logs VALUES (1);"));
    for (schema, expected) in [
        (SCHEMA.replace("31", "32"), "更新版本"),
        ("CREATE TABLE t(x);".into(), "不是用量数据库"),
        // 其中的语句会在写入时执行
        (format!("{SCHEMA} CREATE TRIGGER t AFTER INSERT ON proxy_request_logs BEGIN DELETE FROM usage_daily_rollups; END;"), "不是用量数据库"),
        (format!("{SCHEMA} CREATE VIEW v AS SELECT 1;"), "不是用量数据库"),
    ] {
        let source = Place::new();
        source.sql(&schema);
        source.vault("乙 bbbbbb").create(EVERYTHING, "{}", 0).unwrap();
        let mut item = source.vault("乙 bbbbbb").list().unwrap().remove(0);
        item.path = source.cloud().join(&item.id);
        let reason = place.refusal(&item);
        assert!(reason.contains(expected), "{schema} → {reason}");
    }
    let whole = fs::read(place.paths.data.join(DATABASE)).unwrap();
    let broken = place.craft(|output| put(output, "SessionHelper/usage.db", &[&whole[..100], &[0xff; 8000]].concat()));
    assert_eq!(place.refusal(&broken), "备份中的数据库已损坏");
    assert_eq!(place.rows(), 1, "现有的数据不变");
}

/// 压缩文件被改动过：越界的路径、链接、过大的内容、过多或重复的条目
#[test]
fn altered_archives_are_refused() {
    let place = Place::new();
    let options = SimpleFileOptions::default();
    let altered = "备份文件的结构不正确，可能被改动过";
    for name in ["../逃出.txt", "SessionHelper/../../逃出.txt", "/tmp/逃出.txt", "SessionHelper/../usage.db", "C:\\逃出.txt", "SessionHelper\\..\\逃出.txt", "SessionHelper//usage.db", "SessionHelper/./settings.json", "c:逃出"] {
        let item = place.craft(|output| {
            put(output, "SessionHelper/settings.json", b"{\"app\":{}}");
            put(output, name, "越界".as_bytes());
        });
        assert_eq!(place.refusal(&item), altered, "{name}");
    }
    assert!(!place.names(&place.base).iter().any(|name| name.contains("逃出")) && !Path::new("/tmp/逃出.txt").exists());

    let link = place.craft(|output| output.add_symlink("SessionHelper/interventions.jsonl", "/etc/passwd", options).unwrap());
    assert_eq!(place.refusal(&link), altered);
    let folder = place.craft(|output| output.add_directory("SessionHelper/usage.db", options).unwrap());
    assert_eq!(place.refusal(&folder), altered);
    let crowd = place.craft(|output| (0..100).for_each(|index| put(output, &format!("SessionHelper/{index}"), b"")));
    assert_eq!(place.refusal(&crowd), altered);

    // 约 200 MB 的零，压缩后不足 1 MB
    let zeros = vec![0u8; 1 << 20];
    let bomb = place.craft(|output| {
        output.start_file("SessionHelper/usage.db", options.compression_method(zip::CompressionMethod::Deflated)).unwrap();
        (0..200).for_each(|_| output.write_all(&zeros).unwrap());
    });
    assert!(bomb.size < 1 << 20);
    assert_eq!(place.refusal(&bomb), "备份中的 usage.db 过大");
    // 自述的大小不实：目录中改写为 1，实际内容不变
    let mut data = fs::read(&bomb.path).unwrap();
    let size = (200u32 << 20).to_le_bytes();
    let places: Vec<usize> = data.windows(4).enumerate().filter(|(_, four)| *four == size).map(|(at, _)| at).collect();
    assert!(!places.is_empty());
    places.into_iter().for_each(|at| data[at..at + 4].copy_from_slice(&1u32.to_le_bytes()));
    fs::write(&bomb.path, data).unwrap();
    assert!(place.refusal(&bomb).starts_with("备份文件已损坏"));

    // 末尾记录写作一个条目，另以 zip64 记录写明很多：目录会整个读入内存，因此读取之前即拒绝
    let mut data = b"PK\x06\x06".to_vec();
    data.extend(44u64.to_le_bytes());
    data.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    data.extend([5_000_000u64, 5_000_000, 1 << 32, 0].map(u64::to_le_bytes).concat());
    data.extend(b"PK\x06\x07\0\0\0\0\0\0\0\0\0\0\0\0\x01\0\0\0");
    data.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0\0\0\0\0\0\0\0\0\0\0");
    fs::write(&bomb.path, data).unwrap();
    assert_eq!(place.refusal(&bomb), altered);

    let stranger = place.craft(|output| put(output, "别的/文件.txt", b"x"));
    assert_eq!(place.refusal(&stranger), "此文件不是 Sessions Helper 的备份");
    fs::write(&stranger.path, "不是压缩文件").unwrap();
    assert_eq!(place.refusal(&stranger), "此文件不是 Sessions Helper 的备份");
    let settings = place.craft(|output| put(output, "SessionHelper/settings.json", b"[]"));
    assert_eq!(place.refusal(&settings), "备份中的设置无法读取");
    // 截去一段
    let short = place.craft(|output| put(output, "SessionHelper/settings.json", b"{\"app\":{}}"));
    let mut data = fs::read(&short.path).unwrap();
    data.drain(..40);
    fs::write(&short.path, data).unwrap();
    assert!(!place.refusal(&short).is_empty());

    // 在别处重新打包时附带的，略去而不拒绝
    let extra = place.craft(|output| {
        output.add_directory("SessionHelper", options).unwrap();
        put(output, "SessionHelper/settings.json", b"{\"app\":{}}");
        put(output, "SessionHelper/.DS_Store", b"x");
        put(output, "__MACOSX/SessionHelper/._settings.json", b"x");
    });
    place.vault("甲 aaaaaa").prepare(&extra, EVERYTHING, &place.pending(), |_| ()).unwrap();
    assert_eq!(place.names(&place.pending()), [SETTINGS]);
}

/// 换入途中断电：下次启动时接着完成，原有的文件都在同一个“恢复前”文件夹中
#[test]
fn an_interrupted_restore_is_completed() {
    let _order = ORDER.lock().unwrap();
    let place = Place::new();
    place.sql(&format!("{SCHEMA} INSERT INTO proxy_request_logs VALUES (1);"));
    let vault = place.vault("甲 aaaaaa");
    vault.create(EVERYTHING, r#"{"app":{}}"#, 0).unwrap();
    place.sql("INSERT INTO proxy_request_logs VALUES (2)");
    fs::write(place.paths.data.join(SETTINGS), "现有设置").unwrap();
    vault.prepare(&vault.list().unwrap()[0], EVERYTHING, &place.pending(), |_| ()).unwrap();
    // 此时已写下标记，并移走了原有的数据库
    let label = "恢复前 2026-01-01 000000+0800";
    let previous = place.paths.data.join(label);
    fs::write(place.pending().join("label"), label).unwrap();
    fs::write(place.paths.data.join("restore-unconfirmed"), label).unwrap();
    fs::create_dir(&previous).unwrap();
    fs::rename(place.paths.data.join(DATABASE), previous.join(DATABASE)).unwrap();
    finish_restore(&place.paths);
    assert_eq!((place.rows(), rows(&previous.join(DATABASE)), place.previous().len()), (1, 2, 1));
    assert_eq!(fs::read_to_string(previous.join(SETTINGS)).unwrap(), "现有设置");
    confirm_restore(&place.paths);
    assert!(!undo_restore(&place.paths) && place.rows() == 1, "确认可用之后不再撤销");

    // 标记被改动：不离开数据文件夹
    fs::write(place.paths.data.join("restore-unconfirmed"), "恢复前 /../../x").unwrap();
    assert!(!undo_restore(&place.paths) && place.rows() == 1);
}

/// 原先没有数据库的电脑：恢复的一份不能使用时移开，由此新建
#[test]
fn undoing_without_a_previous_database() {
    let _order = ORDER.lock().unwrap();
    let place = Place::new();
    place.sql(SCHEMA);
    let vault = place.vault("甲 aaaaaa");
    vault.create(EVERYTHING, r#"{"app":{}}"#, 0).unwrap();
    fs::remove_file(place.paths.data.join(DATABASE)).unwrap();
    vault.prepare(&vault.list().unwrap()[0], EVERYTHING, &place.pending(), |_| ()).unwrap();
    finish_restore(&place.paths);
    assert!(place.paths.data.join(DATABASE).exists());
    assert!(undo_restore(&place.paths) && !place.paths.data.join(DATABASE).exists());
    assert_eq!(place.previous().len(), 2, "“恢复前”与“无法使用的备份”");
}

/// 换入失败时全部移回，且不留到下次
#[cfg(unix)]
#[test]
fn a_failed_restore_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let _order = ORDER.lock().unwrap();
    let place = Place::new();
    place.sql(&format!("{SCHEMA} INSERT INTO proxy_request_logs VALUES (1);"));
    let vault = place.vault("甲 aaaaaa");
    vault.create(EVERYTHING, r#"{"app":{}}"#, 0).unwrap();
    place.sql("INSERT INTO proxy_request_logs VALUES (2)");
    fs::write(place.paths.data.join(SETTINGS), "现有设置").unwrap();
    vault.prepare(&vault.list().unwrap()[0], EVERYTHING, &place.pending(), |_| ()).unwrap();
    // 原有的数据库换作不能移动的文件夹：移出它须改写其中的“..”
    fs::rename(place.paths.data.join(DATABASE), place.base.join("原有")).unwrap();
    let stuck = place.paths.data.join(DATABASE);
    fs::create_dir(&stuck).unwrap();
    fs::set_permissions(&stuck, fs::Permissions::from_mode(0o500)).unwrap();
    finish_restore(&place.paths);
    let outcome = restore::outcome();
    if let Some(restore::Outcome::Failed(_, left)) = outcome {
        assert_eq!((place.read(SETTINGS).unwrap().as_str(), left), ("现有设置", None), "先前移走的设置已移回");
        assert!(!place.pending().exists() && place.previous().is_empty() && !place.paths.data.join("restore-unconfirmed").exists());
        // 上次换到一半，已有原来的文件移到该文件夹，这一次又失败：须告知其所在
        let label = "恢复前 2026-12-01 000000";
        fs::create_dir(place.paths.data.join(label)).unwrap();
        fs::write(place.paths.data.join(label).join(HISTORY), "旧记录").unwrap();
        vault.prepare(&vault.list().unwrap()[0], EVERYTHING, &place.pending(), |_| ()).unwrap();
        fs::write(place.pending().join("label"), label).unwrap();
        finish_restore(&place.paths);
        fs::set_permissions(&stuck, fs::Permissions::from_mode(0o700)).unwrap();
        let Some(restore::Outcome::Failed(reason, left)) = restore::outcome() else { panic!("没有失败") };
        assert_eq!(left.as_deref(), Some(label));
        assert!(Report::RestoreFailed(reason, left).text().contains(label));
    } else {
        fs::set_permissions(&stuck, fs::Permissions::from_mode(0o700)).unwrap();
        // 以管理员运行，或文件系统不作此限制
        eprintln!("此处不受限制，没有核对");
        assert_eq!(outcome, Some(restore::Outcome::Restored));
    }
}

#[test]
fn machine_names() {
    let name = |device: &str| machine_name(device, "demo");
    let number = name("X").rsplit_once(' ').unwrap().1.to_string();
    assert!(number.len() == 6 && number != machine_name("X", "other").rsplit_once(' ').unwrap().1, "本机编号");
    for (device, expected) in [("工作室的电脑", "工作室的电脑"), ("a/b\\c:d*\n", "a-b-c-d--"), (" .. ", "PC"), ("", "PC"), ("con", "_con"), ("COM1.local", "_COM1.local"), ("COMPUTER", "COMPUTER"), ("末尾的点.", "末尾的点")] {
        assert_eq!(name(device), format!("{expected} {number}"));
    }
    assert!(name(&"长".repeat(200)).len() <= 207);
    assert_eq!((machine_title("我的 Mac 0a1b2c"), machine_title("我的 Mac"), machine_title("0a1b2c")), ("我的 Mac", "我的 Mac", "0a1b2c"));
}

/// 备份中的设置写回之前的调整
#[test]
fn restored_settings_fit_this_computer() {
    let place = Place::new();
    let own = place.paths.home.join("claude");
    fs::create_dir(&own).unwrap();
    let mut present = crate::demo::settings();
    present.app.backups.folder = "/现在的".into();
    present.usage.retain_days = 77;
    let adapted = |app: Value, usage: Value| {
        let mut settings = json!({ "app": app, "usage": usage });
        adapt(&mut settings, &present, &place.paths.home);
        settings
    };
    for (folder, kept) in [("~/claude", true), ("~/没有", false), (r"\\server\share", false), ("//server/share", false), ("相对/路径", false), ("", true)] {
        let settings = adapted(json!({ "tools": { "claudeFolder": folder }, "backups": { "folder": r"\\server\share", "keep": 3 } }), json!({ "currency": "CNY" }));
        assert_eq!(settings["app"]["tools"]["claudeFolder"], if kept { folder } else { "" }, "{folder}");
        assert_eq!(settings["app"]["backups"], json!({ "folder": "/现在的", "keep": 3 }), "备份的位置不由备份文件决定");
        assert_eq!(settings["usage"], json!({ "currency": "CNY", "retainDays": 77 }));
    }
    let settings = adapted(json!({}), json!(null));
    assert!(settings["app"]["backups"]["folder"] == "/现在的" && settings["usage"]["retainDays"] == 77);
    assert_eq!(adapted(json!({}), json!({ "retainDays": 5 }))["usage"]["retainDays"], 5);
}

/// 与 macOS 版互通：以 ditto 展开本应用建立的备份，并恢复由它建立的
#[cfg(target_os = "macos")]
#[test]
fn archives_are_shared_with_the_mac() {
    let ditto = |arguments: &[&Path]| assert!(std::process::Command::new("/usr/bin/ditto").args(arguments).status().unwrap().success());
    let place = Place::new();
    place.sql(&format!("{SCHEMA} INSERT INTO proxy_request_logs VALUES (1);"));
    fs::write(place.paths.data.join(PRICING), "{}").unwrap();
    let made = place.vault("甲 aaaaaa").create(EVERYTHING, r#"{"app":{}}"#, 0).unwrap();
    let out = place.base.join("out");
    ditto(&[Path::new("-x"), Path::new("-k"), &made, &out]);
    assert_eq!(place.names(&out.join("SessionHelper")), [PRICING, SETTINGS, DATABASE]);
    assert_eq!(rows(&out.join("SessionHelper/usage.db")), 1);
    let theirs = place.cloud().join("SessionHelper 2026-01-01 000000+0800.zip");
    ditto(&["-c", "-k", "--norsrc", "--noextattr", "--keepParent"].map(Path::new).into_iter().chain([out.join("SessionHelper").as_path(), theirs.as_path()]).collect::<Vec<_>>());
    let item = place.vault("甲 aaaaaa").list().unwrap().into_iter().find(|item| item.path == theirs).unwrap();
    place.vault("甲 aaaaaa").prepare(&item, EVERYTHING, &place.pending(), |_| ()).unwrap();
    assert_eq!(place.names(&place.pending()), [PRICING, SETTINGS, DATABASE]);
}

/// 状态：未选文件夹、正在进行、完成、失败与重新启动之后
#[tokio::test(flavor = "multi_thread")]
async fn the_model_reports_its_state() {
    let place = Place::new();
    place.sql(SCHEMA);
    let demo = crate::demo::settings();
    let settings = Arc::new(Store::memory(demo.app, demo.usage));
    settings.update(|app, _| (app.backups.folder, app.backups.schedule) = (String::new(), BackupSchedule::Daily)).unwrap();
    let open = || Backups::open(machine_name("Demo PC", "demo"), &place.paths, settings.clone(), Usage::demo(settings.clone()), Alerts::demo(), None);
    let backups = open();
    let state = backups.state();
    let now = || state.borrow().clone();
    assert!(!now().ready && backups.folder().is_none());
    assert_eq!(backups.create().await.unwrap_err().code, ErrorCode::Disabled);
    backups.run_if_due(crate::demo::now()).await;
    assert_eq!(now().last, None, "未选文件夹时不自动备份");

    settings.update(|app, _| app.backups.folder = place.cloud().to_string_lossy().into_owned()).unwrap();
    backups.run_if_due(crate::demo::now()).await;
    let first = now();
    assert!(first.ready && !first.working && !first.failed && first.items.len() == 1 && first.message.as_deref() == Some("备份完成"), "{first:?}");
    assert_eq!(first.items[0].machine, None, "本机建立的");
    backups.run_if_due(crate::demo::now()).await;
    assert_eq!(now().last, first.last, "一天之内不再备份");
    backups.run_if_due(crate::demo::now() + 86_400_000).await;
    assert_ne!(now().last, first.last);

    // 正在进行时不开始另一次
    let turn = backups.take_turn().ok().unwrap();
    assert!(now().working);
    assert_eq!((backups.create().await.unwrap_err().code, backups.prepare_restore("x").await.unwrap_err().code), (ErrorCode::Busy, ErrorCode::Busy));
    drop(turn);
    assert_eq!(backups.prepare_restore("../../etc/passwd").await.unwrap_err().code, ErrorCode::NotFound);

    // 失败的原因在重新启动后仍然显示；一小时内不再尝试
    settings.update(|app, _| app.backups.folder = place.base.join("没有/备份").to_string_lossy().into_owned()).unwrap();
    let due = crate::demo::now() + 2 * 86_400_000;
    backups.run_if_due(due).await;
    let failed = now();
    assert!(failed.failed && failed.message.as_ref().unwrap().starts_with("备份失败："));
    assert!(*backups.parts.as_ref().unwrap().retry_after.lock().unwrap() > due);
    let again = open();
    assert_eq!((again.state.get().last, again.state.get().message.clone()), (failed.last, failed.message.clone()));

    settings.update(|app, _| app.backups.folder = place.cloud().to_string_lossy().into_owned()).unwrap();
    backups.refresh().await;
    let id = now().items[0].id.clone();
    backups.prepare_restore(&id).await.unwrap();
    assert!(place.pending().join(DATABASE).is_file() && now().working, "随即重新启动，其间不接受其他操作");
    let restored: Value = serde_json::from_slice(&fs::read(place.pending().join(SETTINGS)).unwrap()).unwrap();
    assert_eq!(restored["app"]["backups"]["folder"], place.cloud().to_string_lossy().as_ref());
}

#[test]
fn the_computer_is_named_after_the_device() {
    let system = Machine::demo().system();
    assert!(machine_name(&system.host.device(), &system.host.machine()).starts_with("Demo PC "));
}
