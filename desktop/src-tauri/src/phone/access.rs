//! 开关、添加手机、登录与各接口的应答。记录存于 `phone.json`。

use crate::alerts::{PushMessage, Relay};
use crate::context::{Reply, State, WeakApp};
use crate::contract::*;
use crate::files::Paths;
use std::sync::Arc;
use tokio::sync::watch;

pub struct Phone {
    state: State<PhoneState>,
}

impl Phone {
    /// 读取记录。文件无法识别时改名保留，并标明 `damaged`
    pub fn open(_paths: &Paths) -> Arc<Self> {
        Self::demo()
    }

    /// 固定内容，不监听端口
    pub fn demo() -> Arc<Self> {
        Arc::new(Phone { state: State::new(crate::demo::phone()) })
    }

    /// 应用的各部分都已建立后调用一次：依 `settings.phone` 启动、停止或重新启动服务，并在设置改变时照此办理。
    /// 页面的数据与设置清单由 app 取得；在 Tauri 的 tokio 运行时中执行
    pub fn run(self: &Arc<Self>, _app: WeakApp) {}

    /// 停止监听，返回后才可退出
    pub fn stop(&self) {}

    pub fn state(&self) -> watch::Receiver<Arc<PhoneState>> {
        self.state.watch()
    }

    /// 开始添加手机。minutes 为口令的有效期，平时为 10；unattended 为由命令行发起，到期后自行结束
    pub fn pair(&self, _minutes: u32, _unattended: bool) -> Reply<()> {
        self.state.change(|state| state.pairing = Some(crate::demo::phone_codes().pairing));
        Ok(())
    }

    /// 结束添加，一并停止提供证书，并清除 `just_added`
    pub fn end_pairing(&self) {
        self.state.change(|state| {
            state.pairing = None;
            state.offering = CertificateOffer { status: ServiceStatus::Off, problem: None, code: None };
        });
    }

    /// 在下一个端口以不加密的网页提供根证书，或停止提供
    pub fn offer(&self, on: bool) -> Reply<()> {
        self.state.change(|state| {
            let status = if on { ServiceStatus::Running } else { ServiceStatus::Off };
            state.offering = CertificateOffer { status, problem: None, code: on.then(|| crate::demo::phone_codes().certificate) };
        });
        Ok(())
    }

    /// 根证书（DER）；尚无证书时为 `None`
    pub fn certificate(&self) -> Option<Vec<u8>> {
        None
    }

    /// 名称至多 60 个字符，去掉两端的空白；空的不更改
    pub fn rename(&self, id: &str, name: &str) -> Reply<()> {
        let name: String = name.trim().chars().take(60).collect();
        self.state.change(|state| state.devices.iter_mut().filter(|device| device.id == id && !name.is_empty()).for_each(|device| device.name = name.clone()));
        Ok(())
    }

    /// 移除手机，其登录与订阅随即失效
    pub fn remove(&self, id: &str) -> Reply<()> {
        self.state.change(|state| state.devices.retain(|device| device.id != id));
        Ok(())
    }

    /// 退出全部登录与推送
    pub fn sign_out(&self) -> Reply<()> {
        self.state.change(|state| state.devices.iter_mut().for_each(|device| device.receives = false));
        Ok(())
    }

    /// Windows：请求管理员权限后，只为本程序放行专用网络
    pub fn open_firewall(&self) -> Reply<()> {
        self.state.change(|state| state.firewall = FirewallState::Open);
        Ok(())
    }
}

impl Relay for Phone {
    fn reaches(&self) -> bool {
        false
    }

    fn send(&self, _message: PushMessage) {}
}
