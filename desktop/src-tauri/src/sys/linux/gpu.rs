//! 各进程的 GPU 占用。Intel、AMD 等的驱动在 `/proc/<pid>/fdinfo` 中写明各客户使用各引擎的累计时间
//! （内核文档 `gpu/drm-usage-stats.rst`）；相邻两次之差除以间隔即为占用。

use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// 一个引擎的累计用量
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Busy {
    Nanoseconds(u64),
    /// 较新的 Intel 驱动（xe）以周期计：该客户所用的，与该引擎经过的
    Cycles(u64, u64),
}

/// 显卡的一个客户。一个进程可以有多个，同一客户也可能出现在多个描述符中
#[derive(Clone, Debug, PartialEq)]
pub struct Client {
    pub device: String,
    pub id: u64,
    /// 引擎名称、累计用量与同类引擎的数量
    pub engines: Vec<(String, Busy, u64)>,
}

/// 没有写明客户与引擎的（驱动不支持）为 `None`
pub fn client(text: &str) -> Option<Client> {
    let mut fields: HashMap<&str, &str> = HashMap::new();
    for line in text.lines().filter(|line| line.starts_with("drm-")) {
        if let Some((name, value)) = line.split_once(':') {
            fields.insert(name, value.trim());
        }
    }
    let whole = |value: &str| value.split_ascii_whitespace().next()?.parse::<u64>().ok();
    let mut engines = Vec::new();
    for (name, value) in &fields {
        let (engine, busy) = if let Some(engine) = name.strip_prefix("drm-engine-").filter(|engine| !engine.starts_with("capacity-")) {
            (engine, whole(value).map(Busy::Nanoseconds))
        } else if let Some(engine) = name.strip_prefix("drm-cycles-").filter(|engine| !fields.contains_key(format!("drm-engine-{engine}").as_str())) {
            let total = fields.get(format!("drm-total-cycles-{engine}").as_str()).and_then(|total| whole(total));
            (engine, whole(value).zip(total).map(|(busy, total)| Busy::Cycles(busy, total)))
        } else {
            continue;
        };
        if let Some(busy) = busy {
            let capacity = fields.get(format!("drm-engine-capacity-{engine}").as_str()).and_then(|count| whole(count)).unwrap_or(1).max(1);
            engines.push((engine.to_string(), busy, capacity));
        }
    }
    engines.sort_by(|a, b| a.0.cmp(&b.0));
    let device = fields.get("drm-pdev").or_else(|| fields.get("drm-driver")).unwrap_or(&"").to_string();
    Some(Client { device, id: whole(fields.get("drm-client-id")?)?, engines }).filter(|client| !client.engines.is_empty())
}

/// 一次读取的全部客户。共用的只计入先给出的进程
#[derive(Clone, Debug, Default)]
pub struct Readings {
    seen: HashSet<(String, u64)>,
    clients: Vec<(u32, Client)>,
}

impl Readings {
    pub fn add(&mut self, pid: u32, client: Client) {
        if self.seen.insert((client.device.clone(), client.id)) {
            self.clients.push((pid, client));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.clients.is_empty()
    }

    /// 与先前一次相比，各进程最忙的一类引擎的占用（百分比）
    pub fn since(&self, last: &Readings, elapsed: Duration) -> HashMap<u32, f64> {
        let before: HashMap<(&str, u64, &str), Busy> =
            last.clients.iter().flat_map(|(_, client)| client.engines.iter().map(|(engine, busy, _)| ((client.device.as_str(), client.id, engine.as_str()), *busy))).collect();
        let mut sums: HashMap<(u32, &str, &str), f64> = HashMap::new();
        for (pid, client) in &self.clients {
            for (engine, busy, capacity) in &client.engines {
                // 刚出现的客户，此前的用量不知发生在何时，下一次再计
                let share = match (busy, before.get(&(client.device.as_str(), client.id, engine.as_str()))) {
                    (Busy::Nanoseconds(now), Some(Busy::Nanoseconds(then))) => now.saturating_sub(*then) as f64 / elapsed.as_nanos().max(1) as f64,
                    (Busy::Cycles(now, total), Some(Busy::Cycles(then, before))) if total > before => now.saturating_sub(*then) as f64 / (total - before) as f64,
                    _ => 0.0,
                };
                *sums.entry((*pid, &client.device, engine)).or_default() += share * 100.0 / *capacity as f64;
            }
        }
        let mut result = HashMap::new();
        for ((pid, _, _), percent) in sums {
            let busiest: &mut f64 = result.entry(pid).or_default();
            *busiest = busiest.max(percent.min(100.0));
        }
        result
    }
}
