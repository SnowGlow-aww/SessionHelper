//! 备份文件：建立、列出、清理与核对。格式与 macOS 版相同：所选文件夹中每台电脑一个子文件夹，每份备份为一个 zip，顶层为 `SessionHelper/`。
//!
//! 备份可能来自同步盘，也可能被改动过，因此恢复时不信任其中的任何内容：路径只作核对，写入的位置与名称由本应用决定；
//! 链接、越界的路径、重复或重叠的条目一律拒绝；解压的大小有上限；数据库先作完整性检查，不含触发器与视图。

use super::restore::patiently;
use crate::contract::Millis;
use crate::settings::merge;
use crate::t;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const SETTINGS: &str = "settings.json";
pub const DATABASE: &str = "usage.db";
pub const PRICING: &str = "model-pricing.json";
pub const HISTORY: &str = "interventions.jsonl";
/// 数据文件夹中存放工作文件的子文件夹，用后即删；中断时留下的在下次启动时清除
pub const WORK: &str = ".backup-";
/// 压缩文件的顶层文件夹，也是各备份文件名称的开头
const ROOT: &str = "SessionHelper";

/// 写入备份文件夹途中的临时文件
const PARTIAL: &str = ".sessions-helper-partial";

const MB: u64 = 1 << 20;
/// 正常的备份至多五个条目；另为重新打包时附带的留出余地
const ENTRIES: u64 = 64;
const DIRECTORY: u64 = MB;

/// 出错的原因，已按界面语言写好
#[derive(Clone, Debug, PartialEq)]
pub struct Problem(pub String);

macro_rules! problems {
    ($($kind:ty),*) => { $(impl From<$kind> for Problem {
        fn from(error: $kind) -> Self { Problem(error.to_string()) }
    })* };
}
problems!(io::Error, rusqlite::Error, serde_json::Error);

impl From<zip::result::ZipError> for Problem {
    fn from(error: zip::result::ZipError) -> Self {
        match error {
            zip::result::ZipError::Io(error) => unpacking(error),
            error => Problem(t!("备份文件已损坏：{0}", error)),
        }
    }
}

type Result<T> = std::result::Result<T, Problem>;

fn refuse<T>(reason: String) -> Result<T> {
    Err(Problem(reason))
}

fn altered<T>() -> Result<T> {
    refuse(t!("备份文件的结构不正确，可能被改动过"))
}

/// 备份的内容
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contents {
    pub settings: bool,
    pub usage: bool,
    pub history: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// 相对于备份文件夹的路径，以 `/` 分隔；页面据此指明要恢复的一份
    pub id: String,
    pub path: PathBuf,
    pub at: Millis,
    pub size: u64,
    /// 所在的子文件夹。直接位于备份文件夹中的没有标明来源，视为本机的
    pub machine: Option<String>,
}

pub struct Vault {
    /// 应用的数据文件夹
    pub data: PathBuf,
    /// 备份的存放位置
    pub folder: PathBuf,
    /// 本机的子文件夹名
    pub machine: String,
}

/// 本机的子文件夹名：名称便于辨认，末尾的编号用于区分。名称可能更改，也可能与其他电脑相同。
pub fn machine_name(device: &str, identity: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, format!("{ROOT}{identity}").as_bytes());
    let number: String = digest.as_ref()[..3].iter().map(|byte| format!("{byte:02x}")).collect();
    // 同一文件夹可能由各种系统共用，因此一律避开 Windows 不接受的字符
    let plain: String = device.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '-' } else { c }).collect();
    let mut name = plain.trim_matches([' ', '.']).to_string();
    // 文件名至多 255 字节，另须容下编号
    while name.len() > 200 {
        name.pop();
    }
    let stem = name.split('.').next().unwrap_or_default().trim().to_uppercase();
    let numbered = |prefix: &str| stem.strip_prefix(prefix).is_some_and(|rest| rest.chars().count() == 1 && rest.chars().all(|c| c.is_ascii_digit()));
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
        name.insert(0, '_');
    }
    let name = name.trim_end();
    format!("{} {number}", if name.is_empty() { "PC" } else { name })
}

