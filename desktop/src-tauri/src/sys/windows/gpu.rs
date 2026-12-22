//! 各进程的 GPU 占用，取自系统的性能计数器（任务管理器所用的同一份）。由相邻两次采集之差得出，因此首次为空表。

use super::rules;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
};

struct Query {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

// SAFETY: PDH 的查询可在任何线程使用，只是不能同时使用；Meter 放在互斥锁中，因此同一时刻只有一个线程触及
unsafe impl Send for Query {}

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: 由 PdhOpenQueryW 得到，只在此处关闭一次；其中的计数器随之释放
        unsafe { PdhCloseQuery(self.query) };
    }
}

impl Query {
    fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: 指针指向可写的局部变量
        if unsafe { PdhOpenQueryW(None, 0, &mut query) } != 0 {
            return None;
        }
        let mut query = Query { query, counter: PDH_HCOUNTER::default() };
        // SAFETY: 查询有效；名称以零结尾，指针指向可写的字段
        (unsafe { PdhAddEnglishCounterW(query.query, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut query.counter) } == 0).then_some(query)
    }

    fn collect(&self) -> bool {
        // SAFETY: 查询有效；没有任何引擎时返回 PDH_NO_DATA
        unsafe { PdhCollectQueryData(self.query) == 0 }
    }

    fn engines(&self) -> Option<Vec<(String, f64)>> {
        let (mut size, mut count) = (0, 0);
        // SAFETY: 没有缓冲区，只用来取得所需的大小；数据在 collect 时已经取得，两次调用之间不会改变
        if unsafe { PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, None) } != PDH_MORE_DATA {
            return None;
        }
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        // SAFETY: 缓冲区可写且按 8 字节对齐，大小如实给出；成功后开头为 count 项，其中的名称指向同一缓冲区，以零结尾，读完之前缓冲区一直有效
        unsafe {
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
                return None;
            }
            let valid = std::slice::from_raw_parts(items, count as usize).iter().filter(|item| [PDH_CSTATUS_VALID_DATA, PDH_CSTATUS_NEW_DATA].contains(&item.FmtValue.CStatus));
            Some(valid.map(|item| (String::from_utf16_lossy(item.szName.as_wide()), item.FmtValue.Anonymous.doubleValue)).collect())
        }
    }
}

#[derive(Default)]
pub struct Meter {
    /// 外层为 `None` 时尚未打开；内层为 `None` 时本机没有此计数器
    query: Option<Option<Query>>,
    collected: Option<Instant>,
    last: HashMap<u32, f64>,
}

impl Meter {
    pub fn read(&mut self) -> Option<HashMap<u32, f64>> {
        let query = self.query.get_or_insert_with(Query::open).as_ref()?;
        // 间隔过短的结果不可信，沿用上次的
        if self.collected.is_some_and(|at| at.elapsed() < Duration::from_millis(250)) {
            return Some(self.last.clone());
        }
        // 没有任何引擎，如没有显卡的虚拟机
        if !query.collect() {
            self.collected = None;
            return None;
        }
        self.last = if self.collected.is_some() { query.engines().map(rules::busiest).unwrap_or_default() } else { HashMap::new() };
        self.collected = Some(Instant::now());
        Some(self.last.clone())
    }
}
