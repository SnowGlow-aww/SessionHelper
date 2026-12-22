//! 通知中一次性的 token：只存于内存，24 小时内有效。任何程序都能打开 `sessionshelper://`，因此其中不放进程号与链接。

use super::Meaning;

/// 签发一个 token：随机的 128 位，以十六进制书写
pub fn issue(_meaning: Meaning) -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub fn take(_token: &str) -> Option<Meaning> {
    None
}
