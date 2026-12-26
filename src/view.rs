//! Vẽ giao diện vào một vùng nhớ ảnh, không phụ thuộc Windows. Mỗi lần vẽ trả về các vùng bấm được.

use crate::canvas::*;
use crate::settings::{output_size, Settings, QUALITIES};
use tiny_skia::Pixmap;

pub const WIDTH: f32 = 460.0;
pub const HEIGHT: f32 = 598.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Power,
    CopyLink,
    NewPin,
    Quality(usize),
    Sound(bool),
    Mic(bool),
    Cursor(bool),
    NextScreen,
}

#[derive(Clone, PartialEq)]
pub struct Model {
    pub settings: Settings,
    /// Đang nhận kết nối.
    pub on: bool,
    pub viewers: usize,
    /// Mbps đang gửi, tính cả mọi máy thu.
    pub rate: f32,
    /// Lỗi hoặc điều cần biết, hiện màu vàng thay cho dòng phụ.
    pub warning: String,
    /// Đang không cast được, app tự thử lại.
    pub failed: bool,
    /// "192.168.1.20:8720", rỗng nếu chưa có mạng.
    pub address: String,
    pub copied: bool,
    pub screens: Vec<(u32, u32)>,
    pub hover: Option<Action>,
}

impl Model {
    pub fn native(&self) -> (u32, u32) {
        self.screens.get(self.settings.screen).copied().unwrap_or((1920, 1080))
    }
}

pub fn render(m: &Model, fonts: &Fonts, scale: f32) -> (Pixmap, Vec<(Rect, Action)>) {
    let mut c = Canvas::new(WIDTH, HEIGHT, scale, fonts, m.hover);
    let s = &m.settings;
    let q = &QUALITIES[s.quality];
    let size = output_size(m.native(), q.half);

    // Trạng thái
    let (title, tint) = match (m.on, m.viewers) {
        (false, _) => ("Đang tắt cast".to_string(), DIM),
        _ if m.failed => ("Chưa cast được".into(), AMBER),
        (_, 0) => ("Đang chờ máy thu".to_string(), TEXT),
        (_, n) => (format!("Đang cast tới {n} máy"), GREEN),
    };
    c.text(24.0, 36.0, &title, bold(22.0, tint));
    let detail = if !m.warning.is_empty() {
        m.warning.clone()
    } else if !m.on {
        "Không máy nào kết nối được.".into()
    } else if m.viewers == 0 {
        "Chưa có máy nào xem nên app đang nghỉ.".into()
    } else {
        format!("{}×{}, {} hình/giây, {} Mbps", size.0, size.1, q.fps, comma(m.rate))
    };
    c.text_fit(24.0, 64.0, &detail, 412.0, style(13.0, if m.warning.is_empty() { DIM } else { AMBER }));

    // Kết nối
    c.fill(Rect { x: 12.0, y: 88.0, w: 436.0, h: 188.0 }, 10.0, PANEL);
    c.text(28.0, 112.0, "Trên máy thu, mở trình duyệt và vào", style(13.0, DIM));
    let (address, shade) = if m.address.is_empty() { ("Chưa có mạng", AMBER) } else { (m.address.as_str(), TEXT) };
    c.text(28.0, 142.0, address, bold(24.0, if m.on { shade } else { OFF }));
    c.text(28.0, 176.0, "rồi nhập mã", style(13.0, DIM));
    c.text(28.0, 206.0, &format!("{} {}", &s.pin[..3], &s.pin[3..]), bold(24.0, if m.on { TEXT } else { OFF }));
    c.button(Rect { x: 28.0, y: 230.0, w: 198.0, h: 32.0 }, if m.copied { "Đã chép" } else { "Chép link kèm mã" }, Action::CopyLink, !m.address.is_empty());
    c.button(Rect { x: 234.0, y: 230.0, w: 198.0, h: 32.0 }, "Đổi mã", Action::NewPin, true);

    // Chất lượng, âm thanh, hình
    c.fill(Rect { x: 12.0, y: 288.0, w: 436.0, h: 238.0 }, 10.0, PANEL);
    let options: Vec<_> = QUALITIES.iter().enumerate().map(|(i, o)| (o.name.to_string(), Action::Quality(i), i == s.quality)).collect();
    c.text(28.0, 316.0, "Chất lượng", bold(13.5, TEXT));
    c.segments(172.0, 300.0, 260.0, &options, true);
    let note = format!("{}×{}, {} hình/giây, tối đa khoảng {} Mbps mỗi máy", size.0, size.1, q.fps, q.bitrate);
    c.text(28.0, 348.0, &note, style(12.5, DIM));
    let mut switch = |y: f32, label: &str, on: bool, f: fn(bool) -> Action| {
        c.text(28.0, y + 16.0, label, bold(13.5, TEXT));
        c.segments(172.0, y, 260.0, &[("Bật".into(), f(true), on), ("Tắt".into(), f(false), !on)], true);
    };
    switch(366.0, "Tiếng máy", s.sound, Action::Sound);
    switch(404.0, "Micro", s.mic, Action::Mic);
    switch(442.0, "Con trỏ chuột", s.cursor, Action::Cursor);
    c.text(28.0, 496.0, "Màn hình", bold(13.5, TEXT));
    let many = m.screens.len() > 1;
    let name = format!("Màn hình {} ({}×{})", s.screen + 1, m.native().0, m.native().1);
    c.button(Rect { x: 172.0, y: 480.0, w: 260.0, h: 32.0 }, &name, Action::NextScreen, many);

    let power = Rect { x: 12.0, y: 538.0, w: 436.0, h: 48.0 };
    let hot = m.hover == Some(Action::Power);
    if m.on {
        c.fill(power, 8.0, if hot { HOVER } else { RAISED });
        c.text_center(power, "Dừng cast", bold(15.0, TEXT));
    } else {
        c.fill(power, 8.0, GREEN);
        c.text_center(power, "Bật cast", bold(15.0, BG));
    }
    c.hits.push((power, Action::Power));
    (c.map, c.hits)
}

