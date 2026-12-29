//! Giao diện app cast. Mỗi lần vẽ trả về các vùng bấm được.

use crate::canvas::*;
use crate::settings::{output_size, Settings, CAPS, QUALITIES};
use tiny_skia::Pixmap;

pub const WIDTH: f32 = 460.0;
pub const HEIGHT: f32 = 696.0;
/// Số giây băng thông hiện trên biểu đồ.
pub const HISTORY: usize = 60;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Switch {
    Crisp,
    Sound,
    Mic,
    Cursor,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Power,
    NextAddress,
    CopyLink,
    NewPin,
    Quality(usize),
    Cap(usize),
    Toggle(Switch),
    NextScreen,
}

#[derive(Clone, PartialEq)]
pub struct Model {
    pub settings: Settings,
    pub light: bool,
    /// Đang nhận kết nối.
    pub on: bool,
    pub viewers: usize,
    /// Mbps đã gửi trong từng giây gần đây, tính cả mọi máy thu. Mới nhất ở cuối.
    pub rates: Vec<f32>,
    /// Mạng yếu nên đang tự hạ chất lượng.
    pub slow: bool,
    /// Lỗi hoặc điều cần biết, hiện thay cho dòng phụ.
    pub warning: String,
    /// Đang không cast được, app tự thử lại.
    pub failed: bool,
    /// Loại mạng và địa chỉ, ví dụ ("Wi-Fi", "192.168.1.20:8720"). Rỗng nếu chưa có mạng.
    pub addresses: Vec<(&'static str, String)>,
    pub address: usize,
    pub copied: bool,
    pub screens: Vec<(u32, u32)>,
    pub hover: Option<Action>,
    /// Nút đang được chọn bằng phím Tab.
    pub focus: Option<Action>,
}

impl Model {
    pub fn native(&self) -> (u32, u32) {
        self.screens.get(self.settings.screen).copied().unwrap_or((1920, 1080))
    }

    pub fn chosen(&self) -> Option<&(&'static str, String)> {
        self.addresses.get(self.address).or(self.addresses.first())
    }
}

/// Cùng bộ màu với app Điện thoại lên máy tính.
struct Theme {
    bg: u32,
    surface: u32,
    raised: u32,
    hover: u32,
    line: u32,
    edge: u32,
    text: u32,
    dim: u32,
    accent: u32,
    accent_over: u32,
    on_accent: u32,
    soft: u32,
    warn: u32,
    warn_soft: u32,
}

const LIGHT: Theme = Theme {
    bg: 0xF1F4F8, surface: 0xFFFFFF, raised: 0xE6EBF1, hover: 0xD8DFE8, line: 0xD3DAE3, edge: 0x7C8999, text: 0x17202B, dim: 0x4F5D6D,
    accent: 0x1B5FC9, accent_over: 0x174FA8, on_accent: 0xFFFFFF, soft: 0xDFEAFB, warn: 0x7D4B00, warn_soft: 0xFDF0D5,
};
const DARK: Theme = Theme {
    bg: 0x11151B, surface: 0x1A2028, raised: 0x28313D, hover: 0x343F4D, line: 0x323D4B, edge: 0x75838F, text: 0xE9EEF4, dim: 0xA5B1BF,
    accent: 0x8DB8FF, accent_over: 0xA9CAFF, on_accent: 0x0B1D38, soft: 0x1E3252, warn: 0xF2C368, warn_soft: 0x362B12,
};

mod icon {
    pub const CAST: &str = "M 3 9 L 3 6 C 3 5 4 4 5 4 L 19 4 C 20 4 21 5 21 6 L 21 18 C 21 19 20 20 19 20 L 14 20 M 3 12.5 C 7.2 12.5 10.5 15.8 10.5 20 M 3 16.3 C 5 16.3 6.7 18 6.7 20 M 3 20 L 3.01 20";
    pub const WARN: &str = "M 12 4 L 21 19.5 L 3 19.5 Z M 12 10 L 12 14 M 12 16.8 L 12 16.81";
    pub const COPY: &str = "M 9 9 L 20 9 L 20 20 L 9 20 Z M 5.5 15 L 4 15 L 4 4 L 15 4 L 15 5.5";
    pub const CHECK: &str = "M 5 12.5 L 10 17.5 L 19.5 7";
    pub const RENEW: &str = "M 20 5 L 20 10 L 15 10 M 19.6 10 C 18.5 6.6 15.6 4.5 12 4.5 C 7.9 4.5 4.5 7.9 4.5 12 C 4.5 16.1 7.9 19.5 12 19.5 C 15 19.5 17.6 17.7 18.8 15";
    pub const CRISP: &str = "M 4 9 L 4 4 L 9 4 M 15 4 L 20 4 L 20 9 M 20 15 L 20 20 L 15 20 M 9 20 L 4 20 L 4 15 M 8.5 15.5 L 12 8 L 15.5 15.5 M 9.8 13 L 14.2 13";
    pub const SOUND: &str = "M 4 9.5 L 7.5 9.5 L 12 5.5 L 12 18.5 L 7.5 14.5 L 4 14.5 Z M 15.5 9 C 17.2 10.6 17.2 13.4 15.5 15 M 18 6.5 C 21.3 9.5 21.3 14.5 18 17.5";
    pub const MIC: &str = "M 9 6.5 C 9 2.5 15 2.5 15 6.5 L 15 11.5 C 15 15.5 9 15.5 9 11.5 Z M 5.5 11 C 5.5 20 18.5 20 18.5 11 M 12 17.8 L 12 21";
    pub const CURSOR: &str = "M 5 4 L 19 10.5 L 12.8 12.8 L 10.5 19 Z";
    pub const SCREEN: &str = "M 3 5 L 21 5 L 21 16.5 L 3 16.5 Z M 8.5 20 L 15.5 20 M 12 16.5 L 12 20";
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

struct Ui<'a> {
    c: Canvas<'a, Action>,
    t: &'static Theme,
}

impl Ui<'_> {
    fn card(&mut self, y: f32, h: f32) {
        self.c.fill(rect(12.0, y, 436.0, h), 12.0, self.t.line);
        self.c.fill(rect(13.0, y + 1.0, 434.0, h - 2.0), 11.0, self.t.surface);
    }

