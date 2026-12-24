//! Vẽ giao diện vào một vùng nhớ ảnh, không phụ thuộc Windows. Mỗi lần vẽ trả về các vùng bấm được.

use crate::settings::{output_size, Settings, QUALITIES};
use ab_glyph::{Font, FontArc, GlyphId, PxScale, ScaleFont};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Transform};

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

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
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

const BG: u32 = 0x101317;
const PANEL: u32 = 0x181D23;
const RAISED: u32 = 0x242B33;
const HOVER: u32 = 0x2E3741;
const TEXT: u32 = 0xE8EBEF;
const DIM: u32 = 0x97A1AD;
const GREEN: u32 = 0x4CC38A;
const AMBER: u32 = 0xE5A84B;
const OFF: u32 = 0x5C6570;
const GREEN_OFF: u32 = 0x3A5A4B;

pub struct Fonts {
    pub regular: FontArc,
    pub bold: FontArc,
}

struct Canvas<'a> {
    map: Pixmap,
    scale: f32,
    fonts: &'a Fonts,
    hits: Vec<(Rect, Action)>,
    hover: Option<Action>,
}

fn color(rgb: u32) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255)
}

fn rounded(r: Rect, radius: f32) -> Option<Path> {
    let k = radius * 0.5523;
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
    let mut p = PathBuilder::new();
    p.move_to(x0 + radius, y0);
    p.line_to(x1 - radius, y0);
    p.cubic_to(x1 - radius + k, y0, x1, y0 + radius - k, x1, y0 + radius);
    p.line_to(x1, y1 - radius);
    p.cubic_to(x1, y1 - radius + k, x1 - radius + k, y1, x1 - radius, y1);
    p.line_to(x0 + radius, y1);
    p.cubic_to(x0 + radius - k, y1, x0, y1 - radius + k, x0, y1 - radius);
    p.line_to(x0, y0 + radius);
    p.cubic_to(x0, y0 + radius - k, x0 + radius - k, y0, x0 + radius, y0);
    p.close();
    p.finish()
}

#[derive(Clone, Copy)]
struct Style {
    size: f32,
    color: u32,
    bold: bool,
}

fn style(size: f32, color: u32) -> Style {
    Style { size, color, bold: false }
}

fn bold(size: f32, color: u32) -> Style {
    Style { size, color, bold: true }
}

