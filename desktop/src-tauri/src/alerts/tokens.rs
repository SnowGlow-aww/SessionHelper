//! 通知中一次性的 token：只存于内存，24 小时内有效。任何程序都能打开 `sessionshelper://`，因此其中不放进程号与链接。

use super::Meaning;
use crate::contract::Millis;
use ring::rand::{SecureRandom, SystemRandom};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

const LIFE: Millis = 24 * 3_600_000;
/// 同时保留的数量。每条通知至多三个，足够显示在通知中心里的
const CAPACITY: usize = 1024;

#[derive(Default)]
struct Table(HashMap<String, (Millis, Meaning)>);

impl Table {
    fn issue(&mut self, meaning: Meaning, now: Millis) -> String {
        self.0.retain(|_, (at, _)| (0..LIFE).contains(&(now - *at)));
        while self.0.len() >= CAPACITY {
            let Some(oldest) = self.0.iter().min_by_key(|(_, (at, _))| *at).map(|(token, _)| token.clone()) else { break };
            self.0.remove(&oldest);
        }
        let mut bytes = [0u8; 16];
        // 取不到随机数时不签发可以猜到的：该通知点按后只打开主窗口
        let secure = SystemRandom::new().fill(&mut bytes).is_ok();
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        if secure {
            self.0.insert(token.clone(), (now, meaning));
        }
        token
    }

    fn take(&mut self, token: &str, now: Millis) -> Option<Meaning> {
        self.0.remove(token).filter(|(at, _)| (0..LIFE).contains(&(now - at))).map(|(_, meaning)| meaning)
    }
}

static TABLE: LazyLock<Mutex<Table>> = LazyLock::new(Mutex::default);

/// 签发一个 token：随机的 128 位，以十六进制书写
pub fn issue(meaning: Meaning) -> String {
    TABLE.lock().unwrap().issue(meaning, crate::demo::now())
}

/// 每个只能用一次
pub fn take(token: &str) -> Option<Meaning> {
    TABLE.lock().unwrap().take(token, crate::demo::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_work_once_and_expire() {
        let mut table = Table::default();
        let link = |text: &str| Meaning::Link(text.into());
        let (one, two) = (table.issue(link("a"), 1000), table.issue(Meaning::Performance, 1000));
        assert!(one != two && one.len() == 32 && one.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(table.take(&one, 2000), Some(link("a")));
        assert_eq!(table.take(&one, 2000), None, "只能使用一次");
        assert_eq!(table.take(&two, 1000 + LIFE), None, "过期");
        assert_eq!(table.take("", 0), None);
        let first = table.issue(link("first"), 5000);
        (0..CAPACITY as i64).for_each(|index| drop(table.issue(link("more"), 5001 + index)));
        assert!(table.0.len() == CAPACITY && table.take(&first, 9000).is_none(), "过多时去掉最早的");
        table.issue(link("late"), 9000 + 2 * LIFE);
        assert_eq!(table.0.len(), 1, "过期的一并清除");
    }

    #[test]
    fn shared_table() {
        let token = issue(Meaning::Performance);
        assert_eq!((take(&token), take(&token)), (Some(Meaning::Performance), None));
    }
}
