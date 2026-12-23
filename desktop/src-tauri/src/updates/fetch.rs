//! 取得清单与安装包。由 `ureq` 进行，与汇率、价格目录相同；不用插件自带的下载，它不限制大小，也不核对跳转之后的地址。

use super::manifest::Source;
use super::record::Problem;
use std::io::{Read, Write};
use std::time::Duration;
use tauri::Url;
use ureq::ResponseExt;

/// 写入 to，至多 limit 字节，边收边限制；each 得到已收到的字节数，返回假即作罢。会阻塞
pub fn get(source: &Source, url: &Url, limit: u64, total: Duration, to: &mut impl Write, mut each: impl FnMut(u64) -> bool) -> Result<(), Problem> {
    if !source.trusts(url) {
        return Err(Problem::Address);
    }
    let stall = Some(Duration::from_secs(30));
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(total))
        .timeout_resolve(stall)
        .timeout_connect(stall)
        .timeout_per_read(stall)
        .timeout_per_write(stall)
        .https_only(source.secure)
        .max_redirects(3)
        // 不写明版本与系统
        .user_agent("SessionsHelper")
        .accept_encoding("identity")
        .build();
    let mut response = ureq::Agent::new_with_config(config).get(url.as_str()).call().map_err(|error| {
        log::info!("{}: {}", url.path(), crate::usage::web::describe(error));
        Problem::Network
    })?;
    if !Url::parse(&response.get_uri().to_string()).is_ok_and(|url| source.trusts(&url)) {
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