impl Canvas<'_> {
    fn fill(&mut self, r: Rect, radius: f32, rgb: u32) {
        if r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let mut paint = Paint::default();
        paint.set_color(color(rgb));
        if let Some(p) = rounded(r, radius.min(r.w / 2.0).min(r.h / 2.0)) {
            self.map.fill_path(&p, &paint, FillRule::Winding, Transform::from_scale(self.scale, self.scale), None);
        }
    }

    /// PxScale của ab_glyph tính theo chiều cao dòng, nên đổi từ cỡ chữ (em) sang.
    fn px(&self, font: &FontArc, size: f32) -> PxScale {
        let em = font.units_per_em().unwrap_or(1000.0);
        PxScale::from(size * self.scale * font.height_unscaled() / em)
    }

    fn width(&self, text: &str, s: Style) -> f32 {
        let font = if s.bold { &self.fonts.bold } else { &self.fonts.regular };
        let f = font.as_scaled(self.px(font, s.size));
        let mut last: Option<GlyphId> = None;
        let mut w = 0.0;
        for c in text.chars() {
            let id = f.glyph_id(c);
            w += last.map_or(0.0, |l| f.kern(l, id)) + f.h_advance(id);
            last = Some(id);
        }
        w / self.scale
    }

    /// `y` là giữa dòng chữ theo chiều dọc.
    fn text(&mut self, x: f32, y: f32, text: &str, s: Style) {
        let fonts = self.fonts;
        let font = if s.bold { &fonts.bold } else { &fonts.regular };
        let px = self.px(font, s.size);
        let f = font.as_scaled(px);
        // Căn giữa theo chữ hoa, khoảng 0,7 em.
        let baseline = (y * self.scale + s.size * self.scale * 0.35).round();
        let mut pen = (x * self.scale).round();
        let (mw, mh) = (self.map.width() as i32, self.map.height() as i32);
        let rgb = [(s.color >> 16) as u8, (s.color >> 8) as u8, s.color as u8];
        let mut last: Option<GlyphId> = None;
        let pixels = self.map.data_mut();
        for c in text.chars() {
            let id = f.glyph_id(c);
            pen += last.map_or(0.0, |l| f.kern(l, id));
            if let Some(o) = font.outline_glyph(id.with_scale_and_position(px, ab_glyph::point(pen, baseline))) {
                let b = o.px_bounds();
                o.draw(|gx, gy, cover| {
                    let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                    if px < 0 || px >= mw || py < 0 || py >= mh {
                        return;
                    }
                    let i = (py * mw + px) as usize * 4;
                    // Chữ sáng trên nền tối trông mảnh hơn thật, nên đậm lên một chút.
                    let a = cover.clamp(0.0, 1.0).powf(0.8);
                    for (k, &v) in rgb.iter().enumerate() {
                        pixels[i + k] = (pixels[i + k] as f32 * (1.0 - a) + v as f32 * a) as u8;
                    }
                });
            }
            pen += f.h_advance(id);
            last = Some(id);
        }
    }

    fn text_center(&mut self, r: Rect, t: &str, s: Style) {
        let w = self.width(t, s);
        self.text(r.x + (r.w - w) / 2.0, r.y + r.h / 2.0, t, s);
    }

    /// Cắt bớt và thêm dấu ba chấm nếu dài hơn `max`.
    fn text_fit(&mut self, x: f32, y: f32, t: &str, max: f32, s: Style) {
        if self.width(t, s) <= max {
            return self.text(x, y, t, s);
        }
        let mut cut: Vec<char> = t.chars().collect();
        while !cut.is_empty() {
            cut.pop();
            let short: String = cut.iter().collect::<String>().trim_end().to_string() + "…";
            if self.width(&short, s) <= max {
                return self.text(x, y, &short, s);
            }
        }
    }

    fn button(&mut self, r: Rect, label: &str, action: Action, enabled: bool) {
        let hot = enabled && self.hover == Some(action);
        self.fill(r, 6.0, if hot { HOVER } else { RAISED });
        self.text_center(r, label, style(13.0, if enabled { TEXT } else { OFF }));
        if enabled {
            self.hits.push((r, action));
        }
    }

    fn segments(&mut self, x: f32, y: f32, w: f32, options: &[(String, Action, bool)], enabled: bool) {
        let r = Rect { x, y, w, h: 32.0 };
        self.fill(r, 7.0, RAISED);
        let each = w / options.len() as f32;
        for (i, (label, action, on)) in options.iter().enumerate() {
            let s = Rect { x: x + i as f32 * each, y, w: each, h: 32.0 };
            let inner = Rect { x: s.x + 3.0, y: s.y + 3.0, w: s.w - 6.0, h: s.h - 6.0 };
            if *on {
                self.fill(inner, 5.0, if enabled { GREEN } else { GREEN_OFF });
                self.text_center(s, label, bold(13.0, BG));
            } else {
                if enabled && self.hover == Some(*action) {
                    self.fill(inner, 5.0, HOVER);
                }
                self.text_center(s, label, style(13.0, if enabled { TEXT } else { DIM }));
            }
            if enabled {
                self.hits.push((s, *action));
            }
        }
    }
}

fn comma(v: f32) -> String {
    format!("{v:.1}").replace('.', ",")
}

pub fn render(m: &Model, fonts: &Fonts, scale: f32) -> (Pixmap, Vec<(Rect, Action)>) {
    let map = Pixmap::new((WIDTH * scale).round() as u32, (HEIGHT * scale).round() as u32).unwrap();
    let mut c = Canvas { map, scale, fonts, hits: vec![], hover: m.hover };
    c.map.fill(color(BG));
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
