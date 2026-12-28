//! Trung tâm: biết điện thoại nào đang nối, qua đường nào, đang chiếu gì và đang chuyển tệp gì.

use crate::link::{self, hex, random, Link, Pipe, Way, JSON};
use crate::store::{free_path, partial, safe_name, Device, Entry, Store, PARTIAL};
use crate::view::View;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

const TICK: Duration = Duration::from_millis(200);
const PING_TICKS: u64 = 25;
const DIAL_TICKS: u64 = 25;
const SILENT_MS: u64 = 16_000;
const ASK: Duration = Duration::from_secs(90);
const CONFIRM: Duration = Duration::from_secs(60);

/// Việc phải nhờ hệ điều hành.
pub trait Host: Send + Sync {
    /// Mở cửa sổ app, hoặc đưa nó lên trước nếu đang mở. Không được bắt người gọi chờ.
    fn show(&self);
    fn open(&self, path: &Path);
    fn reveal(&self, path: &Path);
    fn recycle(&self, path: &Path) -> bool;
    fn bluetooth_settings(&self);
}

#[derive(Default)]
struct Session {
    links: Vec<Arc<Link>>,
}

impl Session {
    /// Có Wi-Fi thì dùng Wi-Fi.
    fn best(&self) -> Option<Arc<Link>> {
        let live = || self.links.iter().filter(|l| l.alive());
        live().find(|l| l.way == Way::Wifi).or(live().next()).cloned()
    }
}

struct Pending {
    token: u64,
    id: String,
    name: String,
    answer: Option<bool>,
}

struct Transfer {
    key: u32,
    incoming: bool,
    device: String,
    name: String,
    size: u64,
    done: u64,
    stop: bool,
    /// Điện thoại báo đã lưu xong hay không.
    got: Option<bool>,
}

struct Inner {
    store: Store,
    sessions: HashMap<String, Session>,
    pending: Vec<Pending>,
    transfers: Vec<Transfer>,
    casting: Option<String>,
    /// Điện thoại đang chiếu có cho máy tính điều khiển không.
    control: bool,
    bluetooth: &'static str,
    dialing: HashSet<String>,
    dirty: bool,
}

pub struct Core {
    inner: Mutex<Inner>,
    changed: Condvar,
    next: AtomicU32,
    pub view: View,
    pub host: Box<dyn Host>,
    pub folder: PathBuf,
    name: String,
}

