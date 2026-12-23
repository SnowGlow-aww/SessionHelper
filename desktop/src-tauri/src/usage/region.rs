//! 一周从哪一天开始，决定按周分段的起点。原版取自系统日历；这里 Windows 读系统设置，其余系统由地区得出（CLDR）。

use chrono::Weekday;
use std::sync::LazyLock;

/// 本机的习惯。运行期间不变
pub fn first_weekday() -> Weekday {
    static FIRST: LazyLock<Weekday> = LazyLock::new(|| system().unwrap_or(Weekday::Mon));
    *FIRST
}

#[cfg(windows)]
fn system() -> Option<Weekday> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocaleInfoEx(name: *const u16, kind: u32, data: *mut u16, length: i32) -> i32;
    }
    /// 用户在“区域”中选定的一周的第一天，以一个数字表示：0 为星期一
    const LOCALE_IFIRSTDAYOFWEEK: u32 = 0x100C;
    let mut text = [0u16; 8];
    // SAFETY: 名称为空指针即当前用户的设置；缓冲区的长度如实给出。
    let length = unsafe { GetLocaleInfoEx(std::ptr::null(), LOCALE_IFIRSTDAYOFWEEK, text.as_mut_ptr(), text.len() as i32) };
    let digit = (length > 0).then(|| text[0].wrapping_sub(u16::from(b'0')) as u8)?;
    Weekday::try_from(digit).ok()
}

/// 与 C 的规则相同：LC_ALL、LC_TIME、LANG 中第一个不为空的
#[cfg(not(windows))]
fn system() -> Option<Weekday> {
    let locale = ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))?;
    territory(&locale).map(first_day)
}

/// en_US.UTF-8 → US。C 与 POSIX 没有地区
#[cfg(any(not(windows), test))]
fn territory(locale: &str) -> Option<&str> {
    let name = locale.split(['.', '@']).next()?;
    name.split(['_', '-']).skip(1).find(|part| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_uppercase()))
}

/// CLDR 的 weekData，与 macOS 的相同，只有中国大陆改为国家标准的星期一；没有列出的为星期一
#[cfg(any(not(windows), test))]
fn first_day(territory: &str) -> Weekday {
    const SUNDAY: &str = "AG AS BD BR BS BT BW BZ CA CO DM DO ET GT GU HK HN ID IL IN IS JM JO JP KE KH KR LA MH MM MO MT MX MZ NI NP PA PE PH PK PR PT PY SA SG SV TH TT TW UM US VE VI WS YE ZA ZW";
    const SATURDAY: &str = "AF BH DJ EG IQ IR KW LY OM QA SD SY";
    let listed = |list: &str| list.split(' ').any(|item| item == territory);
    match territory {
        "MV" => Weekday::Fri,
        _ if listed(SUNDAY) => Weekday::Sun,
        _ if listed(SATURDAY) => Weekday::Sat,
        _ => Weekday::Mon,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_start_as_in_the_region() {
        for (locale, day) in [
            ("en_US.UTF-8", Some(Weekday::Sun)), ("zh_CN.UTF-8", Some(Weekday::Mon)), ("ja_JP", Some(Weekday::Sun)), ("de_DE@euro", Some(Weekday::Mon)), ("zh-Hant-TW", Some(Weekday::Sun)),
            ("ar_EG.UTF-8", Some(Weekday::Sat)), ("dv_MV", Some(Weekday::Fri)), ("C.UTF-8", None), ("POSIX", None), ("en", None),
        ] {
            assert_eq!(territory(locale).map(first_day), day, "{locale}");
        }
    }
}
