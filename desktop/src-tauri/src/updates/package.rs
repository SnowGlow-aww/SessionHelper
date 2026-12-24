//! 安装包的种类，与各自的安装。插件用于核对 minisign 签名、启动 Windows 的安装程序与 `dpkg`，不联网；AppImage 由 [`place`] 替换。

use super::manifest::{Offer, Source};
use super::record::Problem;
use crate::contract::UpdateWay;
use serde_json::json;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::utils::config::BundleType;
use tauri::{AppHandle, Runtime};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 只为当前用户安装，不需要管理员权限
    Nsis,
    /// 为全部用户安装，由系统请求管理员权限
    Msi,
    /// 单个文件，直接替换
    AppImage,
    /// 由 dpkg 安装，须有管理员权限
    Deb,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Nsis, Kind::Msi, Kind::AppImage, Kind::Deb];

    /// 本应用以何种方式安装，由打包工具写入可执行文件。从源码运行的、以其他方式打包的没有
    pub fn installed() -> Option<Self> {
        match tauri::utils::platform::bundle_type()? {
            BundleType::Nsis => Some(Kind::Nsis),
            BundleType::Msi => Some(Kind::Msi),
            BundleType::AppImage => Some(Kind::AppImage),
            BundleType::Deb => Some(Kind::Deb),
            _ => None,
        }
    }

    /// 平台键的后缀，与插件相同
    pub fn name(self) -> &'static str {
        ["nsis", "msi", "appimage", "deb"][self as usize]
    }

    /// 文件的名称是否为这一种
    pub fn fits(self, path: &str) -> bool {
        let extension = Path::new(path).extension().and_then(|text| text.to_str()).unwrap_or_default();
        extension.eq_ignore_ascii_case(["exe", "msi", "AppImage", "deb"][self as usize])
    }

    /// 文件的开头是否为这一种
    pub fn begins(self, data: &[u8]) -> bool {
        match self {
            Kind::Nsis => data.starts_with(b"MZ"),
            Kind::Msi => data.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"),
            Kind::AppImage => data.starts_with(b"\x7fELF") && data.get(8..11) == Some(b"AI\x02"),
            Kind::Deb => data.starts_with(b"!<arch>\ndebian"),
        }
    }

    /// 安装后的程序，更新之后由此启动
    pub fn program(self) -> Option<PathBuf> {
        match self {
            Kind::AppImage => app_image(),
            _ => std::env::current_exe().ok(),
        }
    }

    /// 安装程序至多用时多久。其间由它启动新版本，守护进程不介入；Linux 上没有安装程序，由守护进程启动
    pub fn wait(self) -> Duration {
        Duration::from_secs(match self {
            Kind::Nsis => 180,
            // 含等候用户授权的时间
            Kind::Msi => 300,
            Kind::AppImage | Kind::Deb => 0,
        })
    }
}

/// 只能到下载页取得安装包
pub fn manual(way: UpdateWay) -> bool {
    matches!(way, UpdateWay::Locked | UpdateWay::Unknown)
}

/// 本机能怎样更新
pub fn way(kind: Option<Kind>) -> UpdateWay {
    match kind {
        Some(Kind::Nsis) => UpdateWay::Quiet,
        Some(Kind::Msi | Kind::Deb) => UpdateWay::Asks,
        Some(Kind::AppImage) => match app_image() {
            Some(path) if writable(&path) && path.parent().is_some_and(writable) => UpdateWay::Quiet,
            Some(_) => UpdateWay::Locked,
            None => UpdateWay::Unknown,
        },
        None => UpdateWay::Unknown,
    }
}

/// 本次运行的 AppImage 文件。`APPIMAGE` 可能是由另一个 AppImage 启动时继承来的，因此须确在运行环境所建立的文件夹之中
fn app_image() -> Option<PathBuf> {
    let (file, folder) = (PathBuf::from(std::env::var_os("APPIMAGE")?), PathBuf::from(std::env::var_os("APPDIR")?));
    within(&folder, &std::env::current_exe().ok()?).then_some(file).filter(|file| file.is_absolute() && file.is_file())
}

/// 运行环境挂载为 `.mount_…`，没有 FUSE 时解开到 `appimage_extracted_…`
fn within(folder: &Path, program: &Path) -> bool {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    (name.starts_with(".mount_") || name.starts_with("appimage_extracted_")) && program.starts_with(folder)
}

