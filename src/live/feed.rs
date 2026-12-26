//! Hàng đợi giữa phần nén và phần gửi. Mạng chậm thì bỏ hình cũ, không bao giờ làm chậm máy phát.

use super::flv::{Packet, VIDEO};
use super::Fault;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Gói đợi lâu hơn mức này nghĩa là mạng không kịp: bỏ hình đang chờ, tiếp tục từ khung đầy đủ kế tiếp.
const MAX_DELAY: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Inner {
    queue: VecDeque<(Instant, Packet)>,
    need_key: bool,
    want_key: bool,
    closed: bool,
    fault: Option<Fault>,
}

#[derive(Default)]
pub struct Feed {
    inner: Mutex<Inner>,
    wake: Condvar,
    /// Số khung hình đã bỏ vì mạng chậm.
    pub lost: AtomicU64,
}

impl Feed {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn push(&self, packets: &mut Vec<Packet>) {
        let now = Instant::now();
        let mut g = self.lock();
        for p in packets.drain(..) {
            let picture = p.kind == VIDEO && !p.setup;
            if picture {
                if !g.need_key && g.queue.front().is_some_and(|q| now - q.0 > MAX_DELAY) {
                    let before = g.queue.len();
                    g.queue.retain(|q| q.1.kind != VIDEO || q.1.setup);
                    self.lost.fetch_add((before - g.queue.len()) as u64, Relaxed);
                    // Phần tiếng giữ lại được tính giờ lại, để không bị coi là trễ ngay lần sau.
                    g.queue.iter_mut().for_each(|q| q.0 = now);
                    g.need_key = true;
                    g.want_key = true;
                }
                if g.need_key && !p.key {
                    self.lost.fetch_add(1, Relaxed);
                    continue;
                }
                g.need_key = false;
            }
            g.queue.push_back((now, p));
        }
        self.wake.notify_all();
    }

    pub fn take_key_request(&self) -> bool {
        std::mem::take(&mut self.lock().want_key)
    }

    /// Mọi gói đang chờ; rỗng nếu hết `wait` mà chưa có gì. None nghĩa là đã đóng và đã lấy hết.
    pub fn take(&self, wait: Duration) -> Option<Vec<Packet>> {
        let g = self.lock();
        let (mut g, _) = self.wake.wait_timeout_while(g, wait, |g| g.queue.is_empty() && !g.closed).unwrap_or_else(|e| e.into_inner());
        if g.queue.is_empty() && g.closed {
            return None;
        }
        Some(g.queue.drain(..).map(|q| q.1).collect())
    }

    /// Phần nén báo không còn gì để gửi.
    pub fn close(&self) {
        self.lock().closed = true;
        self.wake.notify_all();
    }

    /// Phần gửi báo hỏng.
    pub fn fail(&self, fault: Fault) {
        self.lock().fault = Some(fault);
    }

    pub fn fault(&self) -> Option<Fault> {
        self.lock().fault.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::flv::AUDIO;

    fn p(kind: u8, key: bool, setup: bool, tag: u8) -> Packet {
        Packet { kind, time: 0, key, setup, body: vec![tag] }
    }

    #[test]
    fn slow_network_drops_pictures_but_keeps_sound_and_setup() {
        let f = Feed::default();
        f.push(&mut vec![p(VIDEO, false, true, 0), p(VIDEO, true, false, 1), p(AUDIO, false, false, 2)]);
        std::thread::sleep(MAX_DELAY + Duration::from_millis(50));
        f.push(&mut vec![p(VIDEO, false, false, 3), p(AUDIO, false, false, 4)]);
        assert!(f.take_key_request() && !f.take_key_request());
        f.push(&mut vec![p(VIDEO, true, false, 5), p(VIDEO, false, false, 6)]);
        let tags: Vec<u8> = f.take(Duration::ZERO).unwrap().iter().map(|p| p.body[0]).collect();
        assert_eq!(tags, [0, 2, 4, 5, 6]);
        assert_eq!(f.lost.load(Relaxed), 2);
        assert_eq!(f.take(Duration::ZERO).unwrap(), []);
        f.close();
        assert!(f.take(Duration::ZERO).is_none());
    }
}
