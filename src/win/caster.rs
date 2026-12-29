//! Một thread duy nhất lấy hình, lấy tiếng, nén rồi đưa cho `hub`. Không có máy xem thì thread này
//! ngủ hẳn, và mọi tài nguyên GPU đã được trả lại.

use super::audio::{Kind, Source};
use super::encoder::{AudioEncoder, Coded, Options, VideoEncoder};
use super::screen::{Device, Screen};
use super::system::trim_memory;
use crate::hub::Hub;
use crate::mp4::*;
use crate::rate::{ceiling, Throttle};
use crate::tiles::{clear, Run, Squeezer, Tiles};
use crate::timeline::{mix, RATE};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Foundation::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

/// Tiếng loopback tới sớm hơn hình 30-50 ms trên máy đã đo. Lùi lại 20 ms.
pub const AUDIO_DELAY: u64 = RATE as u64 * 20 / 1000;
/// Giữ phiên thêm chừng này sau khi máy cuối cùng rời đi, phòng khi trang chỉ tải lại.
const LINGER: Duration = Duration::from_secs(3);
/// Màn hình đứng yên một giây thì chỉ còn gửi một phần ba số khung.
const IDLE_STEP: u64 = 3;
/// Sau chừng này thì phần mã và dữ liệu chỉ dùng lúc khởi động đã nguội, trả lại RAM cho máy.
const WARM_UP: Duration = Duration::from_secs(6);
/// Mbps dành cho các mảnh nét gốc khi không đặt trần.
const PATCH_RATE: u32 = 20;

#[derive(Clone)]
pub struct Job {
    pub screen: usize,
    /// Trần băng thông cho mọi máy thu cộng lại, Mbps. 0 là không đặt.
    pub cap: u32,
    /// Gửi thêm hình nét gốc cho phần đứng yên.
    pub crisp: bool,
    pub options: Options,
}

pub struct Control {
    pub hub: Arc<Hub>,
    job: Mutex<Job>,
    /// Tăng lên mỗi khi đổi thông số cần mở lại bộ nén.
    version: AtomicU64,
    pub sound: AtomicBool,
    pub mic: AtomicBool,
    pub cursor: AtomicBool,
    /// Lỗi hoặc cảnh báo gần nhất.
    pub warning: Mutex<String>,
    pub failed: AtomicBool,
    pub encoder: Mutex<String>,
    pub frames: AtomicU64,
    pub dropped: AtomicU64,
    /// Số mảnh nét gốc đã gửi và tốc độ nén hiện tại (kbps).
    pub patches: AtomicU64,
    pub kbps: AtomicU64,
    /// Mạng đang nghẽn nên đã tự hạ tốc độ.
    pub slow: AtomicBool,
}

impl Control {
    pub fn start(hub: Arc<Hub>, job: Job) -> Arc<Self> {
        let on = || AtomicBool::new(true);
        let c = Arc::new(Control {
            hub, job: Mutex::new(job), version: AtomicU64::new(0), sound: on(), mic: on(), cursor: on(),
            warning: Default::default(), failed: AtomicBool::new(false), encoder: Default::default(), frames: AtomicU64::new(0), dropped: AtomicU64::new(0),
            patches: AtomicU64::new(0), kbps: AtomicU64::new(0), slow: AtomicBool::new(false),
        });
        let shared = c.clone();
        std::thread::spawn(move || shared.work());
        c
    }

    pub fn set_job(&self, job: Job) {
        *self.job.lock().unwrap() = job;
        self.version.fetch_add(1, Relaxed);
    }