#[cfg(target_os = "linux")]
fn writable(path: &Path) -> bool {
    rustix::fs::access(path, rustix::fs::Access::WRITE_OK).is_ok()
}

#[cfg(not(target_os = "linux"))]
fn writable(_path: &Path) -> bool {
    false
}

/// 插件的设定。安装时是否显示窗口因安装包而异，因此在启动时写入，不在 `tauri.conf.json` 中
pub fn configure(config: &mut tauri::Config) {
    // .msi 须显示进度，系统才会请求授权；.exe 不显示任何窗口
    let mode = if Kind::installed() == Some(Kind::Msi) { "passive" } else { "quiet" };
    config.plugins.0.insert("updater".into(), json!({ "pubkey": Source::released().minisign, "windows": { "installMode": mode } }));
}

/// 传给 Windows 安装程序的参数：装好后启动新版本，background 为不打开窗口。插件会附上本次启动时的参数，其中可能是通知的链接，因此另行写明
fn arguments(kind: Kind, background: bool) -> Vec<&'static str> {
    match (kind, background) {
        (Kind::Nsis, true) => vec!["/R", "/ARGS", "--background"],
        (Kind::Nsis, false) => vec!["/R"],
        (Kind::Msi, true) => vec!["AUTOLAUNCHAPP=True", "LAUNCHAPPARGS=\"--background\""],
        (Kind::Msi, false) => vec!["AUTOLAUNCHAPP=True"],
        _ => vec![],
    }
}

/// 取得插件的安装对象，并核对签名。由保存的清单取得的更新，插件另要求签名中写明同一版本（`tauri signer sign --app-version`）。
/// leaving 在 Windows 上安装程序启动之前执行，其后本进程随即退出
pub fn prepare<R: Runtime>(handle: &AppHandle<R>, source: &Source, kind: Kind, offer: &Offer, data: &[u8], background: bool, leaving: impl Fn() + Send + Sync + 'static) -> Result<Update, Problem> {
    let release = json!({ "version": offer.version, "platforms": { &offer.key: { "url": offer.url, "signature": offer.signature } } });
    let builder = handle.updater_builder().target(&offer.key).pubkey(&source.minisign).restart_after_install(false).installer_args(arguments(kind, background)).on_before_exit(leaving);
    // 插件要求写明地址，但由此取得的更新不经由它联网
    let address = Source::released().manifest.parse().map_err(|_| Problem::Address)?;
    let update = builder.endpoints(vec![address]).and_then(|builder| builder.build()).and_then(|updater| updater.restore_update(release)).map_err(problem)?;
    let update = update.ok_or(Problem::Contents)?;
    update.verify(data).map_err(problem)?;
    Ok(update)
}

pub fn problem(error: Error) -> Problem {
    log::warn!("{}", describe(&error));
    match error {
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) | Error::MissingSignedVersion | Error::SignedVersionMismatch { .. } => Problem::Signature,
        Error::AuthenticationFailed | Error::DebInstallFailed | Error::PackageInstallFailed => Problem::Denied,
        Error::InvalidUpdaterFormat | Error::BinaryNotFoundInArchive | Error::Semver(_) | Error::Serialization(_) => Problem::Contents,
        Error::TempDirNotFound => Problem::Disk,
        Error::Io(error) => denied(&error),
        _ => Problem::Place,
    }
}

/// 写入日志的原因。插件给出的可能含有临时文件夹的位置，其中有用户名，因此只写种类与系统的编号
fn describe(error: &Error) -> String {
    match error {
        Error::Io(error) => format!("{:?} {}", error.kind(), error.raw_os_error().map(|code| code.to_string()).unwrap_or_default()).trim_end().into(),
        Error::PreviousAppNotRestored(_) => "PreviousAppNotRestored".into(),
        error => error.to_string(),
    }
}

/// 不能写入的原因：磁盘已满等，或不允许
pub fn denied(error: &std::io::Error) -> Problem {
    if matches!(error.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::FileTooLarge) { Problem::Disk } else { Problem::Place }
}

fn beside(program: &Path, suffix: &str) -> PathBuf {
    let mut name = program.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    program.with_file_name(name)
}