    fn hot(&self, a: Action) -> bool {
        self.c.hover == Some(a)
    }

    fn button(&mut self, r: Rect, icon: &str, label: &str, a: Action, main: bool, enabled: bool) {
        let t = self.t;
        let (back, front) = match (main, self.hot(a) && enabled) {
            (true, false) => (t.accent, t.on_accent),
            (true, true) => (t.accent_over, t.on_accent),
            (false, true) => (t.hover, t.text),
            _ => (t.raised, if enabled { t.text } else { t.dim }),
        };
        self.c.fill(r, 8.0, back);
        let s = if main { bold(13.5, front) } else { style(13.0, front) };
        let gap = if icon.is_empty() || label.is_empty() { 0.0 } else { 6.0 };
        let mark = if icon.is_empty() { 0.0 } else { 16.0 };
        let x = r.x + (r.w - mark - gap - self.c.width(label, s)) / 2.0;
        self.c.icon(x, r.y + (r.h - mark) / 2.0, mark, icon, front);
        self.c.text(x + mark + gap, r.y + r.h / 2.0, label, s);
        if enabled {
            self.c.hits.push((r, a));
        }
    }

    fn choices(&mut self, y: f32, title: &str, options: Vec<(String, Action, bool)>) {
        let t = self.t;
        self.c.text(28.0, y + 17.0, title, bold(13.5, t.text));
        let (x, w) = (160.0, 272.0);
        self.c.fill(rect(x, y, w, 34.0), 8.0, t.raised);
        let each = w / options.len() as f32;
        for (i, (label, a, on)) in options.into_iter().enumerate() {
            let r = rect(x + i as f32 * each, y, each, 34.0);
            let inner = rect(r.x + 3.0, r.y + 3.0, r.w - 6.0, r.h - 6.0);
            if on {
                self.c.fill(inner, 6.0, t.accent);
                self.c.text_center(r, &label, bold(13.0, t.on_accent));
            } else {
                if self.hot(a) {
                    self.c.fill(inner, 6.0, t.hover);
                }
                self.c.text_center(r, &label, style(13.0, t.text));
            }
            self.c.hits.push((r, a));
        }
    }

    fn switch(&mut self, y: f32, icon: &str, label: &str, note: &str, s: Switch, on: bool) {
        let t = self.t;
        let a = Action::Toggle(s);
        let h = if note.is_empty() { 38.0 } else { 50.0 };
        let r = rect(16.0, y, 428.0, h);
        if self.hot(a) {
            self.c.fill(r, 8.0, t.raised);
        }
        let mid = y + h / 2.0;
        self.c.icon(28.0, mid - 10.0, 20.0, icon, t.dim);
        if note.is_empty() {
            self.c.text(60.0, mid, label, style(14.0, t.text));
        } else {
            self.c.text(60.0, mid - 9.5, label, style(14.0, t.text));
            self.c.text(60.0, mid + 9.5, note, style(12.0, t.dim));
        }
        let track = rect(392.0, mid - 11.0, 40.0, 22.0);
        if on {
            self.c.fill(track, 11.0, t.accent);
            self.c.fill(rect(track.x + 21.0, track.y + 3.0, 16.0, 16.0), 8.0, t.on_accent);
        } else {
            self.c.fill(track, 11.0, t.edge);
            self.c.fill(rect(track.x + 1.5, track.y + 1.5, 37.0, 19.0), 9.5, t.surface);
            self.c.fill(rect(track.x + 4.0, track.y + 4.0, 14.0, 14.0), 7.0, t.edge);
        }
        self.c.hits.push((r, a));
    }
}

