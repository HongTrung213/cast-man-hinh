//! Những gì còn lại sau khi tắt app: máy đã ghép nối và lịch sử tệp.

use crate::link::{hex, random, unhex, Id, Key};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const MAX_HISTORY: usize = 500;
pub const PARTIAL: &str = ".dang-nhan";

#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub key: Key,
    /// Địa chỉ Bluetooth lúc được cho phép. Máy khác mạo nhận cùng `id` sẽ phải hỏi lại.
    pub bt: String,
    pub ips: Vec<String>,
    pub port: u16,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub key: u64,
    /// Giây Unix.
    pub at: u64,
    pub incoming: bool,
    pub device: String,
    pub name: String,
    pub size: u64,
    /// Chỉ có với tệp nhận về.
    pub path: Option<String>,
    pub ok: bool,
}

pub struct Store {
    dir: PathBuf,
    pub id: Id,
    pub devices: Vec<Device>,
    /// Mới nhất ở đầu.
    pub history: Vec<Entry>,
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().into()
}

fn read(path: &Path) -> Value {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)
}

/// Ghi ra tệp tạm rồi đổi tên, để mất điện giữa chừng không làm hỏng tệp cũ.
fn write(path: &Path, v: &Value) {
    let temp = path.with_extension("tam");
    if std::fs::write(&temp, v.to_string()).is_ok() {
        _ = std::fs::rename(temp, path);
    }
}

impl Store {
    pub fn load(dir: PathBuf) -> Self {
        _ = std::fs::create_dir_all(&dir);
        let d = read(&dir.join("thiet-bi.json"));
        let h = read(&dir.join("lich-su.json"));
        let devices = d["may"].as_array().into_iter().flatten().filter_map(|v| {
            Some(Device {
                id: text(v, "id"),
                name: text(v, "name"),
                key: unhex(v["key"].as_str()?)?,
                bt: text(v, "bt"),
                ips: v["ips"].as_array().into_iter().flatten().filter_map(|i| i.as_str().map(Into::into)).collect(),
                port: v["port"].as_u64().unwrap_or(0) as u16,
            })
        });
        let history = h.as_array().into_iter().flatten().enumerate().map(|(i, v)| Entry {
            key: i as u64,
            at: v["at"].as_u64().unwrap_or(0),
            incoming: v["in"] == true,
            device: text(v, "dev"),
            name: text(v, "name"),
            size: v["size"].as_u64().unwrap_or(0),
            path: v["path"].as_str().map(Into::into),
            ok: v["ok"] == true,
        });
        let known = unhex(d["id"].as_str().unwrap_or_default());
        let s = Store { devices: devices.collect(), history: history.collect(), id: known.unwrap_or_else(random), dir };
        if known.is_none() {
            s.save_devices();
        }
        s
    }

    pub fn save_devices(&self) {
        let list: Vec<Value> = self
            .devices
            .iter()
            .map(|d| json!({"id": d.id, "name": d.name, "key": hex(&d.key), "bt": d.bt, "ips": d.ips, "port": d.port}))
            .collect();
        write(&self.dir.join("thiet-bi.json"), &json!({"id": hex(&self.id), "may": list}));
    }

    pub fn save_history(&self) {
        let list: Vec<Value> = self
            .history
            .iter()
            .map(|e| json!({"at": e.at, "in": e.incoming, "dev": e.device, "name": e.name, "size": e.size, "path": e.path, "ok": e.ok}))
            .collect();
        write(&self.dir.join("lich-su.json"), &list.into());
    }

    pub fn add(&mut self, mut e: Entry) {
        e.key = self.history.iter().map(|h| h.key + 1).max().unwrap_or(0);
        self.history.insert(0, e);
        self.history.truncate(MAX_HISTORY);
        self.save_history();
    }
}

/// Tên tệp do điện thoại gửi không được chỉ ra ngoài thư mục nhận hay trúng tên đặc biệt của Windows.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last.chars().map(|c| if c.is_control() || r#"<>:"|?*"#.contains(c) { '_' } else { c }).collect();
    let clean = clean.trim_matches([' ', '.']);
    let (stem, ext) = clean.rsplit_once('.').filter(|p| p.1.len() <= 20).map_or((clean, ""), |p| p);
    let mut stem: String = stem.chars().take(120).collect();
    let base = stem.split('.').next().unwrap_or_default().trim().to_uppercase();
    let numbered = |p: &str| base.strip_prefix(p).is_some_and(|n| n.chars().count() == 1 && !n.contains(char::is_alphabetic));
    if stem.is_empty() || ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str()) || numbered("COM") || numbered("LPT") {
        stem.insert_str(0, "tep_");
    }
    if ext.is_empty() { stem } else { format!("{stem}.{ext}") }
}

/// Tên còn trống trong thư mục, thêm " (2)", " (3)" khi trùng.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = name.rsplit_once('.').map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    let taken = |p: &PathBuf| p.exists() || partial(p).exists();
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    (2..).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|p| !taken(p)).unwrap()
}

/// Tệp đang nhận dở mang đuôi riêng để không ai mở nhầm.
pub fn partial(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(PARTIAL);
    s.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_the_folder() {
        assert_eq!(safe_name(r"..\..\Windows\a.txt"), "a.txt");
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name(".."), "tep_");
        assert_eq!(safe_name("con.txt"), "tep_con.txt");
        assert_eq!(safe_name("com1"), "tep_com1");
        assert_eq!(safe_name("Ảnh cưới: 1.jpg"), "Ảnh cưới_ 1.jpg");
        assert_eq!(safe_name("a.txt:an"), "a.txt_an");
        assert!(safe_name(&"ă".repeat(400)).chars().count() <= 124);
    }

    #[test]
    fn remembers_devices_and_history() {
        let dir = std::env::temp_dir().join(format!("dtlm-{}", hex(&random::<6>())));
        let mut s = Store::load(dir.clone());
        s.devices.push(Device { id: "ab".into(), name: "Máy".into(), key: [3; 32], bt: "x".into(), ips: vec!["1.2.3.4".into()], port: 9 });
        s.save_devices();
        for i in 0..2 {
            s.add(Entry { key: 0, at: i, incoming: true, device: "Máy".into(), name: "a".into(), size: 1, path: None, ok: true });
        }
        let t = Store::load(dir.clone());
        assert_eq!((t.id, t.devices[0].key, t.devices[0].port, t.history.len(), t.history[0].at), (s.id, [3; 32], 9, 2, 1));
        std::fs::write(dir.join("a.b.txt"), "").unwrap();
        assert_eq!(free_path(&dir, "a.b.txt").file_name().unwrap(), "a.b (2).txt");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