/// 换入程序，权限与原来的相同。先写在旁边并落盘，再改名，因此无论在哪一步中断或断电，原处总有完整的一份，或旧或新。
/// ready 在改名之前询问，为假时作罢；返回是否已换入
pub fn place(program: &Path, from: &mut impl Read, ready: impl FnOnce() -> bool) -> std::io::Result<bool> {
    let partial = beside(program, ".partial");
    let _ = fs::remove_file(&partial);
    let placed = write(program, &partial, from).and_then(|()| if ready() { exchange(&partial, program).map(|()| true) } else { Ok(false) });
    if !matches!(placed, Ok(true)) {
        let _ = fs::remove_file(&partial);
    }
    placed
}

fn write(program: &Path, partial: &Path, from: &mut impl Read) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o700);
    let mut file = options.open(partial)?;
    std::io::copy(from, &mut file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(program).map_or(0o755, |about| about.permissions().mode());
        file.set_permissions(fs::Permissions::from_mode(mode & 0o777 | 0o500))?;
    }
    let _ = program;
    file.sync_all()
}

fn exchange(partial: &Path, program: &Path) -> std::io::Result<()> {
    // Windows 上正在运行的程序可以改名，不能覆盖
    crate::files::rename(partial, program).or_else(|error| if cfg!(windows) { step_aside(partial, program) } else { Err(error) })?;
    // 改名同样须落盘
    #[cfg(unix)]
    if let Some(folder) = program.parent() {
        let _ = fs::File::open(folder).and_then(|folder| folder.sync_all());
    }
    Ok(())
}

fn step_aside(partial: &Path, program: &Path) -> std::io::Result<()> {
    let old = beside(program, ".old");
    let _ = fs::remove_file(&old);
    fs::rename(program, &old)?;
    fs::rename(partial, program).inspect_err(|_| drop(fs::rename(&old, program)))?;
    let _ = fs::remove_file(&old);
    Ok(())
}

