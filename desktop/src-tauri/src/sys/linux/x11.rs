//! 向 X 服务器询问前台窗口与空闲时间。只用到五个请求，因此直接按协议收发，不引入 Xlib：Xlib 的错误处理是全进程共用的，
//! 所询问的窗口恰好关闭时会使整个应用退出。只连接本机的套接字；Wayland 下问不到其他应用的窗口，不使用。

use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `DISPLAY` 中的编号；写明了主机的不在本机
pub fn display(name: &str) -> Option<u32> {
    let (host, rest) = name.rsplit_once(':')?;
    (host.is_empty() || host == "unix").then(|| rest.split('.').next()?.parse().ok()).flatten()
}

/// `.Xauthority` 中该显示的凭据：优先取主机名相符的
pub fn cookie(data: &[u8], host: &str, number: u32) -> Option<Vec<u8>> {
    const LOCAL: u16 = 256;
    const ANY: u16 = 65535;
    fn take<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
        let length = usize::from(u16::from_be_bytes([*rest.first()?, *rest.get(1)?]));
        let value = rest.get(2..2 + length)?;
        *rest = &rest[2 + length..];
        Some(value)
    }
    let (mut rest, mut best, number) = (data, None, number.to_string());
    while rest.len() > 2 {
        let family = u16::from_be_bytes([rest[0], rest[1]]);
        rest = &rest[2..];
        let Some((((address, display), name), value)) = take(&mut rest).zip(take(&mut rest)).zip(take(&mut rest)).zip(take(&mut rest)) else { break };
        if name != b"MIT-MAGIC-COOKIE-1" || !(display.is_empty() || display == number.as_bytes()) {
            continue;
        }
        if family == LOCAL && address == host.as_bytes() || family == ANY {
            return Some(value.to_vec());
        }
        best.get_or_insert_with(|| value.to_vec());
    }
    best
}

pub struct Client<S = UnixStream> {
    stream: S,
    root: u32,
}

fn broken() -> io::Error {
    ErrorKind::InvalidData.into()
}

fn u16_at(data: &[u8], at: usize) -> io::Result<u16> {
    Ok(u16::from_le_bytes(data.get(at..at + 2).ok_or_else(broken)?.try_into().map_err(|_| broken())?))
}

fn u32_at(data: &[u8], at: usize) -> io::Result<u32> {
    Ok(u32::from_le_bytes(data.get(at..at + 4).ok_or_else(broken)?.try_into().map_err(|_| broken())?))
}

/// 补足四字节
fn padded(text: &[u8]) -> Vec<u8> {
    let mut out = text.to_vec();
    out.resize(text.len().div_ceil(4) * 4, 0);
    out
}

impl Client {
    pub fn connect(name: &str, home: &Path, authority: Option<PathBuf>, host: &str) -> io::Result<Self> {
        let number = display(name).ok_or(ErrorKind::Unsupported)?;
        let stream = UnixStream::connect(format!("/tmp/.X11-unix/X{number}"))?;
        stream.set_read_timeout(Some(Duration::from_millis(500)))?;
        stream.set_write_timeout(Some(Duration::from_millis(500)))?;
        let cookie = fs::read(authority.unwrap_or_else(|| home.join(".Xauthority"))).ok().and_then(|data| cookie(&data, host, number));
        Client::open(stream, cookie.as_deref())
    }
}

impl<S: Read + Write> Client<S> {
    pub fn open(mut stream: S, cookie: Option<&[u8]>) -> io::Result<Self> {
        let (name, value) = cookie.map_or((&b""[..], &b""[..]), |value| (b"MIT-MAGIC-COOKIE-1", value));
        let mut request = vec![b'l', 0, 11, 0, 0, 0];
        request.extend((name.len() as u16).to_le_bytes());
        request.extend((value.len() as u16).to_le_bytes());
        request.extend([0, 0]);
        request.extend(padded(name));
        request.extend(padded(value));
        stream.write_all(&request)?;
        let mut head = [0; 8];
        stream.read_exact(&mut head)?;
        let mut body = vec![0; usize::from(u16_at(&head, 6)?) * 4];
        stream.read_exact(&mut body)?;
        // 0 为拒绝，2 为须另行认证
        if head[0] != 1 {
            return Err(ErrorKind::PermissionDenied.into());
        }
        // 固定的 32 字节之后为厂商名称与各像素格式，再后为各屏幕，屏幕的首项即根窗口
        let vendor = usize::from(u16_at(&body, 16)?).div_ceil(4) * 4;
        let formats = usize::from(*body.get(21).ok_or_else(broken)?) * 8;
        let root = u32_at(&body, 32 + vendor + formats)?;
        Ok(Client { stream, root })
    }

