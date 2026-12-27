//! Đường nối với điện thoại: chia dòng byte thành gói, và mã hóa khi đi qua Wi-Fi.
//!
//! Mỗi gói trên dây: độ dài (4 byte, big-endian) rồi nội dung. Nội dung là loại (1 byte) cộng dữ liệu.
//! Bluetooth đã được hệ điều hành mã hóa sau khi ghép đôi nên gói đi nguyên. Qua Wi-Fi, nội dung được
//! mã hóa AES-256-GCM bằng khóa đã trao qua Bluetooth.

use aes_gcm::aead::{AeadInPlace, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use hmac::{Hmac, Mac};
use std::collections::VecDeque;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

pub const MAGIC: &[u8; 4] = b"CMH1";
const MAX_PACKET: usize = 8 << 20;
/// Số gói tệp được xếp hàng sẵn. Ít thôi, để lệnh và nhịp đo trễ không phải chờ lâu.
const MAX_BULK: usize = 2;

pub const JSON: u8 = 1;
pub const VIDEO: u8 = 2;
pub const AUDIO: u8 = 3;
pub const FILE: u8 = 4;
pub const SEEN: u8 = 5;

pub type Key = [u8; 32];
pub type Id = [u8; 16];

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::getrandom(&mut b).expect("hệ điều hành không cho số ngẫu nhiên");
    b
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2 || !s.is_ascii() {
        return None;
    }
    let mut out = [0; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn bad(why: &str) -> Error {
    Error::new(ErrorKind::InvalidData, why.to_string())
}

/// Một chiều mã hóa. Số đếm tăng theo từng gói nên gói bị phát lại hoặc đảo chỗ sẽ không giải được.
pub struct Cipher {
    aes: Aes256Gcm,
    count: u64,
}

impl Cipher {
    /// Hai chiều dùng hai khóa khác nhau, đổi theo từng lần nối.
    pub fn new(key: &Key, way: &str, pc: &[u8; 16], phone: &[u8; 16]) -> Self {
        let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(key).unwrap();
        mac.update(way.as_bytes());
        mac.update(pc);
        mac.update(phone);
        Cipher { aes: Aes256Gcm::new(&mac.finalize().into_bytes()), count: 0 }
    }

    fn nonce(&mut self) -> [u8; 12] {
        let mut n = [0; 12];
        n[4..].copy_from_slice(&self.count.to_be_bytes());
        self.count += 1;
        n
    }

    fn seal(&mut self, body: &mut Vec<u8>) -> Result<()> {
        let head = (body.len() as u32 + 16).to_be_bytes();
        let nonce = self.nonce();
        self.aes.encrypt_in_place(Nonce::from_slice(&nonce), &head, body).map_err(|_| bad("không mã hóa được"))
    }

    fn open(&mut self, body: &mut Vec<u8>) -> Result<()> {
        let head = (body.len() as u32).to_be_bytes();
        let nonce = self.nonce();
        self.aes.decrypt_in_place(Nonce::from_slice(&nonce), &head, body).map_err(|_| bad("sai khóa"))
    }
}

pub struct Reader {
    pub from: Box<dyn Read + Send>,
    pub cipher: Option<Cipher>,
}

impl Reader {
    /// Gói kế tiếp: loại ở byte đầu, dữ liệu từ byte thứ hai.
    pub fn next(&mut self) -> Result<Vec<u8>> {
        let mut len = [0; 4];
        self.from.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        if len == 0 || len > MAX_PACKET {
            return Err(bad("gói quá lớn"));
        }
        let mut body = vec![0; len];
        self.from.read_exact(&mut body)?;
        if let Some(c) = &mut self.cipher {
            c.open(&mut body)?;
        }
        if body.is_empty() { Err(bad("gói rỗng")) } else { Ok(body) }
    }
}

pub struct Writer {
    pub to: Box<dyn Write + Send>,
    pub cipher: Option<Cipher>,
}

impl Writer {
    pub fn send(&mut self, mut body: Vec<u8>) -> Result<()> {
        if let Some(c) = &mut self.cipher {
            c.seal(&mut body)?;
        }
        let mut all = Vec::with_capacity(body.len() + 4);
        all.extend((body.len() as u32).to_be_bytes());
        all.extend(body);
        self.to.write_all(&all)?;
        self.to.flush()
    }
}

/// Hai nửa của một kết nối, cùng cách đóng nó từ luồng khác.
pub struct Pipe {
    pub reader: Reader,
    pub writer: Writer,
    pub close: Box<dyn Fn() + Send + Sync>,
}

impl Pipe {
    pub fn tcp(s: std::net::TcpStream) -> Result<Pipe> {
        s.set_nodelay(true)?;
        let (r, w) = (s.try_clone()?, s.try_clone()?);
        Ok(Pipe {
            reader: Reader { from: Box::new(std::io::BufReader::with_capacity(64 << 10, r)), cipher: None },
            writer: Writer { to: Box::new(w), cipher: None },
            close: Box::new(move || _ = s.shutdown(std::net::Shutdown::Both)),
        })
    }

    /// Máy tính gọi sang điện thoại: hai bên góp số ngẫu nhiên rồi cùng suy ra khóa của lần nối này.
    pub fn secure(&mut self, me: &Id, key: &Key) -> Result<()> {
        let mine: [u8; 16] = random();
        self.writer.to.write_all(&[&MAGIC[..], me, &mine].concat())?;
        self.writer.to.flush()?;
        let mut theirs = [0; 16];
        self.reader.from.read_exact(&mut theirs)?;
        self.writer.cipher = Some(Cipher::new(key, "pc", &mine, &theirs));
        self.reader.cipher = Some(Cipher::new(key, "phone", &mine, &theirs));
        Ok(())
    }

    /// Phía điện thoại của `secure`, dùng cho điện thoại giả trong bài thử.
    pub fn secure_as_phone(&mut self, key: &Key) -> Result<()> {
        let mut head = [0; 36];
        self.reader.from.read_exact(&mut head)?;
        if &head[..4] != MAGIC {
            return Err(bad("không phải máy tính"));
        }
        let theirs: [u8; 16] = head[20..].try_into().unwrap();
        let mine: [u8; 16] = random();
        self.writer.to.write_all(&mine)?;
        self.writer.cipher = Some(Cipher::new(key, "phone", &theirs, &mine));
        self.reader.cipher = Some(Cipher::new(key, "pc", &theirs, &mine));
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Bluetooth,
    Wifi,
}

#[derive(Default)]
struct Queue {
    urgent: VecDeque<Vec<u8>>,
    bulk: VecDeque<Vec<u8>>,
    dead: bool,
}

/// Đầu gửi của một kết nối đang sống. Lệnh luôn đi trước dữ liệu tệp.
pub struct Link {
    pub way: Way,
    queue: Mutex<Queue>,
    wake: Condvar,
    close: Box<dyn Fn() + Send + Sync>,
    born: Instant,
    heard: AtomicU64,
}

impl Link {
    pub fn start(way: Way, mut writer: Writer, close: Box<dyn Fn() + Send + Sync>) -> Arc<Link> {
        let link = Arc::new(Link { way, queue: Default::default(), wake: Condvar::new(), close, born: Instant::now(), heard: AtomicU64::new(0) });
        let me = link.clone();
        std::thread::spawn(move || {
            while let Some(p) = me.take() {
                if writer.send(p).is_err() {
                    break;
                }
            }
            me.close();
        });
        link
    }

    fn take(&self) -> Option<Vec<u8>> {
        let mut q = self.queue.lock().unwrap();
        loop {
            if q.dead {
                return None;
            }
            if let Some(p) = q.urgent.pop_front() {
                return Some(p);
            }
            if let Some(p) = q.bulk.pop_front() {
                self.wake.notify_all();
                return Some(p);
            }
            q = self.wake.wait(q).unwrap();
        }
    }

    pub fn send(&self, kind: u8, data: &[u8]) {
        self.queue.lock().unwrap().urgent.push_back([&[kind], data].concat());
        self.wake.notify_all();
    }

    pub fn json(&self, v: &serde_json::Value) {
        self.send(JSON, v.to_string().as_bytes());
    }

    /// Xếp một gói tệp, chờ nếu đường truyền chưa kịp. false nghĩa là đã mất kết nối.
    pub fn bulk(&self, kind: u8, data: &[u8]) -> bool {
        let mut q = self.queue.lock().unwrap();
        while !q.dead && q.bulk.len() >= MAX_BULK {
            q = self.wake.wait(q).unwrap();
        }
        if !q.dead {
            q.bulk.push_back([&[kind], data].concat());
            self.wake.notify_all();
        }
        !q.dead
    }

    /// Cỡ mỗi miếng tệp: qua Bluetooth thì nhỏ, để lệnh chen vào được.
    pub fn chunk(&self) -> usize {
        if self.way == Way::Wifi { 64 << 10 } else { 8 << 10 }
    }

    pub fn close(&self) {
        let first = !std::mem::replace(&mut self.queue.lock().unwrap().dead, true);
        self.wake.notify_all();
        if first {
            (self.close)();
        }
    }

    pub fn alive(&self) -> bool {
        !self.queue.lock().unwrap().dead
    }

    pub fn heard(&self) {
        self.heard.store(self.born.elapsed().as_millis() as u64, Relaxed);
    }

    pub fn silent_ms(&self) -> u64 {
        (self.born.elapsed().as_millis() as u64).saturating_sub(self.heard.load(Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(key_pc: Key, key_phone: Key) -> (Pipe, Pipe) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let c = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (mut pc, mut phone) = (Pipe::tcp(c).unwrap(), Pipe::tcp(l.accept().unwrap().0).unwrap());
        let t = std::thread::spawn(move || {
            phone.secure_as_phone(&key_phone).unwrap();
            phone
        });
        pc.secure(&[7; 16], &key_pc).unwrap();
        (pc, t.join().unwrap())
    }

    #[test]
    fn both_ways_and_wrong_key() {
        let (mut pc, mut phone) = pair([1; 32], [1; 32]);
        pc.writer.send(vec![1, 2, 3]).unwrap();
        pc.writer.send(vec![9; 100_000]).unwrap();
        assert_eq!(phone.reader.next().unwrap(), [1, 2, 3]);
        assert_eq!(phone.reader.next().unwrap(), vec![9; 100_000]);
        phone.writer.send(vec![5]).unwrap();
        assert_eq!(pc.reader.next().unwrap(), [5]);
        let (mut pc, mut phone) = pair([1; 32], [2; 32]);
        pc.writer.send(vec![1]).unwrap();
        assert!(phone.reader.next().is_err());
    }

    /// Cùng một mẫu số với bài thử của app Android, để hai bên không lệch nhau.
    #[test]
    fn known_vector() {
        let mut c = Cipher::new(&[1; 32], "pc", &[2; 16], &[3; 16]);
        let mut b = b"\x01chao".to_vec();
        c.seal(&mut b).unwrap();
        assert_eq!(hex(&b), "76d22052cf1c576d0040e8b992c3a415c54ee43470");
    }

    #[test]
    fn commands_jump_ahead_of_files() {
        let (pc, mut phone) = pair([1; 32], [1; 32]);
        let link = Link::start(Way::Wifi, pc.writer, pc.close);
        for i in 0..40 {
            assert!(link.bulk(FILE, &vec![i; 1 << 20]));
            if i == 10 {
                link.json(&serde_json::json!({"t": "ping"}));
                let mut before = 0;
                while phone.reader.next().unwrap()[0] == FILE {
                    before += 1;
                }
                assert!(before <= 11);
                std::thread::spawn(move || while phone.reader.next().is_ok() {});
                break;
            }
            if i < 10 {
                let _ = phone.reader.next().unwrap();
            }
        }
        link.close();
        assert!(!link.bulk(FILE, &[1]) && !link.alive());
    }
}
