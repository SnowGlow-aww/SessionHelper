//! NVIDIA 显卡上各进程的占用。查询会唤醒已休眠的独立显卡，因此只在有进程打开着它时才载入 NVML，没有时即释放。

use super::proc::Nvidia;
use nvml_wrapper::error::NvmlError;
use nvml_wrapper::Nvml;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

#[derive(Default)]
pub struct Driver(Mutex<State>);

#[derive(Default)]
struct State {
    library: Option<Nvml>,
    /// 没有随驱动安装 NVML，或显卡不支持，不再尝试
    failed: bool,
    /// 各显卡最近一次样本的时刻
    seen: HashMap<u32, u64>,
}

impl Nvidia for Driver {
    fn present(&self) -> bool {
        !self.0.lock().unwrap().failed && Path::new("/proc/driver/nvidia/version").exists()
    }

    fn usage(&self, users: &HashSet<u32>) -> Option<HashMap<u32, f64>> {
        let mut state = self.0.lock().unwrap();
        if users.is_empty() {
            (state.library, state.seen) = (None, HashMap::new());
            return Some(HashMap::new());
        }
        if state.library.is_none() {
            state.library = Nvml::init().map_err(|error| log::info!("NVML: {error}")).ok();
        }
        let State { library, failed, seen } = &mut *state;
        let Some(library) = library else {
            *failed = true;
            return None;
        };
        let (mut result, mut supported) = (HashMap::new(), false);
        for index in 0..library.device_count().unwrap_or(0) {
            let Ok(device) = library.device_by_index(index) else { continue };
            // 首次没有起点，只记下时刻：驱动会一并给出此前较久的样本
            let last = seen.get(&index).copied();
            match device.process_utilization_stats(last) {
                Ok(samples) => {
                    supported = true;
                    for sample in &samples {
                        let newest = seen.entry(index).or_default();
                        *newest = (*newest).max(sample.timestamp);
                        if last.is_some() {
                            // 失去联系时会给出超过 100 的数
                            let busiest: &mut f64 = result.entry(sample.pid).or_default();
                            *busiest = busiest.max(f64::from(sample.sm_util.max(sample.enc_util).max(sample.dec_util).min(100)));
                        }
                    }
                    seen.entry(index).or_default();
                }
                // 这段时间内没有进程使用
                Err(NvmlError::NotFound) => {
                    supported = true;
                    seen.entry(index).or_default();
                }
                Err(_) => {}
            }
        }
        *failed = !supported;
        supported.then_some(result)
    }
}
