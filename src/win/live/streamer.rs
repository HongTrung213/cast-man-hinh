//! Thread chụp, nén và phát. Chưa bấm phát thì thread này ngủ hẳn, không giữ GPU hay micro.

use crate::live::feed::Feed;
use crate::live::flv::{Format, Muxer};
use crate::live::settings::{Output, Platform};
use crate::live::view::Phase;
use crate::live::{net, retry_after, Fault, SOLID};
use crate::timeline::{mix, RATE};
use crate::win::audio::{Kind, Source};
use crate::win::caster::{explain, first_picture, Pacer, AUDIO_DELAY};
use crate::win::encoder::{AudioEncoder, Options, VideoEncoder};
use crate::win::screen::{Device, Screen};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Threading::*;

/// kbps
pub const AUDIO_RATE: u32 = 128;
/// Mạng vừa bỏ hình thì cảnh báo thêm chừng này.
const WARN_FOR: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct Order {
    pub platform: Platform,
    pub key: String,
    pub screen: usize,
    pub output: Output,
}

pub struct Status {
    pub phase: Phase,
    pub warning: String,
    /// Lúc bắt đầu lên sóng, giữ nguyên qua các lần nối lại.
    pub since: Option<Instant>,
}

pub struct Control {
    order: Mutex<Option<Order>>,
    wake: Condvar,
    /// Tăng lên mỗi khi bấm phát hoặc dừng.
    version: AtomicU64,
    status: Mutex<Status>,
    pub sound: AtomicBool,
    pub mic: AtomicBool,
    pub cursor: AtomicBool,
    pub sent: AtomicU64,
    pub encoder: Mutex<String>,
    pub frames: AtomicU64,
    pub dropped: AtomicU64,
}

pub fn options(o: &Output) -> Options {
    Options { size: o.size, fps: o.fps, kbps: o.bitrate * 1000, live: true }
}

pub fn format(o: &Output) -> Format {
    Format { size: o.size, fps: o.fps, video_rate: o.bitrate * 1000, audio_rate: AUDIO_RATE }
}

impl Control {
    pub fn new() -> Self {
        Control {
            order: Mutex::new(None), wake: Condvar::new(), version: AtomicU64::new(0),
            status: Mutex::new(Status { phase: Phase::Off, warning: String::new(), since: None }),
            sound: AtomicBool::new(true), mic: AtomicBool::new(false), cursor: AtomicBool::new(true), sent: AtomicU64::new(0),
            encoder: Default::default(), frames: AtomicU64::new(0), dropped: AtomicU64::new(0),
        }
    }

    pub fn start() -> Arc<Self> {
        let c = Arc::new(Self::new());
        let shared = c.clone();
        std::thread::spawn(move || shared.work());
        c
    }

