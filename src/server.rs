//! Máy chủ HTTP nhỏ trong mạng nội bộ: trả trang xem và dòng hình tiếng cho máy thu có đúng mã.

use crate::hub::Hub;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 8720;
const PAGE: &str = include_str!("xem.html");
const MAX_CONNECTIONS: usize = 32;
const MAX_WRONG: u32 = 5;
const LOCK: Duration = Duration::from_secs(30);

pub struct Server {
    pub hub: Arc<Hub>,
    pin: Mutex<String>,
    wrong: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    open: AtomicUsize,
}

pub fn new_pin() -> String {
    use std::hash::{BuildHasher, Hasher};
    // Khóa của RandomState lấy từ bộ sinh số ngẫu nhiên của hệ điều hành.
    format!("{:06}", std::collections::hash_map::RandomState::new().build_hasher().finish() % 1_000_000)
}

pub fn valid_pin(s: &str) -> bool {
    s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_local(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v) if v.is_private() || v.is_loopback() || v.is_link_local())
}

/// IP của máy này trong mạng. Không gửi gói nào, chỉ hỏi Windows sẽ đi ra bằng card nào.
pub fn local_ip() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    ["8.8.8.8:80", "192.168.1.1:80", "192.168.0.1:80", "10.0.0.1:80"].iter().find_map(|to| {
        s.connect(to).ok()?;
        match s.local_addr().ok()?.ip() {
            IpAddr::V4(v) if !v.is_unspecified() && !v.is_loopback() => Some(v),
            _ => None,
        }
    })
}

impl Server {
    /// Mở cổng 8720, bận thì thử các cổng kế tiếp. Trả về cổng đang dùng.
    pub fn start(hub: Arc<Hub>, pin: String) -> std::io::Result<(Arc<Self>, u16)> {
        let listener = (PORT..PORT + 10).map(|p| TcpListener::bind((Ipv4Addr::UNSPECIFIED, p))).reduce(|a, b| a.or(b)).unwrap()?;
        let port = listener.local_addr()?.port();
        let server = Arc::new(Server { hub, pin: Mutex::new(pin), wrong: Default::default(), open: Default::default() });
        let shared = server.clone();
        std::thread::Builder::new().stack_size(128 << 10).spawn(move || {
            for c in listener.incoming() {
                match c {
                    Ok(c) => shared.clone().accept(c),
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })?;
        Ok((server, port))
    }

    /// Đổi mã thì máy đang xem phải nhập mã mới.
    pub fn set_pin(&self, pin: String) {
        *self.pin.lock().unwrap() = pin;
        self.wrong.lock().unwrap().clear();
        self.hub.kick();
    }

    fn accept(self: Arc<Self>, stream: TcpStream) {
        let Ok(peer) = stream.peer_addr() else { return };
        if !is_local(peer.ip()) || self.open.fetch_add(1, Relaxed) >= MAX_CONNECTIONS {
            if is_local(peer.ip()) {
                self.open.fetch_sub(1, Relaxed);
            }
            return;
        }
        let me = self.clone();
        let thread = std::thread::Builder::new().stack_size(128 << 10).spawn(move || {
            _ = me.serve(stream, peer);
            me.open.fetch_sub(1, Relaxed);
        });
        if thread.is_err() {
            self.open.fetch_sub(1, Relaxed);
        }
    }

    /// Mã trạng thái HTTP cho lần nhập mã này.
    fn check(&self, ip: IpAddr, given: &str) -> u16 {
        let mut wrong = self.wrong.lock().unwrap();
        wrong.retain(|_, w| w.1.elapsed() < LOCK);
        if wrong.get(&ip).is_some_and(|w| w.0 >= MAX_WRONG) {
            return 429;
        }
        if given == *self.pin.lock().unwrap() {
            wrong.remove(&ip);
            return 200;
        }
        let w = wrong.entry(ip).or_insert((0, Instant::now()));
        *w = (w.0 + 1, Instant::now());
        403
    }

    fn serve(&self, mut s: TcpStream, peer: SocketAddr) -> std::io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        s.set_nodelay(true)?;
        let head = read_head(&mut s)?;
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let route = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
        match route {
            ("GET", "/") => reply(&mut s, 200, "text/html; charset=utf-8", PAGE),
            ("POST", "/xem") => {
                let pin = lines.filter_map(|l| l.split_once(':')).find(|h| h.0.eq_ignore_ascii_case("x-ma")).map_or("", |h| h.1.trim());
                match self.check(peer.ip(), pin) {
                    200 => match self.hub.join() {
                        Some(id) => {
                            let result = self.watch(&mut s, id);
                            self.hub.leave(id);
                            result
                        }
                        None if self.hub.is_open() => reply(&mut s, 409, "text/plain", ""),
                        None => reply(&mut s, 503, "text/plain", ""),
                    },
                    code => reply(&mut s, code, "text/plain", ""),
                }
            }
            _ => reply(&mut s, 404, "text/plain", ""),
        }
    }

    fn watch(&self, s: &mut TcpStream, id: u64) -> std::io::Result<()> {
        small_send_buffer(s);
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
        let mut data = vec![];
        while self.hub.next(id, &mut data) {
            s.write_all(&data)?;
            data.shrink_to(64 << 10); // khung đầy đủ rất to, đừng giữ chỗ cho nó mãi
        }
        Ok(())
    }
}

fn read_head(s: &mut TcpStream) -> std::io::Result<String> {
    let mut all = vec![];
    let mut buf = [0; 1024];
    while !all.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut buf)?;
        if n == 0 || all.len() > 16 << 10 {
            return Err(ErrorKind::InvalidData.into());
        }
        all.extend_from_slice(&buf[..n]);
    }
    Ok(String::from_utf8_lossy(&all).into_owned())
}