    fn work(&self) {
        unsafe {
            _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
        // Đồng hồ chung của mọi phiên, để thời gian luôn tăng.
        let clock = Instant::now();
        loop {
            self.hub.wait_for_viewer();
            let version = self.version.load(Relaxed);
            let job = self.job.lock().unwrap().clone();
            let result = unsafe {
                MFStartup(MF_VERSION, MFSTARTUP_LITE).and_then(|_| {
                    let r = run(self, &job, version, &clock);
                    _ = MFShutdown();
                    r
                })
            };
            self.hub.end();
            trim_memory();
            if let Err(e) = result {
                let why = explain(&e);
                self.hub.notice(&format!("Máy phát gặp lỗi: {why} Đang thử lại…"));
                *self.warning.lock().unwrap() = why;
                self.failed.store(true, Relaxed);
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

/// Đồng hồ chờ chính xác tới khoảng 0,5 ms; Sleep thường của Windows sai tới 15 ms, tức gần một khung hình.
pub struct Pacer(HANDLE);

impl Pacer {
    pub fn new() -> Self {
        unsafe {
            Pacer(CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0).unwrap_or_default())
        }
    }

    pub fn wait(&self, d: Duration) {
        let due = -(d.as_nanos() as i64 / 100);
        if due == 0 {
            return;
        }
        unsafe {
            if self.0.is_invalid() || SetWaitableTimer(self.0, &due, 0, None, None, false).is_err() {
                std::thread::sleep(d);
            } else {
                WaitForSingleObject(self.0, 1000);
            }
        }
    }
}

impl Drop for Pacer {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}

pub fn first_picture(screen: &mut Screen) -> Result<()> {
    let waiting = Instant::now();
    // Màn hình đứng yên thì không có lần vẽ mới nào; chờ nửa giây rồi dùng hình đang có.
    while !screen.is_settled() && !(screen.has_picture() && waiting.elapsed() > Duration::from_millis(500)) {
        screen.update()?;
        if waiting.elapsed() > Duration::from_secs(5) {
            return Err(E_ACCESSDENIED.into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

/// Đóng gói khung hình đã nén rồi gửi. Dùng chung cho cast thật và tự kiểm tra.
pub struct Sender<'a> {
    hub: &'a Hub,
    options: Options,
    /// Mốc 0 của phiên này trên đồng hồ chung, tính bằng micro giây.
    base: u64,
    params: Option<(Vec<u8>, Vec<u8>)>,
    count: u32,
    sounds: u64,
}

impl<'a> Sender<'a> {
    pub fn new(hub: &'a Hub, options: &Options, base: Duration) -> Self {
        Sender { hub, options: options.clone(), base: base.as_micros() as u64, params: None, count: 0, sounds: 0 }
    }

    pub fn video(&mut self, frames: &mut Vec<Coded>) {
        let fps = self.options.fps as u64;
        for f in frames.drain(..) {
            let p = parse(&f.data);
            if let (Some(sps), Some(pps)) = (p.sps, p.pps) {
                if self.params.as_ref().map_or(true, |old| old.0 != sps || old.1 != pps) {
                    let size = self.options.size;
                    self.hub.begin(&codec(&sps), size, &video_init(&sps, &pps, size), &audio_init());
                    self.params = Some((sps, pps));
                }
            }
            if self.params.is_none() || p.data.is_empty() {
                continue;
            }
            self.count += 1;
            let time = self.time(f.tick);
            self.hub.video(&fragment(self.count, time, (f.ticks * VIDEO_SCALE / fps) as u32, p.key, &[&p.data]), p.key);
        }
    }

    /// Mọi khung tiếng của một nhịp đi chung một gói, đỡ được phần đầu gói lặp lại.
    pub fn audio(&mut self, frames: Vec<Vec<u8>>) {
        let time = self.base * 48 / 1000 + AUDIO_DELAY + self.sounds * AAC_FRAME;
        self.sounds += frames.len() as u64;
        if self.params.is_some() && !frames.is_empty() {
            self.hub.audio(&fragment(self.sounds as u32, time, AAC_FRAME as u32, true, &frames));
        }
    }

    /// Thời điểm của nhịp này trong video, thang 90 kHz.
    fn time(&self, tick: u64) -> u64 {
        self.base * 9 / 100 + tick * VIDEO_SCALE / self.options.fps as u64
    }
}

/// Gửi hình nét gốc cho các ô đứng yên, mỗi lúc một mảnh.
struct Crisp {
    tiles: Tiles,
    squeezer: Squeezer,
    /// Mảnh đang làm dở và thời điểm của khung hình mà nó được lấy ra.
    job: Option<(Run, u64)>,
    /// Mili giây; trước lúc này thì chưa được gửi tiếp, để không vượt trần băng thông.
    free_at: u64,
}

impl Crisp {
    fn new() -> Self {
        let squeezer = Squeezer::new(|| unsafe { _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) });
        Crisp { tiles: Tiles::new((0, 0), 0), squeezer, job: None, free_at: 0 }
    }

    /// Gọi sau khi lấy hình mới, trước khi nén khung ở `time`.
    fn follow(&mut self, screen: &mut Screen, hub: &Hub, time: u64, now: u64) {
        let changes = screen.take_changes();
        let size = screen.original_size().unwrap_or((0, 0));
        if size != self.tiles.size {
            self.tiles = Tiles::new(size, now);
            self.job = self.job.take().map(|(mut r, t)| { r.void(); (r, t) });
            return hub.clear(&[]);
        }
        let mut stale = vec![];
        if changes.all {
            self.tiles.touch((0, 0, size.0 as i32, size.1 as i32), now, &mut stale);
        }
        changes.rects.iter().for_each(|r| self.tiles.touch((r.left, r.top, r.right, r.bottom), now, &mut stale));
        if !stale.is_empty() {
            hub.clear(&clear(time, &stale));
        }
        if hub.take_tiles_request() {
            self.tiles.resend();
        }
    }

    /// Gọi sau khi khung ở `time` đã được vẽ.
    fn start(&mut self, screen: &mut Screen, time: u64, now: u64) -> Result<()> {
        if self.job.is_none() && now >= self.free_at {
            if let Some(run) = self.tiles.next(now) {
                screen.grab(self.tiles.bounds(&run))?;
                self.job = Some((run, time));
            }
        }
        Ok(())
    }

    /// Đẩy mảnh đang làm dở đi tiếp một bước, không chờ. `kbps` là băng thông được dùng. Trả về true nếu vừa gửi xong.
    fn advance(&mut self, screen: &mut Screen, hub: &Hub, kbps: u32, now: u64) -> Result<bool> {
        if self.job.is_none() {
            return Ok(false);
        }
        if let Some((rgb, w, h)) = screen.grabbed()? {
            self.squeezer.push(rgb, w, h);
        }
        let Some(png) = self.squeezer.take() else { return Ok(false) };
        let (run, time) = self.job.take().unwrap();
        if !self.tiles.finish(&run) {
            return Ok(false);
        }
        let data = self.tiles.patch(&run, time, &png);
        hub.patch(&data);
        self.free_at = now + (data.len() * hub.viewers() * 8) as u64 / kbps.max(1) as u64;
        Ok(true)
    }
}

/// Driver không cho lấy ảnh về RAM thì chỉ bỏ lớp nét gốc, video vẫn chạy.
fn stop_crisp(crisp: &mut Option<Crisp>, hub: &Hub) {
    *crisp = None;
    hub.clear(&[]);
}

fn run(c: &Control, job: &Job, version: u64, clock: &Instant) -> Result<()> {
    let o = &job.options;
    let fps = o.fps as u64;
    let d3d = Device::new(job.screen)?;
    let (device, vendor) = (d3d.device.clone(), d3d.vendor);
    let mut screen = Screen::new(d3d, o.size, o.fps, c.cursor.load(Relaxed))?;
    let mut crisp = job.crisp.then(Crisp::new);
    if crisp.is_some() {
        screen.track_changes();
    }
    first_picture(&mut screen)?;
    let mut max = ceiling(o.kbps, job.cap, c.hub.viewers());
    let mut throttle = Throttle::new(max);
    let (mut encoder, hardware) = VideoEncoder::new(Some((&device, vendor)), &Options { kbps: max, ..o.clone() })?;
    c.kbps.store(max as u64, Relaxed);
    c.slow.store(false, Relaxed);
    *c.warning.lock().unwrap() =
        if hardware { String::new() } else { "GPU không nén được H.264, đang nén bằng CPU nên sẽ nặng máy.".into() };
    c.failed.store(false, Relaxed);
    *c.encoder.lock().unwrap() = encoder.name.clone();
    let mut aac = AudioEncoder::new(12_000)?;
    let mut sources = [Source::new(Kind::Speakers), Source::new(Kind::Communications), Source::new(Kind::Microphone)];
    let pacer = Pacer::new();
    let (mut pcm, mut coded) = (vec![], vec![]);
    let mut heard = 0i64;
    let mut sender = Sender::new(&c.hub, o, clock.elapsed());
    let start = Instant::now();
    let mut next = 0u64;
    let mut last_change = Instant::now();
    let mut last_viewer = Instant::now();
    let mut trimmed = false;
    loop {
        let due = Duration::from_nanos(next * 1_000_000_000 / fps);
        pacer.wait(due.saturating_sub(start.elapsed()));
        if c.version.load(Relaxed) != version {
            return Ok(());
        }
        let viewers = c.hub.viewers();
        if viewers > 0 {
            last_viewer = Instant::now();
        } else if last_viewer.elapsed() > LINGER || !c.hub.is_open() {
            return Ok(());
        }
        let wanted = ceiling(o.kbps, job.cap, viewers);
        let share = wanted != max;
        if share {
            max = wanted;
            throttle.set_max(max);
        }
        if throttle.update(c.hub.lag(), Instant::now()) || share {
            c.kbps.store(throttle.now as u64, Relaxed);
            c.slow.store(throttle.now < max, Relaxed);
            if !encoder.set_rate(throttle.now) && share {
                return Ok(()); // bộ nén không đổi được giữa chừng thì mở lại với mức mới
            }
        }
        // Lỡ nhịp thì nhảy tới nhịp hiện tại, để hình không chậm dần so với tiếng.
        let tick = (start.elapsed().as_nanos() as u64 * fps / 1_000_000_000).max(next);
        c.dropped.fetch_add(tick - next, Relaxed);

        let cursor = c.cursor.load(Relaxed);
        let toggled = std::mem::replace(&mut screen.show_cursor, cursor) != cursor;
        if screen.update()? || toggled {
            last_change = Instant::now();
        }
        let (ms, time) = (start.elapsed().as_millis() as u64, sender.time(tick));
        if let Some(x) = &mut crisp {
            x.follow(&mut screen, &c.hub, time, ms);
        }
        let still = last_change.elapsed() > Duration::from_secs(1) && !crisp.as_ref().is_some_and(|x| x.tiles.pending());
        let ticks = if still { IDLE_STEP } else { 1 };
        next = tick + ticks;
        if c.hub.take_key_request() {
            encoder.force_key();
        }
        if encoder.draw(tick, ticks, &mut coded, |t, slice| screen.draw_into(t, slice))? {
            c.frames.fetch_add(1, Relaxed);
            if crisp.as_mut().is_some_and(|x| x.start(&mut screen, time, ms).is_err()) {
                stop_crisp(&mut crisp, &c.hub);
            }
        } else {
            c.dropped.fetch_add(1, Relaxed);
        }

        let now = start.elapsed().as_micros() as i64 * RATE / 1_000_000;
        let (sound, mic) = (c.sound.load(Relaxed), c.mic.load(Relaxed));
        for (s, on) in sources.iter_mut().zip([sound, sound, mic]) {
            s.pump(now, on);
        }
        mix(&mut sources.iter_mut().map(|s| &mut s.timeline).collect::<Vec<_>>(), &mut pcm);
        let sounds = aac.encode(&pcm, heard)?;
        heard += pcm.len() as i64 / 2;

        // Chip mã hóa thường xong trong vài ms: chờ ngắn rồi gửi luôn, thay vì để dồn sang nhịp sau.
        let limit = Duration::from_nanos(tick * 1_000_000_000 / fps) + Duration::from_millis(12);
        while coded.is_empty() && encoder.busy() && start.elapsed() < limit {
            pacer.wait(Duration::from_millis(2));
            encoder.poll(&mut coded)?;
        }
        sender.video(&mut coded);
        sender.audio(sounds);
        if let Some(x) = &mut crisp {
            // Màn hình đứng yên thì video gần như không tốn gì, nên phần còn lại dưới trần dành cho mảnh nét gốc.
            let room = if job.cap == 0 { PATCH_RATE * 1000 } else { throttle.now * viewers.max(1) as u32 };
            match x.advance(&mut screen, &c.hub, room, ms) {
                Ok(sent) => _ = c.patches.fetch_add(sent as u64, Relaxed),
                Err(_) => stop_crisp(&mut crisp, &c.hub),
            }
        }
        if !trimmed && start.elapsed() > WARM_UP {
            trimmed = true;
            trim_memory();
        }
    }
}

pub fn explain(e: &windows::core::Error) -> String {
    use windows::Win32::Graphics::Dxgi::*;
    match e.code() {
        DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET => "Driver GPU vừa khởi động lại.".into(),
        DXGI_ERROR_UNSUPPORTED | E_ACCESSDENIED => "Windows không cho lấy hình từ màn hình này.".into(),
        DXGI_ERROR_NOT_FOUND => "Không tìm thấy màn hình nào.".into(),
        MF_E_TOPO_CODEC_NOT_FOUND | MF_E_INVALIDMEDIATYPE => "Windows không mở được bộ nén H.264. Hãy cập nhật driver GPU.".into(),
        c => format!("Lỗi Windows 0x{:08X}.", c.0),
    }
}
