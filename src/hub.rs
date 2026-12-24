//! Trạm trung chuyển: phần nén bỏ gói vào, mỗi máy thu có một hàng đợi riêng.
//! Máy thu nào chậm thì chỉ máy đó bị bỏ hình, không bao giờ làm chậm máy phát.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const MAX_VIEWERS: usize = 4;
/// Hàng đợi cũ hơn mức này nghĩa là mạng không kịp: bỏ hết và chờ khung hình đầy đủ kế tiếp.
const MAX_DELAY: Duration = Duration::from_millis(700);
const HEARTBEAT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum Kind {
    Alive = 0,
    Config = 1,
    VideoInit = 2,
    AudioInit = 3,
    Video = 4,
    Audio = 5,
    Notice = 6,
}

/// Mỗi gói: loại (1 byte), độ dài (4 byte, big-endian), nội dung.
fn packet(kind: Kind, data: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(data.len() + 5);
    p.push(kind as u8);
    p.extend((data.len() as u32).to_be_bytes());
    p.extend_from_slice(data);
    p
}

struct Viewer {
    id: u64,
    queue: VecDeque<(Instant, Arc<[u8]>)>,
    need_key: bool,
}

#[derive(Default)]
struct Inner {
    closed: bool,
    /// Thông số và đoạn mở đầu của lượt cast hiện tại, gửi cho máy thu vào sau.
    header: Option<Arc<[u8]>>,
    viewers: Vec<Viewer>,
    next_id: u64,
    want_key: bool,
}

#[derive(Default)]
pub struct Hub {
    inner: Mutex<Inner>,
    wake: Condvar,
    pub sent: AtomicU64,
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn viewers(&self) -> usize {
        self.lock().viewers.len()
    }

    /// Ngủ hẳn cho tới khi có máy thu, không tốn CPU.
    pub fn wait_for_viewer(&self) {
        let mut g = self.lock();
        while g.viewers.is_empty() {
            g = self.wake.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn is_open(&self) -> bool {
        !self.lock().closed
    }

    /// Đóng thì ngắt mọi máy đang xem.
    pub fn set_open(&self, open: bool) {
        let mut g = self.lock();
        g.closed = !open;
        if !open {
            g.viewers.clear();
        }
        self.wake.notify_all();
    }

    /// Ngắt mọi máy đang xem, vẫn nhận kết nối mới.
    pub fn kick(&self) {
        self.lock().viewers.clear();
        self.wake.notify_all();
    }

    pub fn join(&self) -> Option<u64> {
        let mut g = self.lock();
        if g.closed || g.viewers.len() >= MAX_VIEWERS {
            return None;
        }
        g.next_id += 1;
        let id = g.next_id;
        let queue = g.header.iter().map(|h| (Instant::now(), h.clone())).collect();
        g.viewers.push(Viewer { id, queue, need_key: true });
        g.want_key = true;
        self.wake.notify_all();
        Some(id)
    }

    pub fn leave(&self, id: u64) {
        self.lock().viewers.retain(|v| v.id != id);
    }

    /// Bộ nén gọi để biết có cần chèn khung hình đầy đủ không.
    pub fn take_key_request(&self) -> bool {
        std::mem::take(&mut self.lock().want_key)
    }

    pub fn begin(&self, codec: &str, size: (u32, u32), video_init: &[u8], audio_init: &[u8]) {
        let config = format!(r#"{{"codec":"{codec}","w":{},"h":{}}}"#, size.0, size.1);
        let header: Arc<[u8]> =
            [packet(Kind::Config, config.as_bytes()), packet(Kind::VideoInit, video_init), packet(Kind::AudioInit, audio_init)].concat().into();
        let mut g = self.lock();
        for v in &mut g.viewers {
            v.queue.clear();
            v.queue.push_back((Instant::now(), header.clone()));
            v.need_key = true;
        }
        g.header = Some(header);
        self.wake.notify_all();
    }

    pub fn end(&self) {
        self.lock().header = None;
    }

    pub fn video(&self, data: &[u8], key: bool) {
        let p: Arc<[u8]> = packet(Kind::Video, data).into();
        let now = Instant::now();
        let mut g = self.lock();
        let mut late = false;
        for v in &mut g.viewers {
            if v.queue.front().is_some_and(|q| now - q.0 > MAX_DELAY) && !v.need_key {
                v.queue.clear();
                v.need_key = true;
            }
            if v.need_key && !key {
                late = true;
                continue;
            }
            v.need_key = false;
            v.queue.push_back((now, p.clone()));
        }
        g.want_key |= late;
        self.wake.notify_all();
    }

    pub fn audio(&self, data: &[u8]) {
        let p: Arc<[u8]> = packet(Kind::Audio, data).into();
        let now = Instant::now();
        let mut g = self.lock();
        g.viewers.iter_mut().filter(|v| !v.need_key).for_each(|v| v.queue.push_back((now, p.clone())));
        self.wake.notify_all();
    }

    pub fn notice(&self, text: &str) {
        let p: Arc<[u8]> = packet(Kind::Notice, text.as_bytes()).into();
        let mut g = self.lock();
        g.viewers.iter_mut().for_each(|v| v.queue.push_back((Instant::now(), p.clone())));
        self.wake.notify_all();
    }

    /// Dữ liệu kế tiếp cho một máy thu, gộp mọi gói đang chờ. None nghĩa là đã bị ngắt.
    pub fn next(&self, id: u64) -> Option<Vec<u8>> {
        let until = Instant::now() + HEARTBEAT;
        let mut g = self.lock();
        loop {
            let v = g.viewers.iter_mut().find(|v| v.id == id)?;
            if !v.queue.is_empty() {
                let out: Vec<u8> = v.queue.drain(..).flat_map(|q| q.1.to_vec()).collect();
                self.sent.fetch_add(out.len() as u64, Relaxed);
                return Some(out);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Some(packet(Kind::Alive, &[]));
            }
            g = self.wake.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_viewer_starts_with_header_and_keyframe() {
        let hub = Hub::default();
        hub.begin("avc1.640020", (2, 2), b"VI", b"AI");
        let id = hub.join().unwrap();
        assert!(hub.take_key_request() && !hub.take_key_request());
        hub.audio(b"som");
        hub.video(b"phu", false);
        assert!(hub.take_key_request());
        hub.video(b"KEY", true);
        hub.audio(b"tieng");
        let got = hub.next(id).unwrap();
        let has = |s: &[u8]| got.windows(s.len()).any(|w| w == s);
        assert!(has(b"VI") && has(b"KEY") && has(b"tieng") && !has(b"phu") && !has(b"som"));
    }

    #[test]
    fn slow_viewer_drops_to_next_keyframe() {
        let hub = Hub::default();
        let id = hub.join().unwrap();
        hub.video(b"K1", true);
        std::thread::sleep(MAX_DELAY + Duration::from_millis(50));
        hub.video(b"p2", false);
        assert!(hub.take_key_request());
        hub.video(b"K3", true);
        assert_eq!(hub.next(id).unwrap(), packet(Kind::Video, b"K3"));
    }

    #[test]
    fn closing_disconnects_everyone() {
        let hub = Hub::default();
        let id = hub.join().unwrap();
        hub.set_open(false);
        assert!(hub.next(id).is_none() && hub.join().is_none());
    }
}
