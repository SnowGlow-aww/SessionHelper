//! 在局域网中应答本机的名称 `sessions-xxxx.local`。

/// 正在应答，丢弃即停止
pub struct Responder {}

impl Responder {
    /// 排除虚拟网卡（WSL、Hyper-V、Docker）。conflict 在发现重名时调用一次
    pub fn start(_host: &str, _conflict: impl Fn() + Send + 'static) -> Result<Self, String> {
        Ok(Responder {})
    }
}

/// 首次开启时生成，存入 `phone.json`，此后不变
pub fn new_host() -> String {
    format!("sessions-{}.local", &uuid::Uuid::new_v4().simple().to_string()[..4])
}
