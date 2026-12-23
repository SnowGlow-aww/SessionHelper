use super::*;
use std::sync::atomic::AtomicU16;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 本机回环上的测试端口，依次取用，随进程不同；每次可用其后的两个
pub fn ports() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let start = 21_000 + (std::process::id() % 1000) as u16 * 30;
    loop {
        let port = start + NEXT.fetch_add(3, Ordering::Relaxed);
        if (port..port + 3).all(|port| std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()) {
            return port;
        }
    }
}

/// 依次发出各段，读到对方断开或不再有数据为止
async fn talk(port: u16, parts: &[&[u8]], pause: Duration) -> String {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
    stream.set_nodelay(true).unwrap();
    for part in parts {
        if stream.write_all(part).await.is_err() {
            break;
        }
        if !pause.is_zero() {
            tokio::time::sleep(pause).await;
        }
    }
    let (mut out, mut chunk) = (vec![], vec![0; 65_536]);
    while let Ok(Ok(count)) = timeout(Duration::from_millis(700), stream.read(&mut chunk)).await {
        if count == 0 {
            break;
        }
        out.extend(&chunk[..count]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn ask(port: u16, text: &str) -> String {
    talk(port, &[text.as_bytes()], Duration::ZERO).await
}

async fn echo() -> (Server, u16) {
    let port = ports();
    let handler: Handler = Arc::new(|request| {
        Box::pin(async move {
            if request.path == "/slow" {
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
            Response::new("text/plain", &[], format!("{} {} {}|", request.method, request.path, request.body.len()))
        })
    });
    (Server::start(Ipv4Addr::LOCALHOST, port, None, handler).await.unwrap(), port)
}

const GET: &str = "GET /a HTTP/1.1\r\nHost: x\r\n\r\n";

#[test]
fn only_private_addresses() {
    for address in ["192.168.3.4", "10.0.0.1", "172.31.0.1", "172.16.0.1", "169.254.9.9", "127.0.0.1"] { assert!(is_local(address.parse().unwrap()), "{address}"); }
    for address in ["172.32.0.1", "8.8.8.8", "100.64.0.1", "192.169.0.1", "0.0.0.0"] { assert!(!is_local(address.parse().unwrap()), "{address}"); }
}

#[tokio::test]
async fn requests_in_a_row_and_byte_by_byte() {
    let (_server, port) = echo().await;
    let all = format!("{GET}POST /b HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabcHEAD /c HTTP/1.1\r\nConnection: close\r\n\r\n");
    let answer = ask(port, &all).await;
    assert!(answer.contains("GET /a 0|") && answer.contains("POST /b 3|") && !answer.contains("HEAD /c") && answer.matches("200 OK").count() == 3, "{answer}");
    assert!(answer.ends_with("\r\n\r\n") && answer.contains("content-length: 10\r\n"), "HEAD 只给出长度：{answer}");
    let bytes: Vec<&[u8]> = GET.as_bytes().chunks(1).chain(b"GET /z HTTP/1.1\r\nConnection: close\r\n\r\n".chunks(40)).collect();
    let answer = talk(port, &bytes, Duration::from_micros(500)).await;
    assert!(answer.contains("GET /a 0|") && answer.contains("GET /z 0|"), "{answer}");
    let answer = ask(port, "GET /%E4%BC%9A%20a?x=%26&x=2 HTTP/1.0\r\n\r\n").await;
    assert!(answer.contains("GET /会 a 0|") && answer.contains("x-content-type-options: nosniff") && answer.contains("text/plain; charset=utf-8"), "{answer}");
}

#[tokio::test]
async fn unclear_requests_are_refused() {
    let (_server, port) = echo().await;
    let lines = "a: b\r\n".repeat(200);
    let long = "x".repeat(20_000);
    let cases: [(String, &str); 15] = [
        ("GET /a HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n".into(), "400"),
        ("GET /a HTTP/1.1\r\nHost: a\r\nHost: a\r\n\r\n".into(), "400"),
        ("POST /a HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n".into(), "411"),
        ("POST /a HTTP/1.1\r\nContent-Length: +5\r\n\r\n".into(), "400"),
        ("POST /a HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n".into(), "413"),
        ("POST /a HTTP/1.1\r\nContent-Length: 65537\r\n\r\n".into(), "413"),
        (format!("GET /{long} HTTP/1.1\r\n\r\n"), "431"),
        (format!("GET /a HTTP/1.1\r\nX: {long}\r\n\r\n"), "431"),
        (format!("GET / HTTP/1.1\r\n{lines}\r\n"), "431"),
        ("GET http://evil/ HTTP/1.1\r\n\r\n".into(), "400"),
        ("CONNECT evil:80 HTTP/1.1\r\n\r\n".into(), "400"),
        ("OPTIONS * HTTP/1.1\r\n\r\n".into(), "400"),
        ("DELETE /a HTTP/1.1\r\n\r\n".into(), "400"),
        ("GET /%zz HTTP/1.1\r\n\r\n".into(), "400"),
        ("GET /%ff HTTP/1.1\r\n\r\n".into(), "400"),
    ];
    for (request, status) in cases {
        let answer = ask(port, &request).await;
        assert!(answer.starts_with(&format!("HTTP/1.1 {status} ")) && !answer.contains("200 OK"), "{} → {answer}", &request[..request.len().min(60)]);
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    let latin = talk(port, &[b"GET /a HTTP/1.1\r\nX: \xe9\r\n\r\n"], Duration::ZERO).await;
    assert!(latin.starts_with("HTTP/1.1 400 "), "请求头不是有效的文字：{latin}");
    // 正文较请求头所写的长，其余作为下一个请求，同样须有效
    let answer = ask(port, "POST /a HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\nabcdef\r\n\r\n").await;
    assert!(answer.contains("POST /a 1|") && answer.matches("200 OK").count() == 1, "{answer}");
}

#[tokio::test]
async fn abandoned_requests_free_their_place() {
    let (_server, port) = echo().await;
    for _ in 0..MAXIMUM_PER_PEER {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
        stream.write_all(b"GET /slow HTTP/1.1\r\n\r\n").await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(ask(port, GET).await.contains("GET /a 0|"));
    // 空闲的占满之后，新的连接仍得到答复：浏览器取主屏幕图标时会另开一组连接
    tokio::time::sleep(Duration::from_secs(3)).await;
    let mut open = vec![];
    for _ in 0..MAXIMUM_PER_PEER {
        open.push(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    for _ in 0..3 {
        assert!(ask(port, GET).await.contains("GET /a 0|"));
    }
    // 都在处理请求时，不再接受同一地址的连接；断开一条后恢复
    drop(open);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let mut open = vec![];
    for _ in 0..MAXIMUM_PER_PEER {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
        stream.write_all(b"GET /slow HTTP/1.1\r\n\r\n").await.unwrap();
        open.push(stream);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(ask(port, GET).await, "");
    open.pop();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(ask(port, GET).await.contains("GET /a 0|"));
}

#[tokio::test]
async fn floods_are_limited() {
    let (_server, port) = echo().await;
    // 收到应答后再发下一个：一次发出的话，服务断开时尚未读取的请求会使对方收不全应答
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
    let (mut served, mut refused, mut chunk) = (0, false, vec![0; 65_536]);
    while served < 400 && !refused {
        stream.write_all(GET.as_bytes()).await.unwrap();
        let mut answer = String::new();
        while !answer.contains("GET /a 0|") && !refused {
            let count = timeout(Duration::from_secs(5), stream.read(&mut chunk)).await.expect("须有应答").unwrap();
            assert!(count > 0, "{answer}");
            answer.push_str(&String::from_utf8_lossy(&chunk[..count]));
            refused = answer.starts_with("HTTP/1.1 429 ");
        }
        served += usize::from(!refused);
    }
    assert!((100..260).contains(&served) && refused, "{served}");
}

#[tokio::test]
async fn stopping_frees_the_port() {
    let (server, port) = echo().await;
    let mut open = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
    open.write_all(GET.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(Server::start(Ipv4Addr::LOCALHOST, port, None, server.shared.handler.clone()).await.err().map(|error| error.kind()), Some(std::io::ErrorKind::AddrInUse));
    let handler = server.shared.handler.clone();
    server.stop().await;
    let mut rest = vec![];
    timeout(Duration::from_secs(1), open.read_to_end(&mut rest)).await.expect("停止后断开已有的连接").unwrap();
    let again = Server::start(Ipv4Addr::LOCALHOST, port, None, handler).await.unwrap();
    assert!(ask(port, GET).await.contains("GET /a 0|"));
    drop(again);
}

/// 各时限：首个字节、一个请求到齐、处理与闲置
#[tokio::test]
async fn slow_connections_are_cut() {
    let now = Instant::now();
    let link = Link { peer: Ipv4Addr::LOCALHOST, state: Mutex::new(Timing { phase: Phase::Quiet, since: now, deadline: now + FIRST }), closing: Notify::new() };
    let left = || held(&link.state).deadline.duration_since(now).as_secs_f64().round();
    assert_eq!(left(), 10.0, "没有发来任何内容");
    link.received();
    let deadline = held(&link.state).deadline;
    assert_eq!(left(), 40.0);
    tokio::time::sleep(Duration::from_millis(20)).await;
    link.received();
    link.sent();
    assert_eq!(held(&link.state).deadline, deadline, "逐字节拖延不能延长时限");
    link.enter(Phase::Working, PATIENCE);
    link.received();
    assert!(link.is_working() && left() == 30.0, "处理期间收到的内容不影响时限");
    link.enter(Phase::Quiet, IDLE);
    let before = held(&link.state).deadline;
    tokio::time::sleep(Duration::from_millis(20)).await;
    link.sent();
    assert!(held(&link.state).deadline > before, "应答全部发出后重新计时");
    // 时限延后的，到时再等；已到的随即结束
    link.enter(Phase::Quiet, Duration::from_millis(30));
    let later = async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        link.enter(Phase::Quiet, Duration::from_millis(80));
    };
    let start = Instant::now();
    tokio::join!(link.expired(), later);
    assert!(start.elapsed() >= Duration::from_millis(85));
}