/// 供显示的名称，不含编号
pub fn machine_title(folder: &str) -> &str {
    folder.rsplit_once(' ').filter(|(name, number)| !name.is_empty() && number.len() == 6 && number.bytes().all(|byte| byte.is_ascii_hexdigit())).map_or(folder, |(name, _)| name)
}

/// 名称中的时间带有时差：前往其他时区后，先后顺序不会错乱
pub fn stamp(at: Millis) -> String {
    Local.timestamp_millis_opt(at).earliest().unwrap_or_default().format("%Y-%m-%d %H%M%S%z").to_string()
}

/// `SessionHelper 2026-12-23 061200+0800.zip`；较早的没有时差，以本地时间计。不是本应用命名的为 `None`
fn moment(name: &str) -> Option<Millis> {
    let text = name.strip_prefix(ROOT)?.strip_prefix(' ')?.strip_suffix(".zip")?;
    let zoned = || DateTime::parse_from_str(text.get(..22)?, "%Y-%m-%d %H%M%S%z").ok().map(|time| time.timestamp_millis());
    let local = || Local.from_local_datetime(&NaiveDateTime::parse_from_str(text.get(..17)?, "%Y-%m-%d %H%M%S").ok()?).earliest().map(|time| time.timestamp_millis());
    zoned().or_else(local)
}

/// 用后即删的工作文件夹，只有本用户可以进入
struct Work(PathBuf);

