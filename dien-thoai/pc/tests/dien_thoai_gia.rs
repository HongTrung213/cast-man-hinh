//! Chạy cả phần lõi với một điện thoại giả nói đúng giao thức.

use dtlm::core::{Core, Host};
use dtlm::link::{hex, random, unhex, Key, Pipe, FILE, JSON, SEEN, VIDEO};
use dtlm::store::Store;
use serde_json::{json, Value};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Desk(Arc<AtomicUsize>);
impl Host for Desk {
    fn show(&self) {
        self.0.fetch_add(1, Relaxed);
    }
    fn open(&self, _: &Path) {}
    fn reveal(&self, _: &Path) {}
    fn recycle(&self, p: &Path) -> bool {
        std::fs::remove_file(p).is_ok()
    }
    fn bluetooth_settings(&self) {}
}

struct Setup {
    core: Arc<Core>,
    dir: PathBuf,
    shown: Arc<AtomicUsize>,
    window: u64,
}

impl Setup {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("dtlm-{}", hex(&random::<6>())));
        let shown = Arc::new(AtomicUsize::new(0));
        let core = Core::start(Store::load(dir.join("app")), dir.join("nhan"), "PC".into(), Box::new(Desk(shown.clone())));
        let window = core.view.join();
        Setup { core, dir, shown, window }
    }

    /// Chờ một trạng thái thỏa điều kiện, như trang app nhìn thấy.
    fn until(&self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let limit = Instant::now() + Duration::from_secs(15);
        while Instant::now() < limit {
            let d = self.core.view.next(self.window).unwrap();
            let mut i = 0;
            while i < d.len() {
                let n = u32::from_be_bytes(d[i + 1..i + 5].try_into().unwrap()) as usize;
                if d[i] == 1 {
                    let v: Value = serde_json::from_slice(&d[i + 5..i + 5 + n]).unwrap();
                    if f(&v) {
                        return v;
                    }
                }
                i += 5 + n;
            }
        }
        panic!("không thấy: {what}");
    }

    fn bluetooth(&self, id: &str, address: &str, port: u16) -> Pipe {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        let (core, address) = (self.core.clone(), address.to_string());
        let s = l.accept().unwrap().0;
        std::thread::spawn(move || core.bluetooth(Pipe::tcp(s).unwrap(), address));
        let mut p = Pipe::tcp(c).unwrap();
        std::io::Write::write_all(&mut p.writer.to, b"CMH1").unwrap();
        say(&mut p, json!({"t": "hello", "id": id, "name": "Máy của tôi", "ips": ["127.0.0.1", "8.8.8.8"], "port": port}));
        p
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn say(p: &mut Pipe, v: Value) {
    p.writer.send([&[JSON], v.to_string().as_bytes()].concat()).unwrap();
}

fn hear(p: &mut Pipe, t: &str) -> Value {
    loop {
        let d = p.reader.next().unwrap();
        if d[0] == JSON {
            let v: Value = serde_json::from_slice(&d[1..]).unwrap();
            if v["t"] == t {
                return v;
            }
        }
    }
}

fn allow(s: &Setup, yes: bool) {
    let v = s.until("câu hỏi", |v| v["pending"][0]["token"].is_u64());
    s.core.answer(v["pending"][0]["token"].as_u64().unwrap(), yes);
}

#[test]
fn asks_once_and_asks_again_for_an_impostor() {
    let s = Setup::new();
    let id = hex(&[5; 16]);
    let mut p = s.bluetooth(&id, "aa", 0);
    allow(&s, false);
    hear(&mut p, "no");
    let mut p = s.bluetooth(&id, "aa", 0);
    allow(&s, true);
    let key = hear(&mut p, "welcome")["key"].clone();
    drop(p);
    let mut p = s.bluetooth(&id, "aa", 0);
    assert_eq!(hear(&mut p, "welcome")["key"], key);
    // Máy khác khai cùng mã không lấy được khóa.
    let mut thief = s.bluetooth(&id, "bb", 0);
    allow(&s, false);
    hear(&mut thief, "no");
    s.core.forget(&id);
    hear(&mut p, "forget");
    s.until("đã quên", |v| v["devices"].as_array().unwrap().is_empty());
}

#[test]
fn files_go_both_ways() {
    let s = Setup::new();
    let id = hex(&[6; 16]);
    let mut p = s.bluetooth(&id, "aa", 0);
    allow(&s, true);
    hear(&mut p, "welcome");
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7) as u8).collect();

    for n in 1..=2u32 {
        say(&mut p, json!({"t": "offer", "id": n, "name": "../ảnh.jpg", "size": data.len()}));
        data.chunks(8192).for_each(|c| p.writer.send([&[FILE], &n.to_be_bytes()[..], c].concat()).unwrap());
        say(&mut p, json!({"t": "end", "id": n}));
        assert_eq!(hear(&mut p, "got")["ok"], true);
    }
    assert!(std::fs::read(s.dir.join("nhan/ảnh.jpg")).unwrap() == data);
    assert!(std::fs::read(s.dir.join("nhan/ảnh (2).jpg")).unwrap() == data);

    // Thiếu dữ liệu thì không được để lại tệp.
    say(&mut p, json!({"t": "offer", "id": 3, "name": "thieu.bin", "size": 10}));
    p.writer.send([&[FILE], &3u32.to_be_bytes()[..], b"abc"].concat()).unwrap();
    say(&mut p, json!({"t": "end", "id": 3}));
    assert_eq!(hear(&mut p, "got")["ok"], false);
    assert_eq!(std::fs::read_dir(s.dir.join("nhan")).unwrap().count(), 2);

    let (core, to, copy) = (s.core.clone(), id.clone(), data.clone());
    let sent = std::thread::spawn(move || core.send_file(&to, "b.bin", copy.len() as u64, &mut &copy[..]));
    let offer = hear(&mut p, "offer");
    let mut got = vec![];
    loop {
        let d = p.reader.next().unwrap();
        match d[0] {
            FILE => got.extend_from_slice(&d[5..]),
            JSON if d[1..].starts_with(b"{\"id\"") && String::from_utf8_lossy(&d).contains("\"end\"") => break,
            _ => {}
        }
    }
    say(&mut p, json!({"t": "got", "id": offer["id"], "ok": true}));
    assert!(sent.join().unwrap() && got == data);

    // Mất kết nối giữa chừng: tệp dở bị xóa và ghi là hỏng.
    say(&mut p, json!({"t": "offer", "id": 4, "name": "do.bin", "size": 10}));
    s.until("đang nhận", |v| v["transfers"][0]["name"] == "do.bin");
    drop(p);
    let v = s.until("ghi là hỏng", |v| v["history"][0]["name"] == "do.bin");
    assert!(v["history"][0]["ok"] == false && v["devices"][0]["way"].is_null());
    assert_eq!(std::fs::read_dir(s.dir.join("nhan")).unwrap().count(), 2);
}

