//! Phần máy phát của giao thức RTMP: bắt tay, xin phát, gửi gói, trả lời ping.

use super::flv::{Packet, DATA};
use super::Fault;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};

/// Cỡ mẩu khi gửi. Mặc định của RTMP là 128 byte, quá vụn.
const CHUNK: usize = 4096;
/// Máy chủ chỉ gửi vài lệnh ngắn; dài hơn mức này là có gì đó sai.
const MAX_MESSAGE: usize = 1 << 20;

/// Đường truyền tới máy chủ. `set_waiting(false)`: đọc mà chưa có gì thì trả về WouldBlock ngay.
pub trait Link: Read + Write {
    fn set_waiting(&mut self, wait: bool) -> std::io::Result<()>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Amf {
    Number(f64),
    Bool(bool),
    Text(String),
    Object(Vec<(String, Amf)>),
    /// Giống Object nhưng ghi kèm số mục, dùng cho onMetaData.
    Map(Vec<(String, Amf)>),
    Null,
}

fn put_name(s: &str, out: &mut Vec<u8>) {
    out.extend((s.len() as u16).to_be_bytes());
    out.extend(s.as_bytes());
}

fn put(v: &Amf, out: &mut Vec<u8>) {
    match v {
        Amf::Number(n) => {
            out.push(0);
            out.extend(n.to_be_bytes());
        }
        Amf::Bool(b) => out.extend([1, *b as u8]),
        Amf::Text(s) => {
            out.push(2);
            put_name(s, out);
        }
        Amf::Null => out.push(5),
        Amf::Object(items) | Amf::Map(items) => {
            if matches!(v, Amf::Map(_)) {
                out.push(8);
                out.extend((items.len() as u32).to_be_bytes());
            } else {
                out.push(3);
            }
            for (k, v) in items {
                put_name(k, out);
                put(v, out);
            }
            out.extend([0, 0, 9]);
        }
    }
}

pub fn amf(values: &[Amf]) -> Vec<u8> {
    let mut out = vec![];
    values.iter().for_each(|v| put(v, &mut out));
    out
}

fn cut<'a>(d: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, rest) = d.split_at_checked(n)?;
    *d = rest;
    Some(head)
}

fn get_text(d: &mut &[u8]) -> Option<String> {
    let n = u16::from_be_bytes(cut(d, 2)?.try_into().ok()?) as usize;
    Some(String::from_utf8_lossy(cut(d, n)?).into_owned())
}

fn get(d: &mut &[u8], depth: u32) -> Option<Amf> {
    Some(match cut(d, 1)?[0] {
        0 => Amf::Number(f64::from_be_bytes(cut(d, 8)?.try_into().ok()?)),
        1 => Amf::Bool(cut(d, 1)?[0] != 0),
        2 => Amf::Text(get_text(d)?),
        5 | 6 => Amf::Null,
        kind @ (3 | 8) if depth < 8 => {
            if kind == 8 {
                cut(d, 4)?;
            }
            let mut items = vec![];
            loop {
                let name = get_text(d)?;
                if name.is_empty() && d.first() == Some(&9) {
                    cut(d, 1)?;
                    return Some(Amf::Object(items));
                }
                items.push((name, get(d, depth + 1)?));
            }
        }
        _ => return None,
    })
}

/// Đọc tới khi hết hoặc gặp kiểu lạ.
pub fn read_amf(mut d: &[u8]) -> Vec<Amf> {
    std::iter::from_fn(|| get(&mut d, 0)).collect()
}

fn field<'a>(values: &'a [Amf], name: &str) -> Option<&'a str> {
    values.iter().find_map(|v| match v {
        Amf::Object(items) => items.iter().find_map(|(k, v)| match v {
            Amf::Text(t) if k == name => Some(t.as_str()),
            _ => None,
        }),
        _ => None,
    })
}

#[derive(Default, Clone)]
struct Partial {
    length: usize,
    kind: u8,
    extended: bool,
    body: Vec<u8>,
}

struct Message {
    kind: u8,
    body: Vec<u8>,
}

/// Ghép các mẩu nhận được thành thông điệp.
struct Reader {
    buffer: Vec<u8>,
    chunk: usize,
    partial: HashMap<u32, Partial>,
}

impl Reader {
    /// Một thông điệp trọn vẹn, hoặc None nếu chưa đủ dữ liệu.
    fn next(&mut self) -> Result<Option<Message>, Fault> {
        while let Some((used, done)) = self.chunk()? {
            self.buffer.drain(..used);
            if done.is_some() {
                return Ok(done);
            }
        }
        Ok(None)
    }