pub fn sample() -> Model {
    Model {
        settings: Settings { pin: "482915".into(), ..Settings::default() }, on: true, viewers: 0, rate: 0.0, warning: String::new(), failed: false,
        address: "192.168.1.20:8720".into(), copied: false, screens: vec![(1920, 1080)], hover: None,
    }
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
        let watched = Model { viewers: 1, rate: 2.4, hover: Some(Action::CopyLink), ..sample() };
        let off = Model { on: false, address: String::new(), screens: vec![(2560, 1440), (1080, 1920)], ..sample() };
        let failed = Model { warning: "Windows không cho lấy hình từ màn hình này.".into(), failed: true, viewers: 1, ..sample() };
        let heavy = Model { warning: "GPU không nén được H.264, đang nén bằng CPU nên sẽ nặng máy.".into(), viewers: 2, ..sample() };
        for (name, m) in [("cho", sample()), ("dang-cast", watched), ("tat", off), ("loi", failed), ("canh-bao", heavy)] {
            let (map, hits) = render(&m, &fonts, 2.0);
            for (i, a) in hits.iter().enumerate() {
                assert!(a.0.x >= 0.0 && a.0.x + a.0.w <= WIDTH && a.0.y + a.0.h <= HEIGHT);
                for b in &hits[i + 1..] {
                    let apart = a.0.x + a.0.w <= b.0.x || b.0.x + b.0.w <= a.0.x || a.0.y + a.0.h <= b.0.y || b.0.y + b.0.h <= a.0.y;
                    assert!(apart, "{:?} đè lên {:?}", a.1, b.1);
                }
            }
            if let Ok(dir) = std::env::var("PREVIEW_DIR") {
                map.save_png(format!("{dir}/{name}.png")).unwrap();
            }
        }
    }
}