pub fn render(m: &Model, fonts: &Fonts, scale: f32) -> (Pixmap, Vec<(Rect, Action)>) {
    let t = if m.light { &LIGHT } else { &DARK };
    let mut u = Ui { c: Canvas::new(WIDTH, HEIGHT, scale, fonts, m.hover), t };
    u.c.background(t.bg);
    u.c.weight = if m.light { 1.0 } else { 0.8 };
    let s = &m.settings;
    let q = &QUALITIES[s.quality];
    let size = output_size(m.native(), q.half);
    let rate = m.rates.last().copied().unwrap_or_default();

    // Trạng thái và nút chính
    u.card(12.0, 76.0);
    let casting = m.on && !m.failed && m.viewers > 0;
    let title = match (m.on, m.viewers) {
        (false, _) => "Đang tắt cast".to_string(),
        _ if m.failed => "Chưa cast được".into(),
        (_, 0) => "Đang chờ máy thu".into(),
        (_, n) => format!("Đang cast tới {n} máy"),
    };
    let detail = if !m.warning.is_empty() {
        m.warning.clone()
    } else if !m.on {
        "Không máy nào kết nối được.".into()
    } else if m.viewers == 0 {
        "Chưa có ai xem nên app đang nghỉ.".into()
    } else if m.slow {
        "Mạng yếu, app đã tự giảm băng thông.".into()
    } else {
        format!("{}×{}, {} hình/giây", size.0, size.1, q.fps)
    };
    let alarm = !m.warning.is_empty() || casting && m.slow;
    let (back, front) = if alarm { (t.warn_soft, t.warn) } else if casting { (t.accent, t.on_accent) } else { (t.raised, t.dim) };
    u.c.fill(rect(28.0, 28.0, 44.0, 44.0), 22.0, back);
    u.c.icon(39.0, 39.0, 22.0, if alarm { icon::WARN } else { icon::CAST }, front);
    let ink = if alarm { t.warn } else { t.dim };
    let small = style(13.0, ink);
    let long = u.c.width(&detail, small) > 236.0;
    u.c.text_fit(86.0, if long { 32.0 } else { 41.0 }, &title, 236.0, bold(17.0, t.text));
    if long {
        u.c.text_two_lines(86.0, 54.0, &detail, 236.0, style(12.0, ink));
    } else {
        u.c.text(86.0, 62.0, &detail, small);
    }
    u.button(rect(332.0, 32.0, 100.0, 36.0), "", if m.on { "Dừng cast" } else { "Bật cast" }, Action::Power, !m.on, true);

    // Kết nối
    u.card(96.0, 150.0);
    u.c.text(28.0, 119.0, "Trên máy thu, mở trình duyệt và vào", style(13.0, t.dim));
    let ink = if m.on { t.text } else { t.dim };
    match m.chosen() {
        Some((kind, address)) => {
            u.c.text(28.0, 149.0, address, bold(23.0, ink));
            if m.addresses.len() > 1 {
                u.button(rect(304.0, 133.0, 128.0, 32.0), icon::RENEW, kind, Action::NextAddress, false, true);
            } else {
                let w = u.c.width(kind, style(13.0, t.dim));
                u.c.text(432.0 - w, 149.0, kind, style(13.0, t.dim));
            }
        }
        None => u.c.text(28.0, 149.0, "Chưa có mạng", bold(23.0, t.warn)),
    }
    u.c.text(28.0, 179.0, "rồi nhập mã", style(13.0, t.dim));
    for (i, d) in s.pin.chars().enumerate() {
        let r = rect(28.0 + i as f32 * 35.0 + if i > 2 { 8.0 } else { 0.0 }, 192.0, 31.0, 40.0);
        u.c.fill(r, 7.0, t.soft);
        u.c.text_center(r, &d.to_string(), bold(20.0, if m.on { t.accent } else { t.dim }));
    }
    u.button(rect(250.0, 195.0, 84.0, 34.0), icon::RENEW, "Đổi mã", Action::NewPin, false, true);
    let (mark, label) = if m.copied { (icon::CHECK, "Đã chép") } else { (icon::COPY, "Chép link") };
    u.button(rect(340.0, 195.0, 92.0, 34.0), mark, label, Action::CopyLink, false, !m.addresses.is_empty());

    // Chất lượng và băng thông
    u.card(254.0, 194.0);
    u.choices(266.0, "Chất lượng", QUALITIES.iter().enumerate().map(|(i, o)| (o.name.into(), Action::Quality(i), i == s.quality)).collect());
    let cap = |c: u32| if c == 0 { "Không".to_string() } else { format!("{c} Mbps") };
    u.choices(308.0, "Trần băng thông", CAPS.iter().enumerate().map(|(i, &c)| (cap(c), Action::Cap(i), i == s.cap)).collect());
    let note = match CAPS[s.cap] {
        0 => format!("{}×{}, {} hình/giây, khoảng {} Mbps mỗi máy khi có chuyển động", size.0, size.1, q.fps, q.bitrate),
        c => format!("{}×{}, {} hình/giây, mọi máy cộng lại không quá {c} Mbps", size.0, size.1, q.fps),
    };
    u.c.text_fit(28.0, 357.0, &note, 404.0, style(12.5, t.dim));
    u.c.text(28.0, 382.0, "Đang dùng", bold(13.5, t.text));
    let value = format!("{} Mbps", comma(rate));
    let w = u.c.width(&value, bold(13.5, t.text));
    u.c.text(432.0 - w, 382.0, &value, bold(13.5, t.text));
    let limit = if CAPS[s.cap] > 0 { CAPS[s.cap] as f32 } else { (q.bitrate as usize * m.viewers.max(1)) as f32 };
    let top = m.rates.iter().copied().fold(limit, f32::max);
    let each = 404.0 / HISTORY as f32;
    for i in 0..HISTORY {
        let v = (m.rates.len() + i).checked_sub(HISTORY).map_or(0.0, |k| m.rates[k]);
        let h = (v / top * 34.0).clamp(2.0, 34.0);
        u.c.fill(rect(28.0 + i as f32 * each, 434.0 - h, each - 2.0, h), 1.5, if v > 0.0 { t.accent } else { t.line });
    }

    // Hình và tiếng
    u.card(456.0, 228.0);
    u.switch(461.0, icon::CRISP, "Nét gốc khi đứng yên", "Chữ và ảnh tĩnh giữ nguyên từng điểm ảnh", Switch::Crisp, s.crisp);
    u.switch(512.0, icon::SOUND, "Tiếng máy", "", Switch::Sound, s.sound);
    u.switch(551.0, icon::MIC, "Micro", "", Switch::Mic, s.mic);
    u.switch(590.0, icon::CURSOR, "Con trỏ chuột", "", Switch::Cursor, s.cursor);
    u.c.icon(28.0, 645.0, 20.0, icon::SCREEN, t.dim);
    u.c.text(60.0, 655.0, "Màn hình", style(14.0, t.text));
    let name = format!("Màn hình {} ({}×{})", s.screen + 1, m.native().0, m.native().1);
    if m.screens.len() > 1 {
        u.button(rect(232.0, 639.0, 200.0, 32.0), "", &name, Action::NextScreen, false, true);
    } else {
        let w = u.c.width(&name, style(13.0, t.dim));
        u.c.text(432.0 - w, 655.0, &name, style(13.0, t.dim));
    }

    let ring = u.c.hits.iter().find(|h| Some(h.1) == m.focus).map(|h| h.0);
    if let Some(r) = ring {
        u.c.outline(rect(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0), 9.0, 2.0, t.accent);
    }
    (u.c.map, u.c.hits)
}

