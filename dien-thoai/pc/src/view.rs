//! Đẩy trạng thái, hình và tiếng tới cửa sổ app. Cửa sổ mở sau vẫn có hình ngay nhờ giữ lại các
//! khung từ khung đầy đủ gần nhất, vì màn hình điện thoại đứng yên thì không có khung mới.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const MAX_WAITING: usize = 24 << 20;
const MAX_KEPT: usize = 32 << 20;

pub const ALIVE: u8 = 0;
pub const STATE: u8 = 1;
pub const VIDEO: u8 = 2;
pub const AUDIO: u8 = 3;
pub const BLANK: u8 = 4;

type Packet = Arc<[u8]>;

fn packet(kind: u8, data: &[u8]) -> Packet {
    [&[kind], &(data.len() as u32).to_be_bytes()[..], data].concat().into()
}

struct Window {
    id: u64,
    queue: VecDeque<Packet>,
    bytes: usize,
}

impl Window {
    fn push(&mut self, p: Packet) {
        self.bytes += p.len();
        self.queue.push_back(p);
    }
}

#[derive(Default)]
struct Inner {
    windows: Vec<Window>,
    next: u64,
    state: Option<Packet>,
    /// Cấu hình bộ tiếng, cửa sổ mở sau cũng cần.
    sound: Option<Packet>,
    kept: Vec<Packet>,
    kept_bytes: usize,
}

#[derive(Default)]
pub struct View {
    inner: Mutex<Inner>,
    wake: Condvar,
}

impl View {
    pub fn count(&self) -> usize {
        self.inner.lock().unwrap().windows.len()
    }

    pub fn join(&self) -> u64 {
        let mut g = self.inner.lock().unwrap();
        g.next += 1;
        let mut w = Window { id: g.next, queue: VecDeque::new(), bytes: 0 };
        g.state.iter().chain(&g.sound).chain(&g.kept).for_each(|p| w.push(p.clone()));
        g.windows.push(w);
        g.next
    }

    pub fn leave(&self, id: u64) {
        self.inner.lock().unwrap().windows.retain(|w| w.id != id);
    }

    fn all(&self, g: &mut Inner, p: Packet) {
        // Cửa sổ bị treo thì ngắt, trang sẽ tự nối lại.
        g.windows.retain(|w| w.bytes < MAX_WAITING);
        g.windows.iter_mut().for_each(|w| w.push(p.clone()));
        self.wake.notify_all();
    }

    pub fn state(&self, json: &str) {
        let p = packet(STATE, json.as_bytes());
        let mut g = self.inner.lock().unwrap();
        g.state = Some(p.clone());
        self.all(&mut g, p);
    }

    /// `data`: cờ (1 = khung đầy đủ), thời điểm 8 byte, rồi H.264.
    pub fn video(&self, data: &[u8]) {
        let p = packet(VIDEO, data);
        let mut g = self.inner.lock().unwrap();
        if data[0] & 1 == 1 {
            g.kept.clear();
            g.kept_bytes = 0;
        }
        if g.kept_bytes + p.len() <= MAX_KEPT {
            g.kept_bytes += p.len();
            g.kept.push(p.clone());
        }
        self.all(&mut g, p);
    }

    /// `data`: thời điểm 8 byte rồi AAC. Thời điểm toàn bit 1 nghĩa là phần sau là cấu hình.
    pub fn audio(&self, data: &[u8]) {
        let p = packet(AUDIO, data);
        let mut g = self.inner.lock().unwrap();
        if data[..8] == [255; 8] {
            g.sound = Some(p.clone());
        }
        self.all(&mut g, p);
    }

    /// Hết cast: quên hình cũ để không ai mở app sau còn thấy.
    pub fn blank(&self) {
        let mut g = self.inner.lock().unwrap();
        g.kept.clear();
        g.kept_bytes = 0;
        g.sound = None;
        self.all(&mut g, packet(BLANK, &[]));
    }

    /// Mọi gói đang chờ của một cửa sổ. None nghĩa là đã bị ngắt.
    pub fn next(&self, id: u64) -> Option<Vec<u8>> {
        let mut g = self.inner.lock().unwrap();
        loop {
            let w = g.windows.iter_mut().find(|w| w.id == id)?;
            if !w.queue.is_empty() {
                w.bytes = 0;
                return Some(w.queue.drain(..).flat_map(|p| p.to_vec()).collect());
            }
            let (back, timeout) = self.wake.wait_timeout(g, Duration::from_secs(2)).unwrap();
            g = back;
            if timeout.timed_out() {
                return Some(packet(ALIVE, &[]).to_vec());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_window_gets_frames_since_last_key() {
        let v = View::default();
        v.state("{}");
        v.video(&[1, 0xa1]);
        v.video(&[0, 0xa2]);
        v.video(&[1, 0xb1]);
        v.video(&[0, 0xb2]);
        let id = v.join();
        assert_eq!(v.next(id).unwrap(), [&packet(STATE, b"{}")[..], &packet(VIDEO, &[1, 0xb1]), &packet(VIDEO, &[0, 0xb2])].concat());
        v.blank();
        assert_eq!(v.next(id).unwrap(), packet(BLANK, &[]).to_vec());
        assert_eq!(v.next(v.join()).unwrap(), packet(STATE, b"{}").to_vec());
    }
}
