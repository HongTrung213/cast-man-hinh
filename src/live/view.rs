//! Giao diện app livestream.

use super::settings::*;
use crate::canvas::*;
use tiny_skia::Pixmap;

pub const WIDTH: f32 = 460.0;
pub const HEIGHT: f32 = 556.0;
const RED: u32 = 0xF2555A;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Power,
    Platform(Platform),
    GetKey,
    PasteKey,
    ForgetKey,
    Quality(usize),
    Sound(bool),
    Mic(bool),
    Cursor(bool),
    NextScreen,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    Off,
    Connecting,
    Live,
    /// Đã rớt, đang tự nối lại.
    Retrying,
    Failed,
}

#[derive(Clone, PartialEq)]
pub struct Model {
    pub settings: Settings,
    pub phase: Phase,
    /// Mbps đang gửi.
    pub rate: f32,
    /// Giây kể từ lúc lên sóng.
    pub seconds: u64,
    /// Lỗi hoặc điều cần biết, hiện màu vàng thay cho dòng phụ.
    pub warning: String,
    pub screens: Vec<(u32, u32)>,
    pub hover: Option<Action>,
}

impl Model {
    pub fn on(&self) -> bool {
        !matches!(self.phase, Phase::Off | Phase::Failed)
    }

    pub fn native(&self) -> (u32, u32) {
        self.screens.get(self.settings.screen).copied().unwrap_or((1920, 1080))
    }

    pub fn output(&self) -> Output {
        output(self.native(), &PRESETS[self.settings.quality], self.settings.platform)
    }
}

