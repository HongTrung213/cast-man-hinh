//! Bản chạy trên Linux để thử trang xem: phát lặp một file H.264 và một file AAC (ADTS) như đang cast.
//! `cargo run -- hinh.h264 tieng.aac 30 1280 720`
//! Thêm `nen.rgb` (nền 1920×1080) thì gửi kèm mảnh nét gốc, với một ô vuông chạy theo `moving_box`;
//! `thu/trang-xem.js` dựng video tương ứng rồi so từng điểm ảnh trên trang xem.

use crate::tiles::{clear, Squeezer, Tiles};
use crate::{hub::Hub, mp4::*, server::Server};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SCENE: (u32, u32) = (1920, 1080);

/// Ô vuông 200×150 màu cam: đứng yên 2 giây, chạy ngang 2 giây, đứng yên, rồi nhảy về chỗ cũ sau 8 giây.
fn moving_box(frame: u64) -> (u32, u32, u32, u32) {
    let i = (frame % 240) as u32;
    (100 + i.clamp(60, 120) * 20 - 1200, 300, 200, 150)
}

fn cut(back: &[u8], (bx, by, bw, bh): (u32, u32, u32, u32), (x, y, w, h): (u32, u32, u32, u32)) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 3) as usize);
    for v in y..y + h {
        for u in x..x + w {
            let i = ((v * SCENE.0 + u) * 3) as usize;
            let inside = u >= bx && u < bx + bw && v >= by && v < by + bh;
            out.extend_from_slice(if inside { &[255, 128, 0] } else { &back[i..i + 3] });
        }
    }
    out
}

pub fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 6 {
        return eprintln!("Cách dùng: CastManHinh hinh.h264 tieng.aac fps rộng cao");
    }
    let (video, audio) = (std::fs::read(&a[1]).unwrap(), std::fs::read(&a[2]).unwrap());
    let n = |i: usize| a[i].parse::<u32>().unwrap();
    let (fps, size) = (n(3) as u64, (n(4), n(5)));
    // Mỗi khung bắt đầu bằng dấu ngăn AUD (NAL loại 9).
    let cuts: Vec<usize> = (0..video.len() - 5).filter(|&i| video[i..i + 4] == [0, 0, 0, 1] && video[i + 4] & 31 == 9).chain([video.len()]).collect();
    let frames: Vec<Picture> = cuts.windows(2).map(|w| parse(&video[w[0]..w[1]])).collect();
    let mut sounds = vec![];
    let mut at = 0;
    while at + 7 < audio.len() {
        let len = (audio[at + 3] as usize & 3) << 11 | (audio[at + 4] as usize) << 3 | audio[at + 5] as usize >> 5;
        sounds.push(&audio[at + 7..at + len]);
        at += len;
    }
    let hub = Arc::new(Hub::default());
    let (_server, port) = Server::start(hub.clone(), "123456".into()).unwrap();
    println!("http://localhost:{port}  mã 123456  ({} hình, {} tiếng)", frames.len(), sounds.len());
    let (sps, pps) = (frames[0].sps.clone().unwrap(), frames[0].pps.clone().unwrap());
    let back = a.get(6).map(|p| std::fs::read(p).unwrap());
    let clock = Instant::now();
    loop {
        hub.wait_for_viewer();
        hub.begin(&codec(&sps), size, &video_init(&sps, &pps, size), &audio_init());
        let base = clock.elapsed();
        let start = Instant::now();
        let (mut i, mut k) = (0u64, 0u64);
        let (mut tiles, squeezer, mut job) = (Tiles::new(SCENE, 0), Squeezer::new(|| {}), None);
        while hub.viewers() > 0 {
            std::thread::sleep(Duration::from_nanos(i * 1_000_000_000 / fps).saturating_sub(start.elapsed()));
            let f = &frames[i as usize % frames.len()];
            let t = (base.as_micros() as u64 * 9 / 100) + i * VIDEO_SCALE / fps;
            if let Some(back) = &back {
                let now = i * 1000 / fps;
                let (old, new) = (moving_box(i.max(1) - 1), moving_box(i));
                let mut stale = vec![];
                for b in [old, new].iter().filter(|_| old != new) {
                    tiles.touch((b.0 as i32, b.1 as i32, (b.0 + b.2) as i32, (b.1 + b.3) as i32), now, &mut stale);
                }
                if !stale.is_empty() {
                    hub.clear(&clear(t, &stale));
                }
                if hub.take_tiles_request() {
                    tiles.resend();
                }
                if let Some(png) = squeezer.take() {
                    let (run, time) = job.take().unwrap();
                    if tiles.finish(&run) {
                        hub.patch(&tiles.patch(&run, time, &png));
                    }
                }
                if job.is_none() {
                    if let Some(run) = tiles.next(now) {
                        let r = tiles.bounds(&run);
                        squeezer.push(cut(back, new, r), r.2, r.3);
                        job = Some((run, t));
                    }
                }
            }
            hub.video(&fragment(i as u32 + 1, t, (VIDEO_SCALE / fps) as u32, f.key, &[&f.data]), f.key);
            while k * AAC_FRAME * fps < i * AUDIO_SCALE {
                let t = base.as_micros() as u64 * 48 / 1000 + k * AAC_FRAME;
                hub.audio(&fragment(k as u32 + 1, t, AAC_FRAME as u32, true, &[sounds[k as usize % sounds.len()]]));
                k += 1;
            }
            i += 1;
        }
        hub.end();
    }
}
