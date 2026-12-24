//! 取得清单与安装包。由 `ureq` 进行，与汇率、价格目录相同；不用插件自带的下载，它不限制大小，也不核对跳转之后的地址。

use super::manifest::{Offer, Source};
use super::record::Problem;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tauri::Url;
use ureq::ResponseExt;

/// 从更新服务器取得，写入 to，至多 limit 字节，边收边限制；each 得到已收到的字节数，返回假即作罢。会阻塞
pub fn get(source: &Source, url: &Url, limit: u64, total: Duration, to: &mut impl Write, each: impl FnMut(u64) -> bool) -> Result<(), Problem> {
    read(source.secure, |url| source.trusts(url), url, limit, total, to, each)
}

/// 何时同时从备用处下载：first 之后，照已有的速度还需 most 以上
#[derive(Clone, Copy, Debug)]
pub struct Patience {
    pub first: Duration,
    pub most: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Patience { first: Duration::from_secs(10), most: Duration::from_secs(60) }
    }
}

/// 核对下载所得的一份
type Check = Arc<dyn Fn(&PathBuf) -> Result<(), Problem> + Send + Sync>;

/// 隔多久看一次进度
const TICK: Duration = Duration::from_millis(200);

/// 下载安装包。先从更新服务器下载；过慢或失败时同时从备用处下载同一文件，先下载完并通过核对的为准，返回其所在。两处都失败时，报告前者的原因。
///
/// files 为两处各自写入的文件，已有的先删去；没有采用的在停下时删去。each 得到两处中较多的字节数，返回假即作罢。会阻塞
pub fn package(source: &Source, offer: &Offer, files: [PathBuf; 2], patience: Patience, check: Check, mut each: impl FnMut(u64) -> bool) -> Result<PathBuf, Problem> {
    // 时限随大小而定，每秒 10 KB 的网络也能下载完；没有进展的由各次读取的时限中断
    let (size, total) = (offer.size, Duration::from_secs(300 + offer.size / 10_000));
    // taken：已有一处通过核对，此后完成的不再采用
    let (received, stopped, taken) = (Arc::new([AtomicU64::new(0), AtomicU64::new(0)]), Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (done, results) = mpsc::channel();
    let start = |index: usize, url: Url| {
        let (source, file, check, received, stopped, taken, done) = (source.clone(), files[index].clone(), check.clone(), received.clone(), stopped.clone(), taken.clone(), done.clone());
        std::thread::spawn(move || {
            let trusts = |url: &Url| if index == 0 { source.trusts(url) } else { source.stores(url) };
            let result = create(&file).and_then(|mut to| {
                read(source.secure, trusts, &url, size, total, &mut to, |count| {
                    received[index].store(count, Relaxed);
                    !stopped.load(Relaxed)
                })
            });
            let result = result.and_then(|()| check(&file)).and_then(|()| if taken.swap(true, Relaxed) { Err(Problem::Busy) } else { Ok(()) });
            if result.is_err() {
                let _ = fs::remove_file(&file);
            }
            // 另一处已经完成时，无人接收
            let _ = done.send((index, result));
        });
    };
    let began = Instant::now();
    start(0, offer.url.clone());
    // 尚未启用的备用处；启用后没有
    let (mut mirror, mut running, mut reason) = (offer.mirror.clone(), 1, None);
    while running > 0 {
        let mut failed = false;
        match results.recv_timeout(TICK) {
            Ok((index, Ok(()))) => {
                stopped.store(true, Relaxed);
                return Ok(files[index].clone());
            }
            Ok((index, Err(problem))) => {
                (running, failed) = (running - 1, true);
                if index == 0 {
                    reason = Some(problem);
                }
                // 磁盘已满的，换一处也无济于事
                if problem == Problem::Disk {
                    (reason, mirror) = (Some(problem), None);
                    stopped.store(true, Relaxed);
                }
            }
            Err(_) => {}
        }
        let main = received[0].load(Relaxed);
        if !stopped.load(Relaxed) && !each(main.max(received[1].load(Relaxed))) {
            // 等两处都停下，再次下载时文件不会相互影响
            (reason, mirror) = (Some(Problem::Busy), None);
            stopped.store(true, Relaxed);
        }
        let elapsed = began.elapsed();
        let slow = || elapsed >= patience.first && (main == 0 || elapsed.as_secs_f64() * size.saturating_sub(main) as f64 / main as f64 > patience.most.as_secs_f64());
        if failed || mirror.is_some() && slow() {
            if let Some(url) = mirror.take() {
                log::info!("{}: {}", offer.url.path(), if failed { "failed, trying the mirror" } else { "slow, trying the mirror as well" });
                running += 1;
                start(1, url);
            }
        }
    }
    Err(reason.unwrap_or(Problem::Network))
}

/// 新建只有本人可读写的文件
fn create(path: &PathBuf) -> Result<fs::File, Problem> {
    let _ = fs::remove_file(path);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).map_err(|_| Problem::Disk)
}

/// trusts 核对地址，跳转之后的亦然
fn read(secure: bool, trusts: impl Fn(&Url) -> bool, url: &Url, limit: u64, total: Duration, to: &mut impl Write, mut each: impl FnMut(u64) -> bool) -> Result<(), Problem> {
    if !trusts(url) {
        return Err(Problem::Address);
    }
    let stall = Some(Duration::from_secs(30));
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(total))
        .timeout_resolve(stall)
        .timeout_connect(stall)
        .timeout_per_read(stall)
        .timeout_per_write(stall)
        .https_only(secure)
        .max_redirects(3)
        // 不写明版本与系统
        .user_agent("SessionsHelper")
        .accept_encoding("identity")
        .build();
    let mut response = ureq::Agent::new_with_config(config).get(url.as_str()).call().map_err(|error| {
        log::info!("{}: {}", url.path(), crate::usage::web::describe(error));
        Problem::Network
    })?;
    if !Url::parse(&response.get_uri().to_string()).is_ok_and(|url| trusts(&url)) {
        return Err(Problem::Address);
    }
    if response.status() != 200 {
        return Err(Problem::Network);
    }
    if response.body().content_length().is_some_and(|length| length > limit) {
        return Err(Problem::Package);
    }
    let (mut reader, mut buffer, mut received) = (response.body_mut().as_reader(), vec![0; 64 << 10], 0);
    loop {
        let count = reader.read(&mut buffer).map_err(|error| {
            log::info!("{}: {error}", url.path());
            if received > 0 { Problem::Interrupted } else { Problem::Network }
        })?;
        if count == 0 {
            return Ok(());
        }
        received += count as u64;
        if received > limit {
            return Err(Problem::Package);
        }
        to.write_all(&buffer[..count]).map_err(|_| Problem::Disk)?;
        if !each(received) {
            return Err(Problem::Busy);
        }
    }
}