#[test]
fn moves_to_wifi_and_shows_the_picture() {
    let s = Setup::new();
    let id = hex(&[7; 16]);
    let wifi = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut p = s.bluetooth(&id, "aa", wifi.local_addr().unwrap().port());
    allow(&s, true);
    let key: Key = unhex(hear(&mut p, "welcome")["key"].as_str().unwrap()).unwrap();
    say(&mut p, json!({"t": "cast"}));
    s.until("đang chiếu", |v| v["devices"][0]["casting"] == true);
    p.writer.send([&[VIDEO, 1], &9u64.to_be_bytes()[..], b"hinh"].concat()).unwrap();
    loop {
        let d = p.reader.next().unwrap();
        if d[0] == SEEN {
            assert_eq!(d[1..], 9u64.to_be_bytes());
            break;
        }
    }
    let mut w = Pipe::tcp(wifi.accept().unwrap().0).unwrap();
    w.secure_as_phone(&key).unwrap();
    say(&mut w, json!({"t": "hello", "id": id, "ips": ["127.0.0.1"], "port": wifi.local_addr().unwrap().port()}));
    hear(&mut w, "welcome");
    s.until("qua Wi-Fi", |v| v["devices"][0]["way"] == "wifi" && v["devices"][0]["casting"] == true);
    // Chỉ chuyển chuột và phím khi điện thoại cho phép.
    let click = json!([{"k": "down", "x": 0.5, "y": 0.25}, {"k": "up", "x": 0.5, "y": 0.25}]);
    assert!(!s.core.input(&click));
    say(&mut w, json!({"t": "control", "on": true}));
    s.until("cho điều khiển", |v| v["control"] == true);
    assert!(s.core.input(&click));
    assert_eq!(hear(&mut w, "input")["e"], click);
    // Tắt Bluetooth, Wi-Fi vẫn giữ hình.
    drop(p);
    w.writer.send([&[VIDEO, 0], &10u64.to_be_bytes()[..], b"hinh"].concat()).unwrap();
    while w.reader.next().unwrap()[0] != SEEN {}
    s.core.stop_cast();
    hear(&mut w, "stop");
    s.until("hết chiếu", |v| v["devices"][0]["casting"] == false);
    assert!(!s.core.input(&click));
    assert_eq!(s.shown.load(Relaxed), 2); // một lần để hỏi, một lần khi có hình
}