fn bad(why: &str) -> Error {
    Error::new(ErrorKind::InvalidData, why.to_string())
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn short(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(60).collect()
}

/// Chỉ gọi tới địa chỉ trong mạng nội bộ, dù điện thoại báo gì.
fn local(ip: &str) -> Option<IpAddr> {
    match ip.parse().ok()? {
        IpAddr::V4(v) if v.is_private() || v.is_link_local() || v.is_loopback() => Some(IpAddr::V4(v)),
        _ => None,
    }
}

fn addresses(v: &Value) -> (Vec<String>, u16) {
    let ips = v["ips"].as_array().into_iter().flatten().filter_map(|i| i.as_str());
    let ips = ips.filter(|i| local(i).is_some()).take(6).map(Into::into).collect();
    (ips, v["port"].as_u64().and_then(|p| p.try_into().ok()).unwrap_or(0))
}

struct Receiving {
    transfer: u32,
    file: File,
    path: PathBuf,
    size: u64,
    done: u64,
}

impl Core {
    pub fn start(store: Store, folder: PathBuf, name: String, host: Box<dyn Host>) -> Arc<Core> {
        // Tệp nhận dở của lần chạy trước không dùng được nữa.
        for f in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if f.path().to_string_lossy().ends_with(PARTIAL) {
                _ = std::fs::remove_file(f.path());
            }
        }
        let core = Arc::new(Core {
            inner: Mutex::new(Inner {
                store,
                sessions: HashMap::new(),
                pending: vec![],
                transfers: vec![],
                casting: None,
                control: false,
                bluetooth: "off",
                dialing: HashSet::new(),
                dirty: true,
            }),
            changed: Condvar::new(),
            next: AtomicU32::new(1),
            view: View::default(),
            host,
            folder,
            name,
        });
        let me = core.clone();
        std::thread::spawn(move || {
            for n in 0u64.. {
                me.tick(n);
                std::thread::sleep(TICK);
            }
        });
        core
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let mut g = self.lock();
        g.dirty = true;
        let r = f(&mut g);
        self.changed.notify_all();
        r
    }

    fn tick(self: &Arc<Self>, n: u64) {
        let mut g = self.lock();
        if std::mem::take(&mut g.dirty) {
            self.view.state(&self.describe(&g).to_string());
        }
        if n % PING_TICKS == 0 {
            for l in g.sessions.values().flat_map(|s| &s.links) {
                if l.silent_ms() > SILENT_MS { l.close() } else { l.json(&json!({"t": "ping"})) }
            }
        }
        if n % DIAL_TICKS == 5 {
            let wanted: Vec<Device> = g
                .store
                .devices
                .iter()
                .filter(|d| d.port != 0 && !g.dialing.contains(&d.id))
                .filter(|d| !g.sessions.get(&d.id).is_some_and(|s| s.links.iter().any(|l| l.way == Way::Wifi)))
                .cloned()
                .collect();
            for d in wanted {
                g.dialing.insert(d.id.clone());
                let me = self.clone();
                std::thread::spawn(move || {
                    _ = me.dial(&d);
                    me.lock().dialing.remove(&d.id);
                });
            }
        }
    }

    fn describe(&self, g: &Inner) -> Value {
        let devices: Vec<Value> = g
            .store
            .devices
            .iter()
            .map(|d| {
                let way = g.sessions.get(&d.id).and_then(Session::best).map(|l| if l.way == Way::Wifi { "wifi" } else { "bt" });
                json!({"id": d.id, "name": d.name, "way": way, "casting": g.casting.as_ref() == Some(&d.id)})
            })
            .collect();
        let pending: Vec<Value> = g.pending.iter().filter(|p| p.answer.is_none()).map(|p| json!({"token": p.token, "name": p.name})).collect();
        let transfers: Vec<Value> = g
            .transfers
            .iter()
            .map(|t| json!({"key": t.key, "in": t.incoming, "dev": t.device, "name": t.name, "size": t.size, "done": t.done}))
            .collect();
        let history: Vec<Value> = g
            .store
            .history
            .iter()
            .map(|e| json!({"key": e.key, "at": e.at, "in": e.incoming, "dev": e.device, "name": e.name, "size": e.size, "ok": e.ok, "file": e.path.is_some()}))
            .collect();
        json!({"pc": self.name, "control": g.control, "bluetooth": g.bluetooth, "folder": self.folder.to_string_lossy(),
            "devices": devices, "pending": pending, "transfers": transfers, "history": history})
    }

    pub fn set_bluetooth(&self, state: &'static str) {
        if self.lock().bluetooth != state {
            self.change(|g| g.bluetooth = state);
        }
    }

    // ---- Kết nối ----

    /// Điện thoại vừa gọi tới qua Bluetooth. `address` do hệ điều hành báo.
    pub fn bluetooth(self: &Arc<Self>, mut pipe: Pipe, address: String) -> Result<()> {
        let mut magic = [0; 4];
        pipe.reader.from.read_exact(&mut magic)?;
        let first = pipe.reader.next()?;
        let hello: Value = serde_json::from_slice(&first[1..]).unwrap_or_default();
        let id = short(&hello, "id");
        if &magic != link::MAGIC || first[0] != JSON || hello["t"] != "hello" || link::unhex::<16>(&id).is_none() {
            return Err(bad("không phải app điện thoại"));
        }
        let mut name = short(&hello, "name");
        if name.trim().is_empty() {
            name = "Điện thoại".into();
        }
        let known = self.lock().store.devices.iter().any(|d| d.id == id && d.bt == address);
        if !known && !self.ask(&id, &name) {
            pipe.writer.send([&[JSON], json!({"t": "no"}).to_string().as_bytes()].concat())?;
            // Chờ điện thoại đọc xong rồi tự đóng, kẻo gói cuối bị mất.
            std::thread::sleep(Duration::from_millis(500));
            (pipe.close)();
            return Ok(());
        }
        let (ips, port) = addresses(&hello);
        let (key, me) = self.change(|g| {
            let key = g.store.devices.iter().find(|d| known && d.id == id).map_or_else(random, |d| d.key);
            g.store.devices.retain(|d| d.id != id);
            g.store.devices.insert(0, Device { id: id.clone(), name, key, bt: address, ips, port });
            g.store.save_devices();
            (key, hex(&g.store.id))
        });
        pipe.writer.send([&[JSON], json!({"t": "welcome", "id": me, "name": self.name, "key": hex(&key)}).to_string().as_bytes()].concat())?;
        self.run(pipe, id, Way::Bluetooth);
        Ok(())
    }

    /// Hỏi người ngồi trước máy tính. Không trả lời coi như từ chối.
    fn ask(&self, id: &str, name: &str) -> bool {
        let token = u64::from_be_bytes(random()) >> 12; // JavaScript chỉ giữ đúng 53 bit
        self.change(|g| {
            g.pending.retain(|p| p.id != id);
            g.pending.push(Pending { token, id: id.into(), name: name.into(), answer: None });
        });
        self.host.show();
        let until = Instant::now() + ASK;
        let mut g = self.lock();
        loop {
            let answer = g.pending.iter().find(|p| p.token == token).map_or(Some(false), |p| p.answer);
            let left = until.saturating_duration_since(Instant::now());
            if answer.is_some() || left.is_zero() {
                g.pending.retain(|p| p.token != token);
                g.dirty = true;
                return answer.unwrap_or(false);
            }
            g = self.changed.wait_timeout(g, left).unwrap().0;
        }
    }

    pub fn answer(&self, token: u64, yes: bool) {
        self.change(|g| g.pending.iter_mut().filter(|p| p.token == token).for_each(|p| p.answer = Some(yes)));
    }

    /// Máy tính gọi sang điện thoại chứ không ngược lại, nên tường lửa Windows không chặn.
    fn dial(self: &Arc<Self>, d: &Device) -> Result<()> {
        let me = self.lock().store.id;
        for ip in d.ips.iter().filter_map(|i| local(i)) {
            let Ok(s) = TcpStream::connect_timeout(&SocketAddr::new(ip, d.port), Duration::from_millis(1500)) else { continue };
            s.set_read_timeout(Some(Duration::from_secs(5)))?;
            s.set_write_timeout(Some(Duration::from_secs(10)))?;
            let clock = s.try_clone()?;
            let mut pipe = Pipe::tcp(s)?;
            let hello = pipe.secure(&me, &d.key).and_then(|_| {
                pipe.writer.send([&[JSON], json!({"t": "welcome", "name": self.name}).to_string().as_bytes()].concat())?;
                pipe.reader.next()
            });
            let Ok(hello) = hello else { continue };
            clock.set_read_timeout(None)?;
            // Có thể người dùng vừa bấm quên máy này.
            if !self.lock().store.devices.iter().any(|k| k.id == d.id && k.key == d.key) {
                return Ok(());
            }
            self.command(&d.id, None, &serde_json::from_slice(&hello[1..]).unwrap_or_default());
            let (me, id) = (self.clone(), d.id.clone());
            std::thread::spawn(move || me.run(pipe, id, Way::Wifi));
            // Để `run` kịp ghi tên kết nối trước lượt gọi kế tiếp.
            std::thread::sleep(Duration::from_millis(500));
            return Ok(());
        }
        Ok(())
    }

    fn run(self: &Arc<Self>, pipe: Pipe, id: String, way: Way) {
        let Pipe { mut reader, writer, close } = pipe;
        let link = Link::start(way, writer, close);
        self.change(|g| {
            let links = &mut g.sessions.entry(id.clone()).or_default().links;
            links.iter().filter(|l| l.way == way).for_each(|l| l.close());
            links.push(link.clone());
        });
        let mut files: HashMap<u32, Receiving> = HashMap::new();
        while let Ok(p) = reader.next() {
            link.heard();
            if self.handle(&id, &link, &p, &mut files).is_err() {
                break;
            }
        }
        link.close();
        for f in files.into_values() {
            self.finish_receiving(&id, f, false);
        }
        let ended = self.change(|g| {
            let Some(s) = g.sessions.get_mut(&id) else { return true };
            s.links.retain(|l| !Arc::ptr_eq(l, &link));
            if s.links.is_empty() {
                g.sessions.remove(&id);
            }
            !g.sessions.contains_key(&id)
        });
        if ended {
            self.stop_view(&id);
        }
    }

    fn stop_view(&self, id: &str) {
        let was = self.change(|g| g.casting.take_if(|c| c == id).is_some());
        if was {
            self.view.blank();
        }
    }

    fn handle(&self, id: &str, link: &Link, p: &[u8], files: &mut HashMap<u32, Receiving>) -> Result<()> {
        let data = &p[1..];
        match p[0] {
            link::VIDEO if data.len() > 9 => {
                if self.lock().casting.as_deref() == Some(id) {
                    self.view.video(data);
                }
                link.send(link::SEEN, &data[1..9]);
            }
            link::AUDIO if data.len() > 8 => {
                if self.lock().casting.as_deref() == Some(id) {
                    self.view.audio(data);
                }
            }
            link::FILE if data.len() > 4 => {
                let n = u32::from_be_bytes(data[..4].try_into().unwrap());
                let Some(f) = files.get_mut(&n) else { return Ok(()) };
                let data = &data[4..];
                f.done += data.len() as u64;
                let stop = self.change(|g| {
                    let t = g.transfers.iter_mut().find(|t| t.key == f.transfer);
                    t.map_or(true, |t| {
                        t.done = f.done;
                        t.stop
                    })
                });
                if stop || f.done > f.size || f.file.write_all(data).is_err() {
                    link.json(&json!({"t": "cancel", "id": n}));
                    let f = files.remove(&n).unwrap();
                    self.finish_receiving(id, f, false);
                }
            }
            JSON => {
                let v: Value = serde_json::from_slice(data).map_err(|_| bad("lệnh hỏng"))?;
                let n = v["id"].as_u64().unwrap_or(0) as u32;
                match v["t"].as_str().unwrap_or_default() {
                    "offer" => self.receive(id, link, n, &v, files),
                    "end" => {
                        if let Some(f) = files.remove(&n) {
                            let full = f.done == f.size;
                            let ok = self.finish_receiving(id, f, full);
                            link.json(&json!({"t": "got", "id": n, "ok": ok}));
                        }
                    }
                    "drop" => {
                        if let Some(f) = files.remove(&n) {
                            self.finish_receiving(id, f, false);
                        }
                    }
                    _ => self.command(id, Some(link), &v),
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn command(&self, id: &str, link: Option<&Link>, v: &Value) {
        let n = v["id"].as_u64().unwrap_or(0) as u32;
        match v["t"].as_str().unwrap_or_default() {
            "hello" | "net" => {
                let (ips, port) = addresses(v);
                self.change(|g| {
                    if let Some(d) = g.store.devices.iter_mut().find(|d| d.id == id) {
                        if (&d.ips, d.port) != (&ips, port) && !ips.is_empty() {
                            (d.ips, d.port) = (ips, port);
                            g.store.save_devices();
                        }
                    }
                });
            }
            "cast" => {
                let before = self.change(|g| {
                    g.control = v["control"] == true;
                    g.casting.replace(id.into())
                });
                if before.as_deref() != Some(id) {
                    if let Some(old) = before {
                        self.tell(&old, &json!({"t": "stop"}));
                    }
                    self.view.blank();
                    self.host.show();
                }
            }
            "control" => self.change(|g| {
                if g.casting.as_deref() == Some(id) {
                    g.control = v["on"] == true;
                }
            }),
            "uncast" => self.stop_view(id),
            "got" | "cancel" => {
                let ok = v["ok"] == true;
                self.change(|g| g.transfers.iter_mut().filter(|t| t.key == n && !t.incoming).for_each(|t| t.got = Some(ok)));
            }
            "ping" => {
                if let Some(l) = link {
                    l.json(&json!({"t": "pong"}));
                }
            }
            _ => {}
        }
    }

    fn tell(&self, id: &str, v: &Value) {
        let link = self.lock().sessions.get(id).and_then(Session::best);
        if let Some(l) = link {
            l.json(v);
        }
    }

    // ---- Tệp ----

    fn receive(&self, id: &str, link: &Link, n: u32, v: &Value, files: &mut HashMap<u32, Receiving>) {
        let name = safe_name(v["name"].as_str().unwrap_or_default());
        let size = v["size"].as_u64().unwrap_or(0);
        _ = std::fs::create_dir_all(&self.folder);
        let path = free_path(&self.folder, &name);
        match File::create(partial(&path)) {
            Ok(file) => {
                let transfer = self.begin(true, id, &name, size);
                files.insert(n, Receiving { transfer, file, path, size, done: 0 });
            }
            Err(_) => link.json(&json!({"t": "cancel", "id": n})),
        }
    }

    fn begin(&self, incoming: bool, id: &str, name: &str, size: u64) -> u32 {
        let key = self.next.fetch_add(1, Relaxed);
        self.change(|g| {
            let device = g.store.devices.iter().find(|d| d.id == id).map_or(String::new(), |d| d.name.clone());
            g.transfers.push(Transfer { key, incoming, device, name: name.into(), size, done: 0, stop: false, got: None });
        });
        key
    }

    fn finish(&self, key: u32, path: Option<String>, ok: bool) {
        self.change(|g| {
            let Some(i) = g.transfers.iter().position(|t| t.key == key) else { return };
            let t = g.transfers.remove(i);
            let name = path.as_ref().and_then(|p| Some(Path::new(p).file_name()?.to_string_lossy().into_owned())).unwrap_or(t.name);
            g.store.add(Entry { key: 0, at: now(), incoming: t.incoming, device: t.device, name, size: t.size, path, ok });
        });
    }

    fn finish_receiving(&self, _id: &str, f: Receiving, full: bool) -> bool {
        let Receiving { transfer, file, path, .. } = f;
        let ok = full && file.sync_all().is_ok();
        drop(file);
        let temp = partial(&path);
        let ok = ok && std::fs::rename(&temp, &path).is_ok();
        if !ok {
            _ = std::fs::remove_file(temp);
        }
        self.finish(transfer, ok.then(|| path.to_string_lossy().into_owned()), ok);
        ok
    }

    /// Gửi một tệp sang điện thoại, đọc dần từ `from`. Chỉ trả về true khi điện thoại báo đã lưu xong.
    pub fn send_file(&self, id: &str, name: &str, size: u64, from: &mut dyn Read) -> bool {
        let Some(link) = self.lock().sessions.get(id).and_then(Session::best) else { return false };
        let key = self.begin(false, id, name, size);
        let ok = self.pour(&link, key, name, size, from);
        self.finish(key, None, ok);
        ok
    }

    fn pour(&self, link: &Link, key: u32, name: &str, size: u64, from: &mut dyn Read) -> bool {
        link.json(&json!({"t": "offer", "id": key, "name": name, "size": size}));
        let mut buf = vec![0; link.chunk() + 4];
        buf[..4].copy_from_slice(&key.to_be_bytes());
        let mut left = size;
        while left > 0 {
            let want = (buf.len() - 4).min(left as usize);
            let n = from.read(&mut buf[4..4 + want]).unwrap_or(0);
            let stop = n == 0
                || self.change(|g| {
                    g.transfers.iter_mut().find(|t| t.key == key).map_or(true, |t| {
                        t.done += n as u64;
                        t.stop || t.got.is_some()
                    })
                });
            if stop || !link.bulk(link::FILE, &buf[..4 + n]) {
                link.bulk(JSON, json!({"t": "drop", "id": key}).to_string().as_bytes());
                return false;
            }
            left -= n as u64;
        }
        if !link.bulk(JSON, json!({"t": "end", "id": key}).to_string().as_bytes()) {
            return false;
        }
        let until = Instant::now() + CONFIRM;
        let mut g = self.lock();
        loop {
            let Some(t) = g.transfers.iter().find(|t| t.key == key) else { return false };
            if let Some(ok) = t.got {
                return ok;
            }
            if t.stop || !link.alive() || Instant::now() > until {
                return false;
            }
            g = self.changed.wait_timeout(g, Duration::from_millis(500)).unwrap().0;
        }
    }

    pub fn stop_transfer(&self, key: u32) {
        self.change(|g| g.transfers.iter_mut().filter(|t| t.key == key).for_each(|t| t.stop = true));
    }

    pub fn path_of(&self, key: u64) -> Option<PathBuf> {
        self.lock().store.history.iter().find(|e| e.key == key)?.path.clone().map(Into::into)
    }

    /// Bỏ một dòng khỏi lịch sử, kèm tệp thì chuyển tệp vào Thùng rác.
    pub fn remove_entry(&self, key: u64, with_file: bool) -> bool {
        if with_file {
            if let Some(p) = self.path_of(key).filter(|p| p.exists()) {
                if !self.host.recycle(&p) {
                    return false;
                }
            }
        }
        self.change(|g| {
            g.store.history.retain(|e| e.key != key);
            g.store.save_history();
        });
        true
    }

    pub fn clear_history(&self) {
        self.change(|g| {
            g.store.history.clear();
            g.store.save_history();
        });
    }

    // ---- Thiết bị ----

    pub fn stop_cast(&self) {
        let id = self.lock().casting.clone();
        if let Some(id) = id {
            self.tell(&id, &json!({"t": "stop"}));
            self.stop_view(&id);
        }
    }

    /// Chuột và bàn phím từ cửa sổ app, chuyển nguyên thứ tự sang điện thoại đang chiếu.
    pub fn input(&self, events: &Value) -> bool {
        let g = self.lock();
        let Some(id) = g.casting.clone().filter(|_| g.control && events.is_array()) else { return false };
        drop(g);
        self.tell(&id, &json!({"t": "input", "e": events}));
        true
    }

    pub fn rename(&self, id: &str, name: &str) {
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
        self.change(|g| {
            if let Some(d) = g.store.devices.iter_mut().find(|d| d.id == id && !name.is_empty()) {
                d.name = name;
                g.store.save_devices();
            }
        });
    }

    /// Xóa khóa và ngắt ngay. Lần sau máy này phải được cho phép lại.
    pub fn forget(&self, id: &str) {
        self.tell(id, &json!({"t": "forget"}));
        let links = self.change(|g| {
            g.store.devices.retain(|d| d.id != id);
            g.store.save_devices();
            g.sessions.get(id).map_or(vec![], |s| s.links.clone())
        });
        std::thread::sleep(Duration::from_millis(200));
        links.iter().for_each(|l| l.close());
    }
}