    fn chunk(&mut self) -> Result<Option<(usize, Option<Message>)>, Fault> {
        let whole = self.buffer.len();
        let mut d = &self.buffer[..];
        let odd = || Fault::Net("Máy chủ trả lời không đúng chuẩn RTMP.".into());
        macro_rules! need {
            ($n:expr) => {
                match cut(&mut d, $n) {
                    Some(v) => v,
                    None => return Ok(None),
                }
            };
        }
        let first = need!(1)[0];
        let id = match first & 63 {
            0 => need!(1)[0] as u32 + 64,
            1 => {
                let b = need!(2);
                b[0] as u32 + b[1] as u32 * 256 + 64
            }
            n => n as u32,
        };
        let mut p = self.partial.get(&id).cloned().unwrap_or_default();
        let format = first >> 6;
        if format < 3 {
            let h = need!([11, 7, 3][format as usize]);
            p.extended = h[..3] == [255; 3];
            if format < 2 {
                p.length = u32::from_be_bytes([0, h[3], h[4], h[5]]) as usize;
                p.kind = h[6];
            }
        }
        if p.length > MAX_MESSAGE {
            return Err(odd());
        }
        if p.extended {
            need!(4);
        }
        let n = (p.length - p.body.len().min(p.length)).min(self.chunk);
        p.body.extend(need!(n));
        let used = whole - d.len();
        let done = (p.body.len() >= p.length).then(|| Message { kind: p.kind, body: std::mem::take(&mut p.body) });
        self.partial.insert(id, p);
        Ok(Some((used, done)))
    }
}

pub struct Publisher<L> {
    link: L,
    reader: Reader,
    /// Dữ liệu chờ ghi, gom lại để ít lần gọi hệ thống.
    out: Vec<u8>,
    stream: u32,
    /// Số byte đã nhận, đã báo nhận, và mức phải báo.
    received: (u32, u32, u32),
    /// Không để khóa lọt vào thông báo lỗi.
    key: String,
}

impl<L: Link> Publisher<L> {
    /// Bắt tay rồi xin phát. Trả về khi máy chủ đã đồng ý nhận hình.
    pub fn start(link: L, app: &str, url: &str, key: &str) -> Result<Self, Fault> {
        let reader = Reader { buffer: vec![], chunk: 128, partial: HashMap::new() };
        let mut p = Publisher { link, reader, out: vec![], stream: 0, received: (0, 0, u32::MAX), key: key.into() };
        p.handshake()?;
        let text = |s: &str| Amf::Text(s.into());
        p.message(2, 1, 0, 0, &(CHUNK as u32).to_be_bytes());
        let about = Amf::Object(vec![
            ("app".into(), text(app)), ("type".into(), text("nonprivate")), ("flashVer".into(), text("FMLE/3.0 (compatible; LivestreamManHinh)")),
            ("tcUrl".into(), text(url)),
        ]);
        p.command(0, &[text("connect"), Amf::Number(1.0), about]);
        p.answer(1.0)?;
        p.command(0, &[text("releaseStream"), Amf::Number(2.0), Amf::Null, text(key)]);
        p.command(0, &[text("FCPublish"), Amf::Number(3.0), Amf::Null, text(key)]);
        p.command(0, &[text("createStream"), Amf::Number(4.0), Amf::Null]);
        p.stream = match p.answer(4.0)?.get(3) {
            Some(Amf::Number(n)) => *n as u32,
            _ => 1,
        };
        p.command(p.stream, &[text("publish"), Amf::Number(5.0), Amf::Null, text(key), text("live")]);
        loop {
            let m = p.wait().map_err(|f| match f {
                // Nhiều máy chủ chỉ lẳng lặng ngắt khi khóa sai.
                Fault::Net(_) => Fault::Refused("Nền tảng ngắt kết nối khi xin phát. Hãy kiểm tra khóa stream.".into()),
                f => f,
            })?;
            let v = p.react(&m)?;
            if field(&v, "code") == Some("NetStream.Publish.Start") {
                return Ok(p);
            }
        }
    }

    fn handshake(&mut self) -> Result<(), Fault> {
        // C1: 4 byte thời gian, 4 byte không, rồi 1528 byte tùy ý.
        let mut hello = vec![3u8];
        hello.extend([0; 8]);
        hello.extend((0..1528u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8));
        self.link.write_all(&hello)?;
        self.link.flush()?;
        let mut answer = vec![0; 1 + 1536 * 2];
        self.link.read_exact(&mut answer)?;
        if answer[0] != 3 {
            return Err(Fault::Net("Máy chủ không nói RTMP.".into()));
        }
        self.link.write_all(&answer[1..1537])?;
        Ok(())
    }