impl Work {
    fn new(data: &Path) -> io::Result<Self> {
        fs::create_dir_all(data)?;
        let path = data.join(format!("{WORK}{}", uuid::Uuid::new_v4().simple()));
        #[allow(unused_mut)]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path)?;
        Ok(Work(path))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 新建文件，只有本用户可以读写
fn create_new(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// 所选的文件夹不存在时只建立这一层：上级也不存在的，多半是磁盘没有接上，不可在别处另建一份
pub fn make_folder(folder: &Path) -> Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    fs::create_dir(folder).map_err(|error| Problem(t!("无法使用备份文件夹（{0}），请确认磁盘已连接，或另选文件夹", error)))
}

impl Vault {
    /// 建立一份备份，返回其路径。settings 为导出的设置文件内容。
    pub fn create(&self, contents: Contents, settings: &str, now: Millis) -> Result<PathBuf> {
        let work = Work::new(&self.data)?;
        let mut files: Vec<(&str, PathBuf)> = vec![];
        if contents.settings {
            let path = work.0.join(SETTINGS);
            create_new(&path)?.write_all(settings.as_bytes())?;
            files.push((SETTINGS, path));
        }
        if contents.usage {
            if self.data.join(DATABASE).is_file() {
                let copy = work.0.join(DATABASE);
                copy_database(&self.data.join(DATABASE), &copy)?;
                files.push((DATABASE, copy));
            }
            files.push((PRICING, self.data.join(PRICING)));
        }
        if contents.history {
            files.push((HISTORY, self.data.join(HISTORY)));
        }
        files.retain(|(_, path)| path.is_file());
        if files.is_empty() {
            return refuse(t!("没有可备份的内容"));
        }
        make_folder(&self.folder)?;
        let folder = self.folder.join(&self.machine);
        make_folder(&folder)?;
        // 上次写到一半时退出而留下的。此文件夹只由本机使用，且同一时间只有一次备份
        for entry in fs::read_dir(&folder)?.flatten().filter(|entry| entry.file_name().to_str().is_some_and(|name| name.starts_with('.') && name.ends_with(PARTIAL))) {
            let _ = fs::remove_file(entry.path());
        }

        let archive = work.0.join("backup.zip");
        pack(&files, &archive)?;
        let name = format!("{ROOT} {}", stamp(now));
        let target = (1..).map(|count| folder.join(if count == 1 { format!("{name}.zip") } else { format!("{name} {count}.zip") })).find(|path| !path.exists()).unwrap();
        // 先写入同一文件夹的临时文件再改名，同步盘不会上传写到一半的文件
        let partial = folder.join(format!(".{}{PARTIAL}", uuid::Uuid::new_v4().simple()));
        let written = create_new(&partial).and_then(|mut output| {
            io::copy(&mut File::open(&archive)?, &mut output)?;
            output.sync_all()
        });
        if let Err(error) = written.and_then(|()| patiently(|| fs::rename(&partial, &target))) {
            let _ = fs::remove_file(&partial);
            return Err(error.into());
        }
        Ok(target)
    }

    /// 已有的备份，新的在前；包括其他电脑的。只识别本应用命名的文件。文件夹存在而无法读取时为错误。
    pub fn list(&self) -> io::Result<Vec<Item>> {
        let entries = match fs::read_dir(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            entries => entries?,
        };
        let mut found = vec![];
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(String::from) else { continue };
            // 链接不进入：清理时会删除其中的文件
            match entry.file_type() {
                Ok(kind) if kind.is_file() => found.extend(item(&entry.path(), &name, None)),
                Ok(kind) if kind.is_dir() && !name.starts_with('.') => {
                    let inner = fs::read_dir(entry.path()).into_iter().flatten().flatten().filter(|inner| inner.file_type().is_ok_and(|kind| kind.is_file()));
                    found.extend(inner.filter_map(|inner| item(&inner.path(), inner.file_name().to_str()?, Some(&name))));
                }
                _ => {}
            }
        }
        found.sort_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
        Ok(found)
    }

    /// 直接位于文件夹中的备份没有标明来源，视为本机的；电脑改名后，以末尾的编号认出
    pub fn is_local(&self, item: &Item) -> bool {
        let number = self.machine.rsplit_once(' ').map(|(_, number)| number);
        item.machine.as_ref().is_none_or(|from| *from == self.machine || number.is_some_and(|number| from.rsplit_once(' ').is_some_and(|(_, own)| own == number)))
    }

    /// 本机的备份只保留最近的若干份，其余删除。kept 为刚建立的一份，无论时间先后都保留。
    pub fn prune(&self, count: usize, kept: &Path) -> io::Result<()> {
        let mut remaining: Vec<Item> = self.list()?.into_iter().filter(|item| self.is_local(item)).collect();
        remaining.sort_by_key(|item| item.path != kept);
        for item in remaining.iter().skip(count.max(1)) {
            fs::remove_file(&item.path)?;
        }
        Ok(())
    }

    /// 核对并展开一份备份，放入 pending，待下次启动、数据库尚未打开时换入。任何一步出错都不留下痕迹，现有的数据不变。
    /// adapt 就备份中的设置作出调整，写回后随其他文件一并换入。
    pub fn prepare(&self, item: &Item, contents: Contents, pending: &Path, adapt: impl FnOnce(&mut Value)) -> Result<()> {
        let mut archive = open(&item.path)?;
        let length = fs::metadata(&item.path)?.len();
        let work = Work::new(&self.data)?;
        let mut found = 0;
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index)?;
            let name = entry.name()?.into_owned();
            // 设备与管道等同样不接受；没有写明类型的视为普通文件
            let kind = entry.unix_mode().map_or(0, |mode| mode & 0o170_000);
            if !safe(&name) || entry.is_symlink() || entry.encrypted() || ![0, 0o100_000, 0o040_000].contains(&kind) {
                return altered();
            }
            let Some(name) = name.strip_prefix(ROOT).and_then(|name| name.strip_prefix('/')) else { continue };
            let packed = entry.compressed_size().min(length);
            let (name, limit) = match name.strip_suffix('/').unwrap_or(name) {
                SETTINGS if contents.settings => (SETTINGS, 16 * MB),
                // 数据库压缩后约为原来的三分之一至二十分之一；远超此数的不是数据库
                DATABASE if contents.usage => (DATABASE, (64 * MB).saturating_add(packed.saturating_mul(200)).min(64 << 30)),
                PRICING if contents.usage => (PRICING, 16 * MB),
                HISTORY if contents.history => (HISTORY, 512 * MB),
                _ => continue,
            };
            if entry.is_dir() {
                return altered();
            }
            if entry.size() > limit {
                return refuse(t!("备份中的 {0} 过大", name));
            }
            let mut output = create_new(&work.0.join(name))?;
            // 条目自述的大小不可信，以实际写出的为准
            if io::copy(&mut (&mut entry).take(limit + 1), &mut output).map_err(unpacking)? > limit {
                return refuse(t!("备份中的 {0} 过大", name));
            }
            output.sync_all()?;
            found += 1;
        }
        if found == 0 {
            return refuse(t!("此文件不是 Sessions Helper 的备份"));
        }
        if work.0.join(DATABASE).exists() {
            verify_database(&work.0.join(DATABASE), &self.data.join(DATABASE))?;
        }
        if let Ok(text) = fs::read(work.0.join(SETTINGS)) {
            let mut settings: Value = serde_json::from_slice(&text).unwrap_or_default();
            if settings.get("app").filter(|app| app.is_object()).and_then(merge).is_none() {
                return refuse(t!("备份中的设置无法读取"));
            }
            adapt(&mut settings);
            fs::write(work.0.join(SETTINGS), format!("{settings:#}\n"))?;
        }
        // 整个文件夹一次换入，不会留下准备到一半的
        if pending.exists() {
            patiently(|| fs::remove_dir_all(pending))?;
        }
        patiently(|| fs::rename(&work.0, pending))?;
        Ok(())
    }
}