    pub fn status(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn command(&self, order: Option<Order>, phase: Phase) {
        let mut g = self.order.lock().unwrap();
        *g = order;
        *self.status() = Status { phase, warning: String::new(), since: None };
        self.version.fetch_add(1, Relaxed);
        self.wake.notify_all();
    }

    pub fn go(&self, order: Order) {
        self.command(Some(order), Phase::Connecting);
    }

    pub fn stop(&self) {
        self.command(None, Phase::Off);
    }

    fn current(&self, version: u64) -> bool {
        self.version.load(Relaxed) == version
    }

    /// Đổi trạng thái, trừ khi người dùng vừa bấm dừng hoặc phát lượt khác.
    fn report(&self, version: u64, change: impl FnOnce(&mut Status)) {
        let _order = self.order.lock().unwrap();
        if self.current(version) {
            change(&mut self.status());
        }
    }

    fn work(&self) {
        unsafe {
            _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
        loop {
            let (order, version) = {
                let g = self.wake.wait_while(self.order.lock().unwrap(), |o| o.is_none()).unwrap();
                (g.clone().unwrap(), self.version.load(Relaxed))
            };
            // Đang phát thì máy không được tự ngủ hay tắt màn hình, vì khi đó không còn hình để chụp.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
            let end = self.keep_alive(&order, version);
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            let mut g = self.order.lock().unwrap();
            if self.current(version) {
                *g = None;
                *self.status() = Status { phase: Phase::Failed, warning: end.map_or(String::new(), |f| f.to_string()), since: None };
            }
        }
    }

    /// Phát cho tới khi người dùng dừng (None), hoặc không thể tiếp tục.
    fn keep_alive(&self, order: &Order, version: u64) -> Option<Fault> {
        let (mut failures, mut was_live) = (0, false);
        while self.current(version) {
            let mut started = None;
            let result = net::server(order.platform).and_then(|url| net::connect(&url, &order.key)).and_then(|to| {
                if !self.current(version) {
                    to.finish();
                    return Ok(());
                }
                started = Some(Instant::now());
                self.report(version, |s| {
                    s.phase = Phase::Live;
                    s.warning.clear();
                    s.since.get_or_insert(Instant::now());
                });
                self.session(order, version, to)
            });
            let Err(fault) = result else { return None };
            if started.is_some_and(|t| t.elapsed() > SOLID) {
                failures = 0;
                was_live = true;
            }
            failures += 1;
            let Some(wait) = retry_after(&fault, failures, was_live) else {
                // Được nhận rồi bị ngắt ngay, lần nào cũng vậy: gần như luôn do khóa hoặc kênh.
                return Some(if started.is_some() && !was_live {
                    Fault::Refused(format!("{} ngắt ngay sau khi nối. Hãy kiểm tra khóa stream và quyền phát của kênh.", order.platform.name()))
                } else {
                    fault
                });
            };
            self.report(version, |s| {
                s.phase = if was_live { Phase::Retrying } else { Phase::Connecting };
                s.warning = format!("{fault} App đang tự thử lại.");
            });
            let g = self.order.lock().unwrap();
            drop(self.wake.wait_timeout_while(g, wait, |_| self.current(version)).unwrap());
        }
        None
    }

    fn session(&self, order: &Order, version: u64, to: crate::live::rtmp::Publisher<net::Stream>) -> std::result::Result<(), Fault> {
        let feed = Feed::default();
        std::thread::scope(|s| {
            s.spawn(|| net::pump(to, &feed, &self.sent));
            let result = unsafe {
                MFStartup(MF_VERSION, MFSTARTUP_LITE).and_then(|_| {
                    let r = self.capture(order.screen, &order.output, &feed, version);
                    _ = MFShutdown();
                    r
                })
            };
            feed.close();
            result.map_err(|e| Fault::Net(explain(&e)))
        })?;
        feed.fault().map_or(Ok(()), Err)
    }

    /// Chụp, thu tiếng và nén vào `feed` cho tới khi bị dừng hoặc phần gửi báo hỏng.
    pub fn capture(&self, screen: usize, output: &Output, feed: &Feed, version: u64) -> Result<()> {
        let o = options(output);
        let fps = o.fps as u64;
        let d3d = Device::new(screen)?;
        let (device, vendor) = (d3d.device.clone(), d3d.vendor);
        let mut screen = Screen::new(d3d, o.size, o.fps, self.cursor.load(Relaxed))?;
        let whole = (0, 0, o.size.0 as i32, o.size.1 as i32);
        screen.area = Some(output.area).filter(|&a| a != whole);
        first_picture(&mut screen)?;
        let (mut encoder, hardware) = VideoEncoder::new(Some((&device, vendor)), &o)?;
        *self.encoder.lock().unwrap() = encoder.name.clone();
        let usual = if hardware { "" } else { "GPU không nén được H.264, đang nén bằng CPU nên sẽ nặng máy." };
        self.report(version, |s| s.warning = usual.into());
        let mut aac = AudioEncoder::new(AUDIO_RATE * 125)?;
        let mut sources = [Source::new(Kind::Speakers), Source::new(Kind::Communications), Source::new(Kind::Microphone)];
        let mut mux = Muxer::new(&format(output), AUDIO_DELAY);
        let pacer = Pacer::new();
        let (mut pcm, mut coded, mut packets) = (vec![], vec![], vec![]);
        let mut heard = 0i64;
        let mut next = 0u64;
        let (mut lost, mut last_loss) = (0, None::<Instant>);
        let start = Instant::now();
        loop {
            let due = Duration::from_nanos(next * 1_000_000_000 / fps);
            pacer.wait(due.saturating_sub(start.elapsed()));
            if !self.current(version) || feed.fault().is_some() {
                return Ok(());
            }
            // Lỡ nhịp thì nhảy tới nhịp hiện tại, để hình không chậm dần so với tiếng.
            let tick = (start.elapsed().as_nanos() as u64 * fps / 1_000_000_000).max(next);
            self.dropped.fetch_add(tick - next, Relaxed);
            // Khác với cast: màn hình đứng yên vẫn gửi đủ khung, vì nền tảng cần luồng đều.
            next = tick + 1;

            screen.show_cursor = self.cursor.load(Relaxed);
            screen.update()?;
            if feed.take_key_request() || (mux.key_overdue(tick) && tick % (fps / 2) == 0) {
                encoder.force_key();
            }
            if encoder.draw(tick, 1, &mut coded, |t, slice| screen.draw_into(t, slice))? {
                self.frames.fetch_add(1, Relaxed);
            } else {
                self.dropped.fetch_add(1, Relaxed);
            }

            let now = start.elapsed().as_micros() as i64 * RATE / 1_000_000;
            let (sound, mic) = (self.sound.load(Relaxed), self.mic.load(Relaxed));
            for (s, on) in sources.iter_mut().zip([sound, sound, mic]) {
                s.pump(now, on);
            }
            mix(&mut sources.iter_mut().map(|s| &mut s.timeline).collect::<Vec<_>>(), &mut pcm);
            let sounds = aac.encode(&pcm, heard)?;
            heard += pcm.len() as i64 / 2;

            coded.drain(..).for_each(|f| mux.video(f.tick, &f.data, &mut packets));
            sounds.iter().for_each(|f| mux.audio(f, &mut packets));
            feed.push(&mut packets);

            if tick % fps == 0 {
                let total = feed.lost.load(Relaxed);
                if total != lost {
                    lost = total;
                    last_loss = Some(Instant::now());
                }
                if last_loss.is_some() {
                    let recent = last_loss.is_some_and(|t| t.elapsed() < WARN_FOR);
                    last_loss = last_loss.filter(|_| recent);
                    let slow = format!("Mạng tải lên không kịp nên đã bỏ {lost} hình. Nếu còn lặp lại, hãy dừng rồi chọn mức thấp hơn.");
                    self.report(version, |s| s.warning = if recent { slow } else { usual.into() });
                }
            }
        }
    }
}