    /// Ghi một thông điệp vào `out`, chia thành các mẩu.
    fn message(&mut self, channel: u8, kind: u8, stream: u32, time: u32, body: &[u8]) {
        // Quá khoảng 4,6 giờ thì thời gian không vừa 3 byte, phải ghi thêm 4 byte ở mỗi mẩu.
        let long = time >= 0xFF_FFFF;
        let out = &mut self.out;
        out.push(channel);
        out.extend(&time.min(0xFF_FFFF).to_be_bytes()[1..]);
        out.extend(&(body.len() as u32).to_be_bytes()[1..]);
        out.push(kind);
        out.extend(stream.to_le_bytes());
        for (i, part) in body.chunks(CHUNK).enumerate() {
            if i > 0 {
                out.push(0xC0 | channel);
            }
            if long {
                out.extend(time.to_be_bytes());
            }
            out.extend(part);
        }
    }

    fn command(&mut self, stream: u32, values: &[Amf]) {
        self.message(3, 20, stream, 0, &amf(values));
    }

    pub fn send(&mut self, p: &Packet) {
        let channel = if p.kind == super::flv::VIDEO { 6 } else { 4 };
        if p.kind == DATA {
            let body = [amf(&[Amf::Text("@setDataFrame".into())]), p.body.clone()].concat();
            self.message(channel, p.kind, self.stream, p.time, &body);
        } else {
            self.message(channel, p.kind, self.stream, p.time, &p.body);
        }
    }

    /// Đẩy mọi thứ đã gom ra mạng, trả về số byte.
    pub fn flush(&mut self) -> Result<usize, Fault> {
        let n = self.out.len();
        if n > 0 {
            self.link.write_all(&self.out)?;
            self.link.flush()?;
            self.out.clear();
        }
        Ok(n)
    }

    fn fill(&mut self) -> Result<(), std::io::Error> {
        let mut buf = [0; 4096];
        let n = self.link.read(&mut buf)?;
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        self.reader.buffer.extend(&buf[..n]);
        self.received.0 = self.received.0.wrapping_add(n as u32);
        if self.received.0.wrapping_sub(self.received.1) >= self.received.2 {
            self.received.1 = self.received.0;
            self.message(2, 3, 0, 0, &self.received.0.to_be_bytes());
        }
        Ok(())
    }

    fn wait(&mut self) -> Result<Message, Fault> {
        self.flush()?;
        loop {
            if let Some(m) = self.reader.next()? {
                return Ok(m);
            }
            self.fill()?;
            self.flush()?;
        }
    }

    /// Chờ câu trả lời cho lệnh số `id`.
    fn answer(&mut self, id: f64) -> Result<Vec<Amf>, Fault> {
        loop {
            let m = self.wait()?;
            let v = self.react(&m)?;
            if v.first() == Some(&Amf::Text("_result".into())) && v.get(1) == Some(&Amf::Number(id)) {
                return Ok(v);
            }
        }
    }