/// 解压时出的错：内容不符的是备份文件损坏，其余（如磁盘已满）照原样说明
fn unpacking(error: io::Error) -> Problem {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput | io::ErrorKind::UnexpectedEof | io::ErrorKind::Other => Problem(t!("备份文件已损坏：{0}", error)),
        _ => error.into(),
    }
}

fn item(path: &Path, name: &str, machine: Option<&str>) -> Option<Item> {
    let at = moment(name)?;
    let id = machine.map_or_else(|| name.to_string(), |machine| format!("{machine}/{name}"));
    Some(Item { id, path: path.to_path_buf(), at, size: fs::metadata(path).map_or(0, |file| file.len()), machine: machine.map(String::from) })
}

fn pack(files: &[(&str, PathBuf)], archive: &Path) -> Result<()> {
    let mut output = ZipWriter::new(BufWriter::new(create_new(archive)?));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    output.add_directory(ROOT, options.unix_permissions(0o700))?;
    for (name, path) in files {
        let mut input = File::open(path)?;
        let large = input.metadata()?.len() >= u64::from(u32::MAX);
        output.start_file(format!("{ROOT}/{name}"), options.unix_permissions(0o600).large_file(large))?;
        io::copy(&mut input, &mut output)?;
    }
    output.finish()?.into_inner().map_err(|error| Problem(error.to_string()))?.sync_all()?;
    Ok(())
}

/// 只作核对，不用于写入：不得为空、绝对路径、含 `..` 或其他系统的分隔符与盘符
fn safe(name: &str) -> bool {
    !name.contains(['\\', ':', '\0']) && name.strip_suffix('/').unwrap_or(name).split('/').all(|part| !["", ".", ".."].contains(&part))
}

/// 打开压缩文件。先看末尾记录中的条目数与目录大小，过多的不读取：目录会整个读入内存
fn open(path: &Path) -> Result<ZipArchive<BufReader<File>>> {
    let mut file = BufReader::new(File::open(path)?);
    let (count, size) = directory(&mut file)?;
    if count > ENTRIES || size > DIRECTORY {
        return altered();
    }
    let mut archive = ZipArchive::new(file)?;
    // 同名的条目，各工具取其一的做法不同；重叠的条目可使很小的文件展开为极大的内容
    if archive.has_duplicate_names() || archive.has_overlapping_entries()? {
        return altered();
    }
    Ok(archive)
}