pub fn sample() -> Model {
    Model {
        settings: Settings { pin: "482915".into(), ..Settings::default() }, light: true, on: true, viewers: 0, rates: vec![], slow: false,
        warning: String::new(), failed: false, addresses: vec![("Wi-Fi", "192.168.1.20:8720".into())], address: 0, copied: false,
        screens: vec![(1920, 1080)], hover: None, focus: None,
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
        let rates: Vec<f32> = (0..HISTORY).map(|i| if i % 17 < 4 { 2.6 } else { 0.3 + (i % 5) as f32 * 0.1 }).collect();
        let two = vec![("Wi-Fi", "192.168.1.20:8720".to_string()), ("Cáp nối thẳng", "169.254.133.127:8720".to_string())];
        let watched = Model { viewers: 1, rates: rates.clone(), hover: Some(Action::CopyLink), ..sample() };
        let night = Model { light: false, addresses: two, address: 1, focus: Some(Action::Toggle(Switch::Mic)), ..watched.clone() };
        let off = Model { on: false, addresses: vec![], screens: vec![(2560, 1440), (1080, 1920)], ..sample() };
        let failed = Model { warning: "Windows không cho lấy hình từ màn hình này.".into(), failed: true, viewers: 1, ..sample() };
        let heavy = Model { light: false, warning: "GPU không nén được H.264, đang nén bằng CPU nên sẽ nặng máy.".into(), viewers: 2, rates, ..sample() };
        for (name, m) in [("cho", sample()), ("dang-cast", watched), ("toi", night), ("tat", off), ("loi", failed), ("canh-bao", heavy)] {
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
