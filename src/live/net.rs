//! Địa chỉ của từng nền tảng, và kết nối có mã hóa (RTMPS) tới đó.

use super::feed::Feed;
use super::rtmp::{Link, Publisher};
use super::settings::Platform;
use super::Fault;
use std::io::{Read, Result, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// Đường truyền không nhúc nhích trong chừng này thì coi là đã rớt.
const STALL: Duration = Duration::from_secs(10);

pub enum Stream {
    Plain(TcpStream),
    #[cfg(windows)]
    Secure(Box<native_tls::TlsStream<TcpStream>>),
}

impl Stream {
    fn open(host: &str, port: u16, secure: bool) -> std::result::Result<Self, Fault> {
        let unknown = |_| Fault::Net("Không tìm thấy máy chủ. Hãy kiểm tra kết nối Internet.".into());
        let mut last = Fault::Net("Không tìm thấy máy chủ.".into());
        for address in (host, port).to_socket_addrs().map_err(unknown)? {
            match TcpStream::connect_timeout(&address, Duration::from_secs(5)) {
                Ok(s) => {
                    s.set_read_timeout(Some(STALL))?;
                    s.set_write_timeout(Some(STALL))?;
                    s.set_nodelay(true)?;
                    return if secure { Self::secure(host, s) } else { Ok(Stream::Plain(s)) };
                }
                Err(e) => last = e.into(),
            }
        }
        Err(last)
    }

    #[cfg(windows)]
    fn secure(host: &str, s: TcpStream) -> std::result::Result<Self, Fault> {
        let broken = |e: &dyn std::fmt::Display| Fault::Net(format!("Không lập được kết nối mã hóa: {e}"));
        let tls = native_tls::TlsConnector::new().map_err(|e| broken(&e))?;
        Ok(Stream::Secure(Box::new(tls.connect(host, s).map_err(|e| broken(&e))?)))
    }

    #[cfg(not(windows))]
    fn secure(_: &str, _: TcpStream) -> std::result::Result<Self, Fault> {
        Err(Fault::Net("Bản Linux chỉ để thử, không có RTMPS.".into()))
    }

    fn tcp(&self) -> &TcpStream {
        match self {
            Stream::Plain(s) => s,
            #[cfg(windows)]
            Stream::Secure(s) => s.get_ref(),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        match self {
            Stream::Plain(s) => s.read(b),
            #[cfg(windows)]
            Stream::Secure(s) => s.read(b),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> Result<usize> {
        match self {
            Stream::Plain(s) => s.write(b),
            #[cfg(windows)]
            Stream::Secure(s) => s.write(b),
        }
    }

    fn flush(&mut self) -> Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            #[cfg(windows)]
            Stream::Secure(s) => s.flush(),
        }
    }
}

impl Link for Stream {
    fn set_waiting(&mut self, wait: bool) -> Result<()> {
        self.tcp().set_nonblocking(!wait)
    }
}

/// (có mã hóa, máy chủ, cổng, app) của một địa chỉ rtmp:// hoặc rtmps://.
fn split(url: &str) -> Option<(bool, &str, u16, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let secure = match scheme {
        "rtmps" => true,
        "rtmp" => false,
        _ => return None,
    };
    let (place, app) = rest.split_once('/')?;
    let (host, port) = match place.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (place, if secure { 443 } else { 1935 }),
    };
    let app = app.trim_end_matches('/');
    (!host.is_empty() && !app.is_empty()).then_some((secure, host, port, app))
}

/// Twitch có nhiều cụm máy chủ; hỏi Twitch xem cụm nào gần nhất, giống cách OBS làm.
fn twitch() -> std::result::Result<String, Fault> {
    const HOST: &str = "ingest.twitch.tv";
    let mut s = Stream::open(HOST, 443, true)?;
    // HTTP/1.0 để máy chủ không chia nhỏ phần trả lời.
    s.write_all(format!("GET /ingests HTTP/1.0\r\nHost: {HOST}\r\nAccept: application/json\r\nConnection: close\r\n\r\n").as_bytes())?;
    s.flush()?;
    let mut page = vec![];
    // Máy chủ có thể ngắt mà không chào; có đủ địa chỉ là được.
    _ = s.take(1 << 20).read_to_end(&mut page);
    nearest_twitch(&String::from_utf8_lossy(&page)).ok_or(Fault::Net("Twitch không cho biết địa chỉ máy chủ.".into()))
}

/// Địa chỉ RTMPS đầu tiên trong danh sách, vì Twitch xếp cụm nên dùng lên đầu.
fn nearest_twitch(page: &str) -> Option<String> {
    let rest = &page[page.find("\"url_template_secure\"")? + 21..];
    let url = rest.trim_start_matches([' ', ':']).strip_prefix('"')?.split('"').next()?.replace("\\/", "/");
    let url = url.strip_suffix("/{stream_key}")?;
    // Chỉ gửi khóa tới máy chủ của Twitch.
    let (secure, host, _, _) = split(url)?;
    (secure && (host.ends_with(".live-video.net") || host.ends_with(".twitch.tv"))).then(|| url.into())
}

pub fn server(p: Platform) -> std::result::Result<String, Fault> {
    match p {
        Platform::YouTube => Ok("rtmps://a.rtmps.youtube.com:443/live2".into()),
        Platform::Facebook => Ok("rtmps://rtmp-api.facebook.com:443/rtmp".into()),
        Platform::Twitch => twitch(),
    }
}

pub fn connect(url: &str, key: &str) -> std::result::Result<Publisher<Stream>, Fault> {
    let (secure, host, port, app) = split(url).ok_or(Fault::Refused("Địa chỉ máy chủ không đúng.".into()))?;
    Publisher::start(Stream::open(host, port, secure)?, app, url.trim_end_matches('/'), key)
}

/// Chạy ở thread riêng: gửi mọi gói trong `feed` cho tới khi nó đóng hoặc mạng hỏng.
pub fn pump(mut to: Publisher<Stream>, feed: &Feed, sent: &AtomicU64) {
    let mut run = || {
        while let Some(packets) = feed.take(Duration::from_millis(500)) {
            packets.iter().for_each(|p| to.send(p));
            sent.fetch_add(to.flush()? as u64, Relaxed);
            to.poll()?;
        }
        Ok(())
    };
    match run() {
        Ok(()) => to.finish(),
        Err(fault) => feed.fail(fault),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_addresses() {
        assert_eq!(split("rtmps://a.b:443/live2"), Some((true, "a.b", 443, "live2")));
        assert_eq!(split("rtmp://a.b/app/"), Some((false, "a.b", 1935, "app")));
        assert_eq!(split("https://a.b/app"), None);
        assert_eq!(split("rtmp://a.b"), None);
    }

    #[test]
    fn picks_the_first_secure_twitch_server_only() {
        let page = r#"{"ingests":[{"url_template":"rtmp:\/\/sin.contribute.live-video.net\/app\/{stream_key}","url_template_secure": "rtmps:\/\/sin.contribute.live-video.net:443\/app\/{stream_key}"},{}]}"#;
        assert_eq!(nearest_twitch(page).unwrap(), "rtmps://sin.contribute.live-video.net:443/app");
        assert_eq!(nearest_twitch(&page.replace("live-video.net", "vi-du.com")), None);
        assert_eq!(nearest_twitch("HTTP/1.0 500"), None);
    }
}
