//! 在局域网中应答本机的名称 `sessions-xxxx.local`。Windows 与 Linux 不一定有系统服务应答，主机名也可能含中文或更改，因此自行应答一个固定的名称。

use if_addrs::{IfAddr, Interface};
use mdns_sd::{DaemonEvent, IfKind, IfPredicate, RRType, ServiceDaemon, ServiceInfo};
use std::time::Duration;

/// 正在应答，丢弃即停止，并告知局域网此名称不再有效
pub struct Responder {
    daemon: ServiceDaemon,
    service: String,
}

/// 应答须依附于一项服务；只写明端口，不含设备名称等信息
const SERVICE: &str = "_sessionshelper._tcp.local.";

impl Responder {
    /// conflict 在发现重名时调用一次
    pub fn start(host: &str, port: u16, conflict: impl FnOnce() + Send + 'static) -> Result<Self, String> {
        Self::open(ServiceDaemon::new(), host, port, suitable, conflict).map_err(|error| error.to_string())
    }

    fn open(daemon: mdns_sd::Result<ServiceDaemon>, host: &str, port: u16, suitable: fn(&Interface) -> bool, conflict: impl FnOnce() + Send + 'static) -> mdns_sd::Result<Self> {
        let daemon = daemon?;
        daemon.disable_interface(IfKind::Predicate(IfPredicate::new(move |interface| !suitable(interface))))?;
        let label = host.strip_suffix(".local").unwrap_or(host);
        // 地址随网络的变化自动更新
        let service = ServiceInfo::new(SERVICE, label, &format!("{label}.local."), "", port, None)?.enable_addr_auto();
        let events = daemon.monitor()?;
        let name = service.get_fullname().to_string();
        daemon.register(service)?;
        let watching = std::thread::Builder::new().name("mdns-names".into()).spawn(move || {
            // 停止应答后通道关闭，线程随之结束
            while let Ok(event) = events.recv() {
                match event {
                    DaemonEvent::NameChange(change) if [RRType::A, RRType::AAAA].contains(&change.rr_type) => return conflict(),
                    DaemonEvent::Error(error) => log::warn!("mDNS: {error}"),
                    _ => {}
                }
            }
        });
        if let Err(error) = watching {
            log::warn!("mDNS: {error}");
        }
        Ok(Responder { daemon, service: name })
    }
}

impl Responder {
    /// 等到已告知局域网，用于退出之前；至多 0.2 秒
    pub fn stop(self) {
        if let Ok(done) = self.daemon.unregister(&self.service) {
            let _ = done.recv_timeout(Duration::from_millis(200));
        }
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.service);
        let _ = self.daemon.shutdown();
    }
}

/// 只在手机能够到达的网卡上应答：私有网段的 IPv4，不含虚拟网卡与专用网。在虚拟网卡上应答会给出手机到不了的地址
fn suitable(interface: &Interface) -> bool {
    let IfAddr::V4(address) = &interface.addr else { return false };
    !address.ip.is_loopback() && !interface.is_p2p && super::server::is_local(address.ip) && !is_virtual(&interface.name)
}

fn is_virtual(name: &str) -> bool {
    let name = name.to_lowercase();
    // Linux 以开头辨认；br- 为 Docker 的网桥，用户自建的 br0 不在其中
    let starts = ["docker", "br-", "veth", "virbr", "vmnet", "vboxnet", "lxc", "lxd", "podman", "cni", "flannel", "tun", "tap", "wg", "tailscale", "zt", "utun"];
    // Windows 的名称供人阅读，如 vEthernet (WSL)
    let contains = ["vethernet", "vmware", "virtualbox", "hyper-v", "wsl", "tailscale", "zerotier", "wireguard", "loopback"];
    starts.iter().any(|text| name.starts_with(text)) || contains.iter().any(|text| name.contains(text))
}

/// 首次开启时生成，存入 `phone.json`，此后不变：通行密钥与证书都绑定名称
pub fn new_host() -> String {
    format!("sessions-{}.local", &uuid::Uuid::new_v4().simple().to_string()[..4])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_interfaces_are_left_out() {
        for name in ["docker0", "br-3f2a91c0d1e2", "vethb1", "virbr0", "tailscale0", "wg0", "vEthernet (WSL (Hyper-V firewall))", "vEthernet (Default Switch)", "VMware Network Adapter VMnet8", "Loopback Pseudo-Interface 1"] {
            assert!(is_virtual(name), "{name}");
        }
        for name in ["eth0", "enp3s0", "wlan0", "wlp2s0", "br0", "Wi-Fi", "Ethernet", "以太网", "WLAN", "en0"] {
            assert!(!is_virtual(name), "{name}");
        }
    }

    #[test]
    fn hosts_are_generated() {
        let host = new_host();
        assert!(host.len() == "sessions-4f2a.local".len() && host.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-.".contains(&byte)), "{host}");
    }

    /// 只在回环上、以另一端口应答，由测试自行发出询问。macOS 的防火墙会为监听询问用户，因此只在 CI 的两个系统上运行
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_name_is_answered() {
        use std::net::UdpSocket;
        let port = 20_000 + (std::process::id() % 20_000) as u16;
        let loopback = |interface: &Interface| interface.is_loopback() && interface.ip().is_ipv4();
        let _responder = Responder::open(ServiceDaemon::new_with_port(port), "sessions-0a1b.local", 8443, loopback, || ()).unwrap();
        // 类型 A 的一个问题；端口不同，应答直接发回
        let mut question = vec![0, 7, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in ["sessions-0a1b", "local"] {
            question.push(label.len() as u8);
            question.extend(label.as_bytes());
        }
        question.extend([0, 0, 1, 0, 1]);
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let mut buffer = [0; 1500];
        let found = (0..20).any(|_| {
            socket.send_to(&question, ("127.0.0.1", port)).unwrap();
            socket.recv(&mut buffer).is_ok_and(|length| buffer[..length].windows(6).any(|bytes| bytes == [0, 4, 127, 0, 0, 1]))
        });
        assert!(found);
    }
}