/// 末尾记录中的条目数与目录大小，取其中较大的一组。本应用与 ditto 都不写压缩文件的注释，因此记录就在最末
fn directory(file: &mut (impl Read + Seek)) -> Result<(u64, u64)> {
    let number = |bytes: &[u8]| bytes.iter().rev().fold(0u64, |value, byte| value << 8 | u64::from(*byte));
    let length = file.seek(SeekFrom::End(0))?;
    let mut end = [0u8; 22];
    if length < 22 {
        return Err(Problem(t!("此文件不是 Sessions Helper 的备份")));
    }
    file.seek(SeekFrom::Start(length - 22))?;
    file.read_exact(&mut end)?;
    if end[..4] != *b"PK\x05\x06" || end[20..] != [0, 0] {
        return Err(Problem(t!("此文件不是 Sessions Helper 的备份")));
    }
    let (count, size) = (number(&end[10..12]), number(&end[12..16]));
    let mut locator = [0u8; 20];
    if length >= 42 {
        file.seek(SeekFrom::Start(length - 42))?;
        file.read_exact(&mut locator)?;
    }
    if locator[..4] != *b"PK\x06\x07" {
        return Ok((count, size));
    }
    let mut wide = [0u8; 56];
    file.seek(SeekFrom::Start(number(&locator[8..16])))?;
    file.read_exact(&mut wide)?;
    if wide[..4] != *b"PK\x06\x06" {
        return altered();
    }
    // 写作全 1 的，以后者为准
    let larger = |narrow: u64, full: u64, wide: u64| if narrow == full { wide } else { narrow.max(wide) };
    Ok((larger(count, 0xffff, number(&wide[32..40])), larger(size, 0xffff_ffff, number(&wide[40..48]))))
}

/// 数据库正在使用，不能直接复制文件；由 SQLite 生成一致的副本。
fn copy_database(source: &Path, target: &Path) -> Result<()> {
    let db = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|error| Problem(t!("无法打开用量数据库：{0}", error)))?;
    db.busy_timeout(Duration::from_secs(10))?;
    let Some(name) = target.to_str() else { return refuse(t!("无法复制用量数据库：{0}", target.display())) };
    db.execute("VACUUM INTO ?1", [name]).map_err(|error| Problem(t!("无法复制用量数据库：{0}", error)))?;
    #[cfg(unix)]
    fs::set_permissions(target, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(())
}

/// 数据库完好、确为用量数据库，且版本不高于现有的数据库（由更新版本的应用建立的无法打开）。
fn verify_database(path: &Path, current: &Path) -> Result<()> {
    let checked = (|| {
        let db = open_untrusted(path)?;
        let whole: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        let tables: u32 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN ('proxy_request_logs', 'usage_daily_rollups')", [], |row| row.get(0))?;
        // 用量数据库没有触发器与视图。其中的语句会在本应用写入时执行，因此一律不接受
        let scripts: u32 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type NOT IN ('table', 'index') OR sql LIKE 'CREATE VIRTUAL%'", [], |row| row.get(0))?;
        Ok::<_, rusqlite::Error>((whole == "ok", tables == 2, scripts == 0, version(&db)?))
    })();
    // 只读打开也可能留下的
    for extra in ["-wal", "-shm", "-journal"] {
        let _ = fs::remove_file(path.with_file_name(format!("{DATABASE}{extra}")));
    }
    let theirs = match checked {
        Err(_) | Ok((false, ..)) => return refuse(t!("备份中的数据库已损坏")),
        Ok((_, true, true, version)) => version,
        Ok(_) => return refuse(t!("备份中的文件不是用量数据库")),
    };
    let ours = open_untrusted(current).and_then(|db| version(&db)).unwrap_or(0);
    if ours > 0 && theirs > ours {
        return refuse(t!("此备份由更新版本的 Sessions Helper 建立，请先更新本机的应用"));
    }
    Ok(())
}

fn version(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn open_untrusted(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(Duration::from_secs(10))?;
    db.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA cell_size_check = ON; PRAGMA mmap_size = 0;")?;
    Ok(db)
}

