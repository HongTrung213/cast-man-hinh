//! `CastManHinh.exe --test [giây]`: tự đóng vai máy thu, cast thật trong vài giây rồi ghi báo cáo cạnh app.
//! Thêm `gia` thì dùng hình vẽ sẵn thay cho màn hình, để thử riêng bộ nén ở máy không có màn hình.
//! Hình và tiếng nhận được lưu thành thu-hinh.mp4 và thu-tieng.mp4 để mở xem lại.

use super::caster::{Control, Job, Sender};
use super::encoder::{memory_sample, AudioEncoder, Options, VideoEncoder};
use super::system;
use crate::hub::{Hub, Kind};
use crate::settings::{output_size, QUALITIES};
use std::fmt::Write;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

pub fn cpu_seconds() -> f64 {
    let mut t = [FILETIME::default(); 4];
    let [a, b, kernel, user] = &mut t;
    unsafe { _ = GetProcessTimes(GetCurrentProcess(), a, b, kernel, user) };
    let s = |f: &FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    s(kernel) + s(user)
}

pub fn ram_mb() -> usize {
    let mut m = PROCESS_MEMORY_COUNTERS::default();
    unsafe { _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut m, std::mem::size_of_val(&m) as u32) };
    m.WorkingSetSize >> 20
}

pub fn run(args: &[String]) -> i32 {
    let seconds = args.first().and_then(|s| s.parse().ok()).unwrap_or(10);
    let mut log = String::new();
    let ok = if args.iter().any(|a| a == "gia") { fake(&mut log, seconds) } else { real(&mut log, seconds) };
    _ = writeln!(log, "{}", if ok { "DAT" } else { "KHONG DAT" });
    print!("{log}");
    _ = std::fs::write("bao-cao-thu.txt", log);
    !ok as i32
}

/// Đọc như một máy thu trong `seconds` giây, trả về (số khung hình, số khung tiếng, số byte).
fn receive(hub: &Hub, id: u64, seconds: u64, log: &mut String) -> (u32, u32, usize) {
    let (mut video, mut audio) = (vec![], vec![]);
    let (mut frames, mut sounds, mut total) = (0, 0, 0);
    let started = Instant::now();
    let mut first = None;
    while started.elapsed() < Duration::from_secs(seconds) {
        let Some(data) = hub.next(id) else { break };
        total += data.len();
        let mut at = 0;
        while at < data.len() {
            let len = u32::from_be_bytes(data[at + 1..at + 5].try_into().unwrap()) as usize;
            let body = &data[at + 5..at + 5 + len];
            match data[at] {
                k if k == Kind::Config as u8 => _ = writeln!(log, "Cau hinh {}", String::from_utf8_lossy(body)),
                k if k == Kind::Notice as u8 => _ = writeln!(log, "Thong bao: {}", String::from_utf8_lossy(body)),
                k if k == Kind::VideoInit as u8 => video.extend_from_slice(body),
                k if k == Kind::AudioInit as u8 => audio.extend_from_slice(body),
                k if k == Kind::Video as u8 => {
                    first.get_or_insert(started.elapsed());
                    frames += 1;
                    video.extend_from_slice(body);
                }
                k if k == Kind::Audio as u8 => {
                    sounds += 1;
                    audio.extend_from_slice(body);
                }
                _ => {}
            }
            at += 5 + len;
        }
    }
    _ = writeln!(log, "Nhan {frames} hinh, {sounds} tieng, {} KB, hinh dau tien sau {first:?}", total >> 10);
    _ = std::fs::write("thu-hinh.mp4", video);
    _ = std::fs::write("thu-tieng.mp4", audio);
    (frames, sounds, total)
}

fn options(native: (u32, u32)) -> Options {
    let q = &QUALITIES[0];
    Options { size: output_size(native, q.half), fps: q.fps, bitrate: q.bitrate, live: false }
}

fn real(log: &mut String, seconds: u64) -> bool {
    let screens = system::screens();
    _ = writeln!(log, "Man hinh {screens:?}");
    let hub = Arc::new(Hub::default());
    let native = screens.first().copied().unwrap_or((1920, 1080));
    let control = Control::start(hub.clone(), Job { screen: 0, options: options(native) });
    std::thread::sleep(Duration::from_secs(2));
    let idle = cpu_seconds();
    std::thread::sleep(Duration::from_secs(3));
    _ = writeln!(log, "Khi nghi: RAM {} MB, CPU {:.3} giay trong 3 giay", ram_mb(), cpu_seconds() - idle);
    let id = hub.join().unwrap();
    let (cpu, started) = (cpu_seconds(), Instant::now());
    let (frames, sounds, _) = receive(&hub, id, seconds, log);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    _ = writeln!(
        log, "Khi cast: RAM {} MB, CPU {:.2}% toan may, bo nen {:?}, nen {} khung, lo {} khung, canh bao {:?}",
        ram_mb(), (cpu_seconds() - cpu) / started.elapsed().as_secs_f64() / cores * 100.0, control.encoder.lock().unwrap(),
        control.frames.load(Relaxed), control.dropped.load(Relaxed), control.warning.lock().unwrap()
    );
    frames > 0 && sounds > 0
}

fn fake(log: &mut String, seconds: u64) -> bool {
    unsafe {
        _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);
    }
    let hub = Hub::default();
    let id = hub.join().unwrap();
    let o = options((1920, 1080));
    let result = std::thread::scope(|s| {
        let source = s.spawn(|| -> windows::core::Result<String> {
            unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
            let (mut encoder, hardware) = VideoEncoder::new(None, &o)?;
            let mut aac = AudioEncoder::new(12_000)?;
            let mut sender = Sender::new(&hub, &o, Duration::from_secs(5));
            let (w, h) = (o.size.0 as usize, o.size.1 as usize);
            let start = Instant::now();
            let (mut coded, mut keys) = (vec![], 0);
            for tick in 0..(seconds * o.fps as u64) {
                std::thread::sleep(Duration::from_nanos(tick * 1_000_000_000 / o.fps as u64).saturating_sub(start.elapsed()));
                let mut image = vec![128u8; w * h * 3 / 2];
                for (y, row) in image[..w * h].chunks_exact_mut(w).enumerate() {
                    row.iter_mut().enumerate().for_each(|(x, p)| *p = 16 + ((x + y + tick as usize * 8) / 4 % 200) as u8);
                }
                if hub.take_key_request() || tick == 100 {
                    encoder.force_key();
                    keys += 1;
                }
                encoder.submit(&memory_sample(&image)?, tick, 1, &mut coded)?;
                sender.video(&mut coded);
                let n = 48_000 / o.fps as i64;
                let at = tick as i64 * n;
                let wave = |i: i64| ((i as f64 * 440.0 * std::f64::consts::TAU / 48_000.0).sin() * 8000.0) as i16;
                let pcm: Vec<i16> = (at..at + n).flat_map(|i| [wave(i); 2]).collect();
                sender.audio(aac.encode(&pcm, at)?);
            }
            Ok(format!("{} phan cung={hardware}, xin {keys} khung day du", encoder.name))
        });
        let got = receive(&hub, id, seconds + 1, log);
        (source.join().unwrap(), got)
    });
    _ = writeln!(log, "Bo nen: {:?}", result.0);
    result.0.is_ok() && result.1 .0 as u64 >= seconds * o.fps as u64 * 9 / 10 && result.1 .1 > 0
}
