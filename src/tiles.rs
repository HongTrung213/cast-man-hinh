//! Hình không mất điểm ảnh nào cho phần màn hình đang đứng yên.
//!
//! Video luôn chở toàn bộ màn hình. Màn hình được chia thành ô vuông; ô nào không đổi trong `SETTLE` thì được
//! gửi thêm một lần dưới dạng PNG đúng độ phân giải gốc, và trang xem đặt nó đè lên video. Ô vừa đổi thì trang
//! gỡ mảnh đó xuống đúng lúc khung video có thay đổi hiện ra. Nhờ vậy chữ đứng yên nét như bản gốc, còn phần
//! đang chuyển động vẫn chỉ tốn băng thông của video.

use std::sync::mpsc::{channel, Receiver, Sender};

pub const TILE: u32 = 128;
/// Số ô liền nhau tối đa trong một mảnh.
pub const RUN: u32 = 8;
/// Mili giây. Con trỏ gõ chữ nháy mỗi 530 ms, nên ô có nó không bao giờ bị gửi đi gửi lại.
pub const SETTLE: u64 = 600;

#[derive(Clone, Copy, Default)]
struct Cell {
    changed: u64,
    /// Đếm số lần đổi, để biết hình vừa lấy còn đúng không.
    version: u32,
    sent: bool,
}

/// Vài ô liền nhau trên một hàng.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub col: u32,
    pub row: u32,
    versions: Vec<u32>,
}

impl Run {
    /// Màn hình đã đổi cỡ nên mảnh này chắc chắn không dùng được.
    pub fn void(&mut self) {
        (self.col, self.row) = (0, 0);
        self.versions.clear();
    }
}

pub struct Tiles {
    pub size: (u32, u32),
    cols: u32,
    cells: Vec<Cell>,
    scan: usize,
}

impl Tiles {
    pub fn new(size: (u32, u32), now: u64) -> Self {
        let (cols, rows) = (size.0.div_ceil(TILE), size.1.div_ceil(TILE));
        Tiles { size, cols, cells: vec![Cell { changed: now, ..Cell::default() }; (cols * rows) as usize], scan: 0 }
    }

    /// Vùng (trái, trên, phải, dưới) vừa đổi. Các ô mà máy thu đang giữ bản cũ được thêm vào `stale`.
    pub fn touch(&mut self, (l, t, r, b): (i32, i32, i32, i32), now: u64, stale: &mut Vec<(u8, u8)>) {
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        let (l, t, r, b) = (l.clamp(0, w) as u32, t.clamp(0, h) as u32, r.clamp(0, w) as u32, b.clamp(0, h) as u32);
        if l >= r || t >= b {
            return;
        }
        for row in t / TILE..=(b - 1) / TILE {
            for col in l / TILE..=(r - 1) / TILE {
                let c = &mut self.cells[(row * self.cols + col) as usize];
                c.changed = now;
                c.version = c.version.wrapping_add(1);
                if std::mem::take(&mut c.sent) {
                    stale.push((col as u8, row as u8));
                }
            }
        }
    }

    /// Có máy mới vào xem: gửi lại từ đầu.
    pub fn resend(&mut self) {
        self.cells.iter_mut().for_each(|c| c.sent = false);
    }

    /// Còn ô nào chưa gửi không, kể cả ô chưa đủ yên.
    pub fn pending(&self) -> bool {
        self.cells.iter().any(|c| !c.sent)
    }

    /// Mảnh kế tiếp nên gửi.
    pub fn next(&mut self, now: u64) -> Option<Run> {
        let ready = |c: &Cell| !c.sent && now.saturating_sub(c.changed) >= SETTLE;
        let n = self.cells.len();
        let at = (0..n).map(|i| (self.scan + i) % n).find(|&i| ready(&self.cells[i]))?;
        let left = self.cols as usize - at % self.cols as usize;
        let versions: Vec<u32> = self.cells[at..at + left.min(RUN as usize)].iter().take_while(|c| ready(c)).map(|c| c.version).collect();
        self.scan = (at + versions.len()) % n;
        Some(Run { col: at as u32 % self.cols, row: at as u32 / self.cols, versions })
    }

    /// (x, y, rộng, cao) theo điểm ảnh.
    pub fn bounds(&self, r: &Run) -> (u32, u32, u32, u32) {
        let (x, y) = (r.col * TILE, r.row * TILE);
        (x, y, (r.versions.len() as u32 * TILE).min(self.size.0 - x), TILE.min(self.size.1 - y))
    }