fn reply(s: &mut TcpStream, code: u16, kind: &str, body: &str) -> std::io::Result<()> {
    write!(
        s, "HTTP/1.1 {code} .\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Vùng đệm gửi mặc định của Windows có thể giữ vài giây hình khi Wi-Fi yếu. Giữ nhỏ để hàng đợi ở
/// `hub` thấy được là mạng đang chậm và bỏ hình cũ.
#[cfg(windows)]
fn small_send_buffer(s: &TcpStream) {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Networking::WinSock::*;
    unsafe { _ = setsockopt(SOCKET(s.as_raw_socket() as usize), SOL_SOCKET, SO_SNDBUF, Some(&(192i32 << 10).to_ne_bytes())) };
}

#[cfg(not(windows))]
fn small_send_buffer(_: &TcpStream) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(port: u16, text: &str) -> TcpStream {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.write_all(text.as_bytes()).unwrap();
        c
    }

    fn code(port: u16, pin: &str) -> String {
        let mut buf = [0; 12];
        ask(port, &format!("POST /xem HTTP/1.1\r\nx-ma: {pin}\r\n\r\n")).read_exact(&mut buf).unwrap();
        String::from_utf8_lossy(&buf[9..]).into()
    }

    #[test]
    fn needs_the_right_pin_and_locks_after_guessing() {
        let (server, port) = Server::start(Arc::default(), "012345".into()).unwrap();
        assert_eq!(code(port, "012345"), "200");
        for _ in 0..MAX_WRONG {
            assert_eq!(code(port, "999999"), "403");
        }
        assert_eq!(code(port, "012345"), "429");
        server.set_pin("555555".into());
        assert_eq!(code(port, "012345"), "403");
        assert_eq!(code(port, "555555"), "200");
        server.hub.set_open(false);
        assert_eq!(code(port, "555555"), "503");
    }

    #[test]
    fn pins_and_addresses() {
        assert!(valid_pin(&new_pin()) && !valid_pin("12345a") && !valid_pin("1234567"));
        assert!(is_local("192.168.1.5".parse().unwrap()) && !is_local("8.8.8.8".parse().unwrap()));
    }
}