    /// Xử lý việc chung của mọi thông điệp. Trả về nội dung nếu là lệnh.
    fn react(&mut self, m: &Message) -> Result<Vec<Amf>, Fault> {
        let number = |at: usize| m.body.get(at..at + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap()));
        match m.kind {
            1 => self.reader.chunk = (number(0) as usize).clamp(1, MAX_MESSAGE),
            4 if m.body.starts_with(&[0, 6]) => {
                let pong = [&[0, 7], &number(2).to_be_bytes()[..]].concat();
                self.message(2, 4, 0, 0, &pong);
            }
            5 => self.received.2 = number(0).max(1),
            20 => {
                let v = read_amf(&m.body);
                let name = match v.first() {
                    Some(Amf::Text(t)) => t.as_str(),
                    _ => "",
                };
                // Máy chủ nào không hiểu releaseStream (2) hay FCPublish (3) thì báo lỗi hai lệnh đó, không sao cả.
                let optional = matches!(v.get(1), Some(Amf::Number(n)) if *n == 2.0 || *n == 3.0);
                if (name == "_error" && !optional) || (name == "onStatus" && field(&v, "level") == Some("error")) {
                    let why = field(&v, "description").or(field(&v, "code")).unwrap_or("không rõ lý do");
                    let mut why: String = why.chars().take(200).collect();
                    if !self.key.is_empty() {
                        why = why.replace(&self.key, "(khóa)");
                    }
                    return Err(Fault::Refused(format!("Nền tảng từ chối: {}", why.trim())));
                }
                return Ok(v);
            }
            _ => {}
        }
        Ok(vec![])
    }

    /// Đọc những gì máy chủ vừa gửi, không chờ.
    pub fn poll(&mut self) -> Result<(), Fault> {
        self.link.set_waiting(false)?;
        let result = loop {
            match self.fill() {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break Ok(()),
                Err(e) => break Err(e),
            }
        };
        self.link.set_waiting(true)?;
        // Lời từ chối có thể tới ngay trước khi bị ngắt, nên đọc nó trước khi báo lỗi mạng.
        while let Some(m) = self.reader.next()? {
            self.react(&m)?;
        }
        result?;
        self.flush()?;
        Ok(())
    }

    /// Báo kết thúc để nền tảng dừng ngay thay vì chờ.
    pub fn finish(mut self) {
        let key = Amf::Text(self.key.clone());
        self.command(0, &[Amf::Text("FCUnpublish".into()), Amf::Number(6.0), Amf::Null, key]);
        self.command(0, &[Amf::Text("deleteStream".into()), Amf::Number(7.0), Amf::Null, Amf::Number(self.stream as f64)]);
        _ = self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Result;

    /// Máy chủ giả: trả lần lượt những gì đã soạn sẵn, rồi "chưa có gì".
    #[derive(Default)]
    struct Fake {
        input: Vec<u8>,
        output: Vec<u8>,
    }

    impl Read for Fake {
        fn read(&mut self, b: &mut [u8]) -> Result<usize> {
            // Nhỏ giọt từng ít một, để thử việc ghép mẩu.
            let n = b.len().min(self.input.len()).min(if b.len() > 4096 { 4096 } else { 7 });
            b[..n].copy_from_slice(&self.input[..n]);
            self.input.drain(..n);
            Ok(n)
        }
    }

    impl Write for Fake {
        fn write(&mut self, b: &[u8]) -> Result<usize> {
            self.output.extend(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    impl Link for Fake {
        fn set_waiting(&mut self, _: bool) -> Result<()> {
            Ok(())
        }
    }

    /// Dùng chính phần ghi của Publisher để soạn lời máy chủ, với cỡ mẩu 4096.
    fn server(messages: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let reader = Reader { buffer: vec![], chunk: 128, partial: HashMap::new() };
        let mut p = Publisher { link: Fake::default(), reader, out: vec![3], stream: 0, received: (0, 0, u32::MAX), key: String::new() };
        p.out.extend([0; 3072]);
        p.message(2, 1, 0, 0, &(CHUNK as u32).to_be_bytes());
        messages.iter().for_each(|(k, b)| p.message(3, *k, 0, 0, b));
        p.out
    }

    fn status(level: &str, code: &str, why: &str) -> (u8, Vec<u8>) {
        let t = |s: &str| Amf::Text(s.into());
        let info = Amf::Object(vec![("level".into(), t(level)), ("code".into(), t(code)), ("description".into(), t(why))]);
        (20, amf(&[t("onStatus"), Amf::Number(0.0), Amf::Null, info]))
    }

    fn result(id: f64, extra: Amf) -> (u8, Vec<u8>) {
        (20, amf(&[Amf::Text("_result".into()), Amf::Number(id), Amf::Null, extra]))
    }

    #[test]
    fn publishes_and_answers_ping() {
        let ping = (4, vec![0, 6, 1, 2, 3, 4]);
        let input = server(&[result(1.0, Amf::Null), ping, result(4.0, Amf::Number(9.0)), status("status", "NetStream.Publish.Start", "ok")]);
        let p = Publisher::start(Fake { input, output: vec![] }, "live2", "rtmp://x/live2", "abc").unwrap();
        assert_eq!(p.stream, 9);
        assert!(p.link.output.windows(6).any(|w| w == [0, 7, 1, 2, 3, 4]));
    }

    #[test]
    fn refusal_hides_the_key() {
        let input = server(&[result(1.0, Amf::Null), result(4.0, Amf::Number(1.0)), status("error", "NetStream.Publish.BadName", "bad secret-key!")]);
        let Err(e) = Publisher::start(Fake { input, output: vec![] }, "a", "b", "secret-key") else { panic!() };
        assert_eq!(e, Fault::Refused("Nền tảng từ chối: bad (khóa)!".into()));
        let input = server(&[result(1.0, Amf::Null), result(4.0, Amf::Number(1.0))]);
        assert!(matches!(Publisher::start(Fake { input, output: vec![] }, "a", "b", "k"), Err(Fault::Refused(_))));
    }

    #[test]
    fn long_streams_round_trip_past_the_24_bit_clock() {
        let reader = Reader { buffer: vec![], chunk: CHUNK, partial: HashMap::new() };
        let mut p = Publisher { link: Fake::default(), reader, out: vec![], stream: 1, received: (0, 0, u32::MAX), key: String::new() };
        let body: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
        for time in [5, 0xFF_FFFF, 0x1234_5678] {
            p.send(&Packet { kind: 9, time, key: true, setup: false, body: body.clone() });
        }
        p.reader.buffer = std::mem::take(&mut p.out);
        for _ in 0..3 {
            let m = p.reader.next().unwrap().unwrap();
            assert!(m.kind == 9 && m.body == body);
        }
        assert!(p.reader.next().unwrap().is_none() && p.reader.buffer.is_empty());
    }

    #[test]
    fn broken_amf_does_not_panic() {
        assert_eq!(read_amf(&[2, 0, 9, 1]), []);
        assert_eq!(read_amf(&[3; 50]), []);
    }
}