    /// 应答；对方报告的错误（如窗口已关闭）为 `None`
    fn ask(&mut self, request: &[u8]) -> io::Result<Option<Vec<u8>>> {
        self.stream.write_all(request)?;
        loop {
            let mut reply = vec![0; 32];
            self.stream.read_exact(&mut reply)?;
            match reply[0] {
                0 => return Ok(None),
                1 => {
                    let more = u32_at(&reply, 4)? as usize * 4;
                    if more > 1 << 20 {
                        return Err(broken());
                    }
                    reply.resize(32 + more, 0);
                    self.stream.read_exact(&mut reply[32..])?;
                    return Ok(Some(reply));
                }
                // 事件，与此无关
                _ => {}
            }
        }
    }

    /// InternAtom，只查找已有的；没有时为零
    fn atom(&mut self, name: &str) -> io::Result<u32> {
        let text = padded(name.as_bytes());
        let mut request = vec![16, 1];
        request.extend((2 + text.len() as u16 / 4).to_le_bytes());
        request.extend((name.len() as u16).to_le_bytes());
        request.extend([0, 0]);
        request.extend(text);
        self.ask(&request)?.map_or(Ok(0), |reply| u32_at(&reply, 8))
    }

    /// GetProperty，至多 4 KB
    fn property(&mut self, window: u32, name: u32) -> io::Result<Option<Vec<u8>>> {
        if name == 0 {
            return Ok(None);
        }
        let mut request = vec![20, 0, 6, 0];
        for value in [window, name, 0, 0, 1024] {
            request.extend(value.to_le_bytes());
        }
        let Some(reply) = self.ask(&request)? else { return Ok(None) };
        let length = u32_at(&reply, 16)? as usize * usize::from(reply[1]) / 8;
        Ok((length > 0).then(|| reply.get(32..32 + length).map(<[u8]>::to_vec)).flatten())
    }

    /// 前台窗口的类别（WM_CLASS 的两项）与进程号；没有前台窗口时为 `None`
    pub fn active(&mut self) -> io::Result<Option<(Vec<String>, Option<u32>)>> {
        const WM_CLASS: u32 = 67;
        let name = self.atom("_NET_ACTIVE_WINDOW")?;
        let window = self.property(self.root, name)?.map_or(Ok(0), |value| u32_at(&value, 0))?;
        if window == 0 {
            return Ok(None);
        }
        let class = self.property(window, WM_CLASS)?.unwrap_or_default();
        let class = class.split(|b| *b == 0).filter(|part| !part.is_empty()).map(|part| String::from_utf8_lossy(part).into_owned()).collect();
        let name = self.atom("_NET_WM_PID")?;
        let pid = self.property(window, name)?.and_then(|value| u32_at(&value, 0).ok());
        Ok(Some((class, pid)))
    }

    /// 没有键盘与鼠标操作已有多久；服务器没有 MIT-SCREEN-SAVER 时为 `None`
    pub fn idle(&mut self) -> io::Result<Option<Duration>> {
        const NAME: &[u8] = b"MIT-SCREEN-SAVER";
        let mut request = vec![98, 0];
        request.extend((2 + NAME.len() as u16 / 4).to_le_bytes());
        request.extend((NAME.len() as u16).to_le_bytes());
        request.extend([0, 0]);
        request.extend(NAME);
        let Some(reply) = self.ask(&request)?.filter(|reply| reply[8] == 1) else { return Ok(None) };
        let mut request = vec![reply[9], 1, 2, 0];
        request.extend(self.root.to_le_bytes());
        Ok(self.ask(&request)?.map(|reply| u32_at(&reply, 16)).transpose()?.map(|milliseconds| Duration::from_millis(milliseconds.into())))
    }
}
