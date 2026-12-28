//! Máy chủ chỉ nghe trên chính máy này, phục vụ cửa sổ app.
//! Mọi lệnh phải kèm khóa đổi theo từng lần mở app, để trang web khác trên máy không gọi được.

use crate::core::Core;
use crate::link::{hex, random};
use serde_json::Value;
use std::io::{BufRead, BufReader, ErrorKind, Read, Result, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

const PAGE: &str = include_str!("trang.html");
pub const PORT: u16 = 8740;

pub struct Web {
    pub port: u16,
    pub key: String,
}

impl Web {
    pub fn listen() -> Result<(Web, TcpListener)> {
        let l = (PORT..PORT + 10).chain([0]).map(|p| TcpListener::bind((Ipv4Addr::LOCALHOST, p))).find(|l| l.is_ok()).unwrap()?;
        Ok((Web { port: l.local_addr()?.port(), key: hex(&random::<16>()) }, l))
    }

    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}/#{}", self.port, self.key)
    }
}

pub fn serve(core: Arc<Core>, listener: TcpListener, web: &Web) {
    let host = format!("127.0.0.1:{}", web.port);
    for s in listener.incoming().flatten() {
        let (core, key, host) = (core.clone(), web.key.clone(), host.clone());
        std::thread::spawn(move || _ = answer(&core, s, &key, &host));
    }
}

fn reply(s: &mut TcpStream, code: u16, kind: &str, body: &str) -> Result<()> {
    write!(
        s,
        "HTTP/1.1 {code} .\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let code = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten();
        let code = code.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn answer(core: &Arc<Core>, stream: TcpStream, key: &str, host: &str) -> Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut s = stream.try_clone()?;
    let mut from = BufReader::with_capacity(64 << 10, stream);
    let mut head = vec![];
    loop {
        let mut line = String::new();
        if (&mut from).take(8 << 10).read_line(&mut line)? == 0 || head.len() > 60 {
            return Err(ErrorKind::InvalidData.into());
        }
        if line.trim_end().is_empty() {
            break;
        }
        head.push(line.trim_end().to_string());
    }
    let field = |k: &str| head.iter().skip(1).filter_map(|l| l.split_once(':')).find(|h| h.0.eq_ignore_ascii_case(k)).map_or("", |h| h.1.trim());
    let mut first = head.first().map_or("", |s| s).split(' ');
    let (method, target) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
    // Chặn trang lạ trỏ tên miền của nó về 127.0.0.1.
    if field("host") != host {
        return reply(&mut s, 403, "text/plain", "");
    }
    if (method, target) == ("GET", "/") {
        return reply(&mut s, 200, "text/html; charset=utf-8", PAGE);
    }
    if method != "POST" || field("x-khoa") != key {
        return reply(&mut s, 403, "text/plain", "");
    }
    let length: u64 = field("content-length").parse().unwrap_or(0);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let param = |k: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == k).map_or(String::new(), |p| decode(p.1));
    match path {
        "/luong" => {
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
            let id = core.view.join();
            while let Some(d) = core.view.next(id) {
                if s.write_all(&d).is_err() {
                    break;
                }
            }
            core.view.leave(id);
            Ok(())
        }
        "/gui" => {
            let ok = core.send_file(&param("may"), &param("ten"), length, &mut from.take(length));
            reply(&mut s, if ok { 200 } else { 502 }, "text/plain", "")
        }
        "/lenh" | "/cham" => {
            let mut body = vec![];
            from.take(length.min(256 << 10)).read_to_end(&mut body)?;
            let v: Value = serde_json::from_slice(&body).unwrap_or_default();
            let ok = if path == "/cham" { core.input(&v) } else { command(core, &v) };
            reply(&mut s, if ok { 200 } else { 409 }, "text/plain", "")
        }
        _ => reply(&mut s, 404, "text/plain", ""),
    }
}

fn command(core: &Core, v: &Value) -> bool {
    let id = v["id"].as_str().unwrap_or_default();
    let key = v["key"].as_u64().unwrap_or(u64::MAX);
    let existing = || core.path_of(key).filter(|p| p.exists());
    match v["lam"].as_str().unwrap_or_default() {
        "cho" => core.answer(key, v["co"] == true),
        "quen" => core.forget(id),
        "ten" => core.rename(id, v["ten"].as_str().unwrap_or_default()),
        "dung" => core.stop_cast(),
        "huy" => core.stop_transfer(key as u32),
        "mo" => return existing().map(|p| core.host.open(&p)).is_some(),
        "cho-chua" => return existing().map(|p| core.host.reveal(&p)).is_some(),
        "xoa" => return core.remove_entry(key, v["tep"] == true),
        "xoa-het" => core.clear_history(),
        "thu-muc" => {
            _ = std::fs::create_dir_all(&core.folder);
            core.host.open(&core.folder);
        }
        "bluetooth" => core.host.bluetooth_settings(),
        _ => return false,
    }
    true
}