pub fn render(m: &Model, fonts: &Fonts, scale: f32) -> (Pixmap, Vec<(Rect, Action)>) {
    let mut c = Canvas::new(WIDTH, HEIGHT, scale, fonts, m.hover);
    let s = &m.settings;
    let o = m.output();
    let place = s.platform.name();
    let has_key = !s.key().is_empty();
    let free = !m.on();

    let (title, tint) = match m.phase {
        Phase::Off => ("Chưa phát".to_string(), TEXT),
        Phase::Connecting => (format!("Đang nối tới {place}…"), TEXT),
        Phase::Live => (format!("Đang phát lên {place}"), RED),
        Phase::Retrying => ("Mất kết nối, đang nối lại…".into(), AMBER),
        Phase::Failed => ("Không phát được".into(), AMBER),
    };
    c.text(24.0, 36.0, &title, bold(22.0, tint));
    let detail = match m.phase {
        _ if !m.warning.is_empty() => m.warning.clone(),
        Phase::Live => {
            let t = m.seconds;
            format!("{}:{:02}:{:02}, đang gửi {} Mbps", t / 3600, t / 60 % 60, t % 60, comma(m.rate))
        }
        _ if !has_key => format!("Chép khóa stream ở {place} rồi bấm Dán khóa."),
        _ if free => "Khi bạn bấm phát, người xem thấy toàn bộ màn hình này.".into(),
        _ => String::new(),
    };
    c.text_two_lines(24.0, 64.0, &detail, 412.0, style(13.0, if m.warning.is_empty() { DIM } else { AMBER }));

    // Nền tảng và khóa
    c.fill(Rect { x: 12.0, y: 102.0, w: 436.0, h: 134.0 }, 10.0, PANEL);
    c.text(28.0, 130.0, "Phát lên", bold(13.5, TEXT));
    let places: Vec<_> = PLATFORMS.iter().map(|&p| (p.name().to_string(), Action::Platform(p), p == s.platform)).collect();
    c.segments(172.0, 114.0, 260.0, &places, free);
    c.text(28.0, 167.0, "Khóa stream", bold(13.5, TEXT));
    let (state, shade) = if has_key { ("Đã lưu trên máy này", GREEN) } else { ("Chưa có", DIM) };
    c.text(175.0, 167.0, state, style(13.0, shade));
    c.button(Rect { x: 28.0, y: 190.0, w: 198.0, h: 32.0 }, &format!("Mở trang {place}"), Action::GetKey, true);
    let paste = Rect { x: 234.0, y: 190.0, w: if has_key { 118.0 } else { 198.0 }, h: 32.0 };
    c.button(paste, if has_key { "Dán khóa mới" } else { "Dán khóa" }, Action::PasteKey, free);
    if has_key {
        c.button(Rect { x: 360.0, y: 190.0, w: 72.0, h: 32.0 }, "Xóa", Action::ForgetKey, free);
    }

    // Chất lượng, âm thanh, hình
    c.fill(Rect { x: 12.0, y: 248.0, w: 436.0, h: 236.0 }, 10.0, PANEL);
    let options: Vec<_> = PRESETS.iter().enumerate().map(|(i, p)| (p.name.to_string(), Action::Quality(i), i == s.quality)).collect();
    c.text(28.0, 276.0, "Chất lượng", bold(13.5, TEXT));
    c.segments(172.0, 260.0, 260.0, &options, free);
    let note = format!("{}×{}, {} hình/giây, cần tải lên ổn định {} Mbps", o.size.0, o.size.1, o.fps, o.bitrate + o.bitrate / 3);
    c.text(28.0, 308.0, &note, style(12.5, DIM));
    let mut switch = |y: f32, label: &str, on: bool, f: fn(bool) -> Action| {
        c.text(28.0, y + 16.0, label, bold(13.5, TEXT));
        c.segments(172.0, y, 260.0, &[("Bật".into(), f(true), on), ("Tắt".into(), f(false), !on)], true);
    };
    switch(326.0, "Tiếng máy", s.sound, Action::Sound);
    switch(364.0, "Micro", s.mic, Action::Mic);
    switch(402.0, "Con trỏ chuột", s.cursor, Action::Cursor);
    c.text(28.0, 456.0, "Màn hình", bold(13.5, TEXT));
    let name = format!("Màn hình {} ({}×{})", s.screen + 1, m.native().0, m.native().1);
    c.button(Rect { x: 172.0, y: 440.0, w: 260.0, h: 32.0 }, &name, Action::NextScreen, free && m.screens.len() > 1);

    let power = Rect { x: 12.0, y: 496.0, w: 436.0, h: 48.0 };
    let hot = m.hover == Some(Action::Power);
    if m.on() {
        c.fill(power, 8.0, if hot { HOVER } else { RAISED });
        c.text_center(power, "Dừng phát", bold(15.0, TEXT));
    } else {
        c.fill(power, 8.0, if has_key { GREEN } else { GREEN_OFF });
        c.text_center(power, "Bắt đầu phát", bold(15.0, BG));
    }
    if m.on() || has_key {
        c.hits.push((power, Action::Power));
    }
    (c.map, c.hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ab_glyph::FontArc;

    /// Đặt PREVIEW_DIR để xuất ảnh giao diện.
    #[test]
    fn draws_every_state() {
        let dir = "/usr/share/fonts/truetype/open-sans/";
        let font = |n: &str| FontArc::try_from_vec(std::fs::read(format!("{dir}{n}")).unwrap()).unwrap();
        let fonts = Fonts { regular: font("OpenSans-Regular.ttf"), bold: font("OpenSans-Semibold.ttf") };
        let new = Model {
            settings: Settings::default(), phase: Phase::Off, rate: 0.0, seconds: 0, warning: String::new(), screens: vec![(1920, 1080)], hover: None,
        };
        let mut ready = new.clone();
        ready.settings.keys = ["a".into(), "b".into(), "c".into()];
        let live = Model { phase: Phase::Live, rate: 4.2, seconds: 4521, ..ready.clone() };
        let slow = Model { warning: "Mạng tải lên không kịp nên đã bỏ 120 hình. Nếu còn lặp lại, hãy dừng rồi chọn mức Nhẹ.".into(), ..live.clone() };
        let failed = Model { phase: Phase::Failed, warning: "Nền tảng ngắt kết nối khi xin phát. Hãy kiểm tra khóa stream.".into(), ..ready.clone() };
        for (name, m) in [("moi", new), ("san-sang", ready), ("dang-phat", live), ("mang-yeu", slow), ("hong", failed)] {
            let (map, hits) = render(&m, &fonts, 2.0);
            assert_eq!(hits.iter().any(|h| h.1 == Action::Power), name != "moi");
            assert_eq!(hits.iter().any(|h| matches!(h.1, Action::PasteKey | Action::Quality(_))), !m.on());
            for (i, a) in hits.iter().enumerate() {
                assert!(a.0.x >= 0.0 && a.0.x + a.0.w <= WIDTH && a.0.y + a.0.h <= HEIGHT);
                for b in &hits[i + 1..] {
                    let apart = a.0.x + a.0.w <= b.0.x || b.0.x + b.0.w <= a.0.x || a.0.y + a.0.h <= b.0.y || b.0.y + b.0.h <= a.0.y;
                    assert!(apart, "{:?} đè lên {:?}", a.1, b.1);
                }
            }
            if let Ok(dir) = std::env::var("PREVIEW_DIR") {
                map.save_png(format!("{dir}/live-{name}.png")).unwrap();
            }
        }
    }
}