    /// Gọi khi mảnh đã nén xong. Trả về false nếu trong lúc đó màn hình đã đổi, tức là phải bỏ mảnh này.
    pub fn finish(&mut self, r: &Run) -> bool {
        let at = (r.row * self.cols + r.col) as usize;
        let Some(cells) = self.cells.get_mut(at..at + r.versions.len()) else { return false };
        let good = !cells.is_empty() && cells.iter().zip(&r.versions).all(|(c, &v)| c.version == v);
        if good {
            cells.iter_mut().for_each(|c| c.sent = true);
        }
        good
    }

    /// `time` theo thang 90 kHz của video.
    pub fn patch(&self, r: &Run, time: u64, png: &[u8]) -> Vec<u8> {
        let mut p = time.to_be_bytes().to_vec();
        p.extend((self.size.0 as u16).to_be_bytes());
        p.extend((self.size.1 as u16).to_be_bytes());
        p.extend([r.col as u8, r.row as u8]);
        p.extend_from_slice(png);
        p
    }
}

/// Lệnh gỡ các ô đã cũ kể từ khung hình ở `time`.
pub fn clear(time: u64, stale: &[(u8, u8)]) -> Vec<u8> {
    let mut p = time.to_be_bytes().to_vec();
    p.extend(stale.iter().flat_map(|c| [c.0, c.1]));
    p
}

fn squeeze(rgb: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_adaptive_filter(png::AdaptiveFilterType::Adaptive);
    let done = e.write_header().and_then(|mut w| w.write_image_data(rgb));
    debug_assert!(done.is_ok());
    drop(done);
    out
}

/// Nén PNG ở một thread ưu tiên thấp, để không làm trễ nhịp chụp hình. Thread tự thoát khi bỏ `Squeezer`.
pub struct Squeezer {
    to: Sender<(Vec<u8>, u32, u32)>,
    from: Receiver<Vec<u8>>,
}

impl Squeezer {
    pub fn new(prepare: impl FnOnce() + Send + 'static) -> Self {
        let (to, jobs) = channel::<(Vec<u8>, u32, u32)>();
        let (done, from) = channel();
        std::thread::spawn(move || {
            prepare();
            for (rgb, w, h) in jobs {
                if done.send(squeeze(&rgb, w, h)).is_err() {
                    return;
                }
            }
        });
        Squeezer { to, from }
    }

    pub fn push(&self, rgb: Vec<u8>, w: u32, h: u32) {
        _ = self.to.send((rgb, w, h));
    }

    pub fn take(&self) -> Option<Vec<u8>> {
        self.from.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_still_tiles_once_and_recalls_changed_ones() {
        let mut t = Tiles::new((1920, 1080), 0);
        let mut stale = vec![];
        assert_eq!(t.next(SETTLE - 1), None);
        let mut covered = 0;
        while let Some(r) = t.next(SETTLE) {
            let (_, _, w, h) = t.bounds(&r);
            covered += w * h;
            assert!(t.finish(&r));
        }
        assert_eq!(covered, 1920 * 1080);
        assert!(!t.pending());
        t.touch((120, 0, 130, 10), 1000, &mut stale); // nằm vắt qua hai ô
        assert_eq!(stale, [(0, 0), (1, 0)]);
        assert!(t.pending() && t.next(1000).is_none());
        t.touch((0, 0, 5, 5), 1100, &mut stale);
        assert_eq!(stale.len(), 2); // chưa gửi lại thì không cần gỡ lần nữa
        t.touch((-50, -50, 0, 0), 1100, &mut stale);
        assert_eq!(stale.len(), 2);
    }

    #[test]
    fn drops_a_patch_that_went_out_of_date() {
        let mut t = Tiles::new((300, 100), 0);
        let r = t.next(SETTLE).unwrap();
        assert_eq!(t.bounds(&r), (0, 0, 300, 100));
        t.touch((299, 99, 300, 100), 700, &mut vec![]);
        assert!(!t.finish(&r));
        assert_eq!(t.bounds(&t.clone_run(700)), (0, 0, 256, 100));
    }

    impl Tiles {
        fn clone_run(&self, now: u64) -> Run {
            Tiles { size: self.size, cols: self.cols, cells: self.cells.clone(), scan: 0 }.next(now).unwrap()
        }
    }

    #[test]
    fn png_keeps_every_pixel() {
        let rgb: Vec<u8> = (0..100 * 50 * 3).map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let s = Squeezer::new(|| {});
        s.push(rgb.clone(), 100, 50);
        let packed = s.from.recv().unwrap();
        let mut r = png::Decoder::new(&packed[..]).read_info().unwrap();
        let mut back = vec![0; r.output_buffer_size()];
        r.next_frame(&mut back).unwrap();
        assert_eq!(back, rgb);
    }
}
