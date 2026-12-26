//! `LivestreamManHinh.exe --test [giây]`: chụp và nén như lúc phát thật nhưng ghi vào thu-livestream.flv thay vì gửi đi,
//! rồi ghi bao-cao-livestream.txt.
//! Thêm `gia` thì dùng hình vẽ sẵn thay cho màn hình. Thêm một địa chỉ rtmp:// thì gửi tới máy chủ đó với khóa `thu`.

use super::streamer::{format, options, Control, AUDIO_RATE};
use crate::live::feed::Feed;
use crate::live::flv::{self, Muxer, AUDIO, VIDEO};
use crate::live::net;
use crate::live::settings::{output, Output, Platform, PRESETS};
use crate::win::encoder::{memory_sample, AudioEncoder, VideoEncoder};
use crate::win::selftest::{cpu_seconds, ram_mb};
use crate::win::system;
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;

pub fn run(args: &[String]) -> i32 {
    let seconds = args.first().and_then(|s| s.parse().ok()).unwrap_or(10);
    let fake = args.iter().any(|a| a == "gia");
    let url = args.iter().find(|a| a.contains("://"));
    let mut log = String::new();
    let ok = test(&mut log, seconds, fake, url).unwrap_or_else(|why| {
        _ = writeln!(log, "Loi: {why}");
        false
    });
    _ = writeln!(log, "{}", if ok { "DAT" } else { "KHONG DAT" });
    print!("{log}");
    _ = std::fs::write("bao-cao-livestream.txt", log);
    !ok as i32
}

fn test(log: &mut String, seconds: u64, fake: bool, url: Option<&String>) -> Result<bool, String> {
    unsafe {
        _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE).map_err(|e| e.to_string())?;
    }
    let screens = system::screens();
    _ = writeln!(log, "Man hinh {screens:?}");
    let o = output(screens.first().copied().unwrap_or((1920, 1080)), &PRESETS[0], Platform::YouTube);
    _ = writeln!(log, "Dat {o:?}");
    let to = url.map(|u| net::connect(u, "thu")).transpose().map_err(|e| e.to_string())?;
    let (feed, sent, c) = (Feed::default(), AtomicU64::new(0), Control::new());
    let (cpu, started) = (cpu_seconds(), Instant::now());
    let (result, packets, ram) = std::thread::scope(|s| {
        let c = &c;
        let feed = &feed;
        let sent = &sent;
        let source = s.spawn(move || {
            unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
            let r = if fake { draw(c, &o, feed, seconds) } else { c.capture(0, &o, feed, 0) };
            feed.close();
            r
        });
        let mut all = vec![];
        if !fake {
            s.spawn(move || {
                std::thread::sleep(Duration::from_secs(seconds));
                c.stop();
            });
        }
        if let Some(to) = to {
            net::pump(to, feed, sent);
        } else {
            while let Some(mut p) = feed.take(Duration::from_millis(500)) {
                all.append(&mut p);
            }
        }
        let ram = ram_mb();
        (source.join().unwrap(), all, ram)
    });
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    _ = writeln!(
        log, "RAM {ram} MB, CPU {:.2}% toan may, bo nen {:?}, nen {} khung, lo {} khung, ket qua {result:?}",
        (cpu_seconds() - cpu) / started.elapsed().as_secs_f64() / cores * 100.0, c.encoder.lock().unwrap(), c.frames.load(Relaxed),
        c.dropped.load(Relaxed)
    );
    let enough = c.frames.load(Relaxed) >= seconds * o.fps as u64 * 8 / 10;
    if url.is_some() {
        _ = writeln!(log, "Da gui {} KB, bo {} hinh, loi {:?}", sent.load(Relaxed) >> 10, feed.lost.load(Relaxed), feed.fault());
        return Ok(result.is_ok() && enough && feed.fault().is_none());
    }
    let count = |kind| packets.iter().filter(|p| p.kind == kind && !p.setup).count();
    let keys: Vec<u32> = packets.iter().filter(|p| p.key).map(|p| p.time).collect();
    let gap = keys.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
    let bytes: usize = packets.iter().map(|p| p.body.len()).sum();
    _ = writeln!(
        log, "{} hinh, {} tieng, {} khung day du cach nhau toi da {gap} ms, trung binh {:.1} Mbps", count(VIDEO), count(AUDIO), keys.len(),
        bytes as f64 * 8.0 / 1e6 / seconds as f64
    );
    _ = std::fs::write("thu-livestream.flv", flv::file(&packets));
    Ok(result.is_ok() && enough && count(AUDIO) > 0 && gap <= 4000)
}

/// Hình sọc chạy và tiếng 440 Hz, nén bằng bộ nén thật.
fn draw(c: &Control, o: &Output, feed: &Feed, seconds: u64) -> windows::core::Result<()> {
    let (mut encoder, hardware) = VideoEncoder::new(None, &options(o))?;
    *c.encoder.lock().unwrap() = format!("{} phan cung={hardware}", encoder.name);
    let mut aac = AudioEncoder::new(AUDIO_RATE * 125)?;
    let mut mux = Muxer::new(&format(o), 0);
    let (w, h, fps) = (o.size.0 as usize, o.size.1 as usize, o.fps as u64);
    let start = Instant::now();
    let (mut coded, mut packets) = (vec![], vec![]);
    for tick in 0..seconds * fps {
        std::thread::sleep(Duration::from_nanos(tick * 1_000_000_000 / fps).saturating_sub(start.elapsed()));
        if feed.fault().is_some() {
            break;
        }
        let mut image = vec![128u8; w * h * 3 / 2];
        for (y, row) in image[..w * h].chunks_exact_mut(w).enumerate() {
            row.iter_mut().enumerate().for_each(|(x, p)| *p = 16 + ((x + y + tick as usize * 8) / 4 % 200) as u8);
        }
        if feed.take_key_request() || (mux.key_overdue(tick) && tick % (fps / 2) == 0) {
            encoder.force_key();
        }
        if encoder.submit(&memory_sample(&image)?, tick, 1, &mut coded)? {
            c.frames.fetch_add(1, Relaxed);
        }
        let n = 48_000 / fps as i64;
        let at = tick as i64 * n;
        let wave = |i: i64| ((i as f64 * 440.0 * std::f64::consts::TAU / 48_000.0).sin() * 8000.0) as i16;
        let pcm: Vec<i16> = (at..at + n).flat_map(|i| [wave(i); 2]).collect();
        coded.drain(..).for_each(|f| mux.video(f.tick, &f.data, &mut packets));
        aac.encode(&pcm, at)?.iter().for_each(|f| mux.audio(f, &mut packets));
        feed.push(&mut packets);
    }
    Ok(())
}
