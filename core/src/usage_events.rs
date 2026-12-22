//! 移植自 cc-switch（MIT）的 src-tauri/src/usage_events.rs。
//!
//! 上游在写入新记录后通知前端刷新；这里由调用方根据同步结果自行刷新，写入路径上的通知点
//! 保留下来只供单元测试计数，日后需要主动通知时也从这里接出。

pub fn notify_log_recorded() {
    #[cfg(test)]
    TEST_NOTIFY_COUNT.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
thread_local! {
    static TEST_NOTIFY_COUNT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_test_notify_count() -> u32 {
    TEST_NOTIFY_COUNT.with(|count| count.replace(0))
}
