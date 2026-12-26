//! Thử phần gửi mà không cần màn hình hay GPU: phát lặp một file H.264 (có dấu ngăn AUD) và một file AAC (ADTS, 48 kHz stereo).
//! `cargo run --example gui_file -- rtmp://may-chu/app khoa hinh.h264 tieng.aac fps rộng cao giây`

use cast_man_hinh::live::{feed::Feed, flv::*, net};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let n = |i: usize| a[i].parse::<u32>().unwrap();
    let (video, audio) = (std::fs::read(&a[3]).unwrap(), std::fs::read(&a[4]).unwrap());
    let (fps, seconds) = (n(5), n(8) as u64);
    let cuts: Vec<usize> = (0..video.len() - 5).filter(|&i| video[i..i + 4] == [0, 0, 0, 1] && video[i + 4] & 31 == 9).chain([video.len()]).collect();
    let mut sounds = vec![];
    let mut at = 0;
    while at + 7 < audio.len() {
        let len = (audio[at + 3] as usize & 3) << 11 | (audio[at + 4] as usize) << 3 | audio[at + 5] as usize >> 5;
        sounds.push(&audio[at + 7..at + len]);
        at += len;
    }
    let to = match net::connect(&a[1], &a[2]) {
        Ok(to) => to,
        Err(e) => {
            eprintln!("LOI {e:?}");
            std::process::exit(2);
        }
    };
    println!("Da duoc phep phat");
    let (feed, sent) = (Feed::default(), AtomicU64::new(0));
    let mut mux = Muxer::new(&Format { size: (n(6), n(7)), fps, video_rate: 4000, audio_rate: 128 }, 0);
    std::thread::scope(|s| {
        s.spawn(|| net::pump(to, &feed, &sent));
        let start = Instant::now();
        let (mut out, mut k) = (vec![], 0u64);
        for tick in 0..seconds * fps as u64 {
            std::thread::sleep(Duration::from_nanos(tick * 1_000_000_000 / fps as u64).saturating_sub(start.elapsed()));
            let i = tick as usize % (cuts.len() - 1);
            mux.video(tick, &video[cuts[i]..cuts[i + 1]], &mut out);
            while k * 1024 * (fps as u64) < tick * 48_000 {
                mux.audio(sounds[k as usize % sounds.len()], &mut out);
                k += 1;
            }
            feed.push(&mut out);
            if feed.fault().is_some() {
                break;
            }
        }
        feed.close();
    });
    println!("Gui {} KB, bo {} hinh, loi {:?}", sent.load(Relaxed) / 1024, feed.lost.load(Relaxed), feed.fault());
    std::process::exit(feed.fault().is_some() as i32);
}