/// 删去更新中断或替换之后留下的文件
pub fn sweep(kind: Option<Kind>) {
    if let Some(program) = kind.and_then(Kind::program) {
        for suffix in [".partial", ".old"] {
            let _ = fs::remove_file(beside(&program, suffix));
        }
    }
    // 插件把安装程序写入系统的临时文件夹，启动之后本进程随即退出，没有机会删除
    if cfg!(windows) {
        for entry in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("Sessions Helper-") && name.contains("-updater-") {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{fetch, manifest};

    #[test]
    fn installers_start_the_app_again() {
        assert_eq!(arguments(Kind::Nsis, true).join(" "), "/R /ARGS --background");
        assert_eq!(arguments(Kind::Msi, false), ["AUTOLAUNCHAPP=True"]);
        assert!(arguments(Kind::AppImage, true).is_empty());
    }

    #[test]
    fn another_app_image_is_left_alone() {
        let program = Path::new("/tmp/.mount_SessioAbCdEf/usr/bin/sessions-helper");
        assert!(within(Path::new("/tmp/.mount_SessioAbCdEf"), program));
        assert!(within(Path::new("/tmp/appimage_extracted_0123"), Path::new("/tmp/appimage_extracted_0123/usr/bin/sessions-helper")));
        // 由另一个 AppImage 中的终端启动
        assert!(!within(Path::new("/tmp/.mount_TermAbCdEf"), program));
        assert!(!within(Path::new("/home/x/squashfs-root"), Path::new("/home/x/squashfs-root/usr/bin/sessions-helper")));
    }

    #[test]
    fn packages_are_recognised() {
        assert!(Kind::Nsis.fits("/web/files/Sessions%20Helper_0.2.1_x64-setup.exe") && Kind::AppImage.fits("/a.AppImage") && !Kind::Msi.fits("/a.exe") && !Kind::Deb.fits("/deb"));
        assert!(Kind::AppImage.begins(b"\x7fELF\x02\x01\x01\x00AI\x02\x00") && !Kind::AppImage.begins(b"\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00") && !Kind::AppImage.begins(b"\x7fELF"));
        assert!(Kind::Deb.begins(b"!<arch>\ndebian-binary") && !Kind::Nsis.begins(b"<!DOCTYPE html>"));
    }

    /// 由 Tauri 命令行以临时的密钥签出，与发布所用的无关：内容为 `MZ setup`，前者写明版本 99.0.0，后者没有写明
    const PUBLIC: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDlDOTE0Q0Q2RjExQzJBMzgKUldRNEtoengxa3lSbkZLdnpXSEU4YjFMdFFLbzBrbjZOUG43a3l2UVRVRFFrTkZsVGd0Mmsyc0oK";
    const SIGNED: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVRNEtoengxa3lSbk5GVzVOME1zbWpYM0UyRlQvYXRTcnF2WEJFeGh6Q2RnbkNaQi9taWJNb0Y4VGlkQXNCTm4weUxtbTZvaFlrZGtrcWVqUlhlTzF0bHBIZUFDQklPSWdzPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4MDE0NjMzCWZpbGU6c2V0dXAuZXhlCXZlcnNpb246OTkuMC4wCi83dlNXMUJyVDRQUmhsSjNrS01yUlpNTzlwVTJOclBlQjBJRDlhVzhqWndJQmNCL0R5bkZFTk1BMnNicnRORXhZMEtpZ2FvUDhiMkdOZjhtallDd0FRPT0K";
    const UNBOUND: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVRNEtoengxa3lSbkp5THBNcWJuK25idENpYStmT1p5cEFTb2xwVkgwemZVRmhvTW10bS9YQXVndXlIMUJtY2wwWHFsdXl1N2NjVTJwZE0vLzRRWThnd3c4ZEt1bDlZU1FnPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4MDE0NjMzCWZpbGU6c2V0dXAuZXhlCmlpamFkd2U5aENGa3ZPanR0bk8vWVMrcTFvUm4yTjhRSTlkbmZ0L1Vhd3UyRUt0UUNRODkzZnJkUWJVM1NYKzBwMkRHcTFFSFg5elI1YkZsWFA5N0NnPT0K";

    /// 签名由插件核对：内容、公钥与所签的版本都须相符。发布的安装包因此须以 `--app-version` 签名
    #[test]
    fn the_plugin_checks_signatures() {
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        configure(context.config_mut());
        let app = tauri::test::mock_builder().plugin(tauri_plugin_updater::Builder::new().build()).build(context).unwrap();
        let source = Source { minisign: PUBLIC.into(), ..Source::released() };
        let offer = Offer { version: "99.0.0".into(), key: "windows-x86_64-nsis".into(), url: "https://sakimizuki.accr.cc/a.exe".parse().unwrap(), mirror: None, size: 8, sha256: String::new(), signature: SIGNED.into(), date: None, changes: Default::default() };
        let check = |source: &Source, offer: &Offer, data: &[u8]| prepare(app.handle(), source, Kind::Nsis, offer, data, true, || ()).map(|update| update.version);
        assert_eq!(check(&source, &offer, b"MZ setup"), Ok("99.0.0".into()));
        assert_eq!(check(&source, &offer, b"MZ sETup"), Err(Problem::Signature));
        assert_eq!(check(&Source::released(), &offer, b"MZ setup"), Err(Problem::Signature));
        assert_eq!(check(&source, &Offer { version: "99.0.1".into(), ..offer.clone() }, b"MZ setup"), Err(Problem::Signature), "旧的安装包冒充新版本");
        assert_eq!(check(&source, &Offer { signature: UNBOUND.into(), ..offer.clone() }, b"MZ setup"), Err(Problem::Signature), "没有写明版本");
        assert_eq!(check(&source, &Offer { version: "0.0.1".into(), ..offer }, b"MZ setup"), Err(Problem::Contents), "插件同样只接受更高的版本");
    }

    /// 发布时以实际的清单与安装包运行：`RELEASED=<网页的输出文件夹> cargo test --lib released_packages -- --ignored`；没有给出文件夹的从公开的地址取得
    #[test]
    #[ignore = "须有发布的清单与安装包"]
    fn released_packages_are_accepted() {
        // 应用在启动时设定（lib.rs）
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (source, folder) = (Source::released(), std::env::var_os("RELEASED").map(PathBuf::from));
        let given = |url: &tauri::Url| folder.as_ref().map(|folder| fs::read(folder.join(url.path().strip_prefix("/web/").unwrap())).unwrap());
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        configure(context.config_mut());
        let app = tauri::test::mock_builder().plugin(tauri_plugin_updater::Builder::new().build()).build(context).unwrap();
        let address = source.manifest.parse().unwrap();
        let feed = given(&address).unwrap_or_else(|| {
            let mut data = Vec::new();
            fetch::get(&source, &address, manifest::MAXIMUM_MANIFEST, Duration::from_secs(60), &mut data, |_| true).unwrap();
            data
        });
        for kind in Kind::ALL {
            let platform = if matches!(kind, Kind::Nsis | Kind::Msi) { "windows-x86_64" } else { "linux-x86_64" };
            let offer = manifest::read(&feed, &source, "0.1.0", platform, Some(kind)).unwrap().unwrap();
            // 与应用相同，过慢时同时从备用处下载
            let data = given(&offer.url).unwrap_or_else(|| {
                let (folder, known) = (self::folder(), offer.clone());
                let check = move |file: &PathBuf| manifest::verify(&known, kind, &fs::read(file).unwrap());
                let file = fetch::package(&source, &offer, ["a", "b"].map(|name| folder.join(name)), Default::default(), std::sync::Arc::new(check), |_| true).unwrap();
                println!("取自{}", if file.ends_with("a") { "更新服务器" } else { "备用处" });
                let data = fs::read(file).unwrap();
                let _ = fs::remove_dir_all(folder);
                data
            });
            assert_eq!((offer.key.as_str(), manifest::verify(&offer, kind, &data)), (format!("{platform}-{}", kind.name()).as_str(), Ok(())));
            assert_eq!(prepare(app.handle(), &source, kind, &offer, &data, true, || ()).map(|update| update.version), Ok(offer.version.clone()));
            println!("{} {}：{} 字节，{:?}", offer.key, offer.version, data.len(), offer.changes);
        }
    }

    fn folder() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("sessions-helper-package-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        folder
    }

    /// 改名之前原处是完整的旧文件，之后是完整的新文件；没有只写了一半的时候
    #[test]
    fn programs_are_replaced_whole() {
        let folder = folder();
        let (program, partial) = (folder.join("应用.AppImage"), folder.join("应用.AppImage.partial"));
        fs::write(&program, "旧").unwrap();
        #[cfg(unix)]
        fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        // 上次中断时留下的
        fs::write(&partial, "一半").unwrap();
        let read = |path: &Path| fs::read_to_string(path).unwrap();
        let placed = place(&program, &mut "新的内容".as_bytes(), || {
            assert_eq!((read(&program), read(&partial)), ("旧".into(), "新的内容".into()));
            false
        });
        assert_eq!((placed.unwrap(), read(&program), partial.exists()), (false, "旧".into(), false));
        assert!(place(&program, &mut "新的内容".as_bytes(), || true).unwrap());
        assert_eq!((read(&program), fs::read_dir(&folder).unwrap().count()), ("新的内容".into(), 1));
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&program).unwrap().permissions()) & 0o777, 0o755);

        // 读取中途失败的，原处不变
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(ErrorKind::StorageFull.into())
            }
        }
        assert_eq!(place(&program, &mut "一".as_bytes().chain(Broken), || true).map_err(|error| denied(&error)), Err(Problem::Disk));
        assert_eq!((read(&program), partial.exists()), ("新的内容".into(), false));

        // Windows 上程序仍在运行、不能覆盖时的途径
        fs::write(&partial, "再新").unwrap();
        step_aside(&partial, &program).unwrap();
        assert_eq!((read(&program), fs::read_dir(&folder).unwrap().count()), ("再新".into(), 1));
        assert!(step_aside(&partial, &program).is_err());
        assert_eq!(read(&program), "再新", "没有换入的，放回原来的");
        fs::remove_dir_all(folder).unwrap();
    }

    /// 日志供用户附在问题报告中，不可含有个人的位置
    #[test]
    fn reasons_carry_no_paths() {
        let given = std::io::Error::new(ErrorKind::NotFound, r#"No such file or directory (os error 2) at path "C:\Users\zhangsan\AppData\Local\Temp\Sessions Helper-0.2.1-updater-MsSDWX""#);
        assert_eq!(describe(&Error::Io(given)), "NotFound");
        assert_eq!(describe(&Error::Io(std::io::Error::from_raw_os_error(2))), "NotFound 2");
        assert!(!describe(&Error::PreviousAppNotRestored("/home/zhangsan/app".into())).contains("zhangsan"));
        assert_eq!(problem(Error::Io(ErrorKind::StorageFull.into())), Problem::Disk);
    }

    /// 从源码运行的没有安装方式，只到下载页取得
    #[test]
    fn unknown_installs_are_manual() {
        assert_eq!(way(Kind::installed()), UpdateWay::Unknown);
        assert!(manual(UpdateWay::Unknown) && manual(UpdateWay::Locked) && !manual(UpdateWay::Asks) && !manual(UpdateWay::Quiet));
    }
}
