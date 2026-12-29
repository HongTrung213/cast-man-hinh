//! Vẽ chữ, khối và nút vào một vùng nhớ ảnh, dùng chung cho giao diện của hai app.
//! `A` là kiểu hành động của từng app.

use ab_glyph::{Font, FontArc, GlyphId, PxScale, ScaleFont};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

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

pub const BG: u32 = 0x101317;
pub const PANEL: u32 = 0x181D23;
pub const RAISED: u32 = 0x242B33;
pub const HOVER: u32 = 0x2E3741;
pub const TEXT: u32 = 0xE8EBEF;
pub const DIM: u32 = 0x97A1AD;
pub const GREEN: u32 = 0x4CC38A;
pub const AMBER: u32 = 0xE5A84B;
pub const OFF: u32 = 0x5C6570;
pub const GREEN_OFF: u32 = 0x3A5A4B;

pub struct Fonts {
    pub regular: FontArc,
    pub bold: FontArc,
}

pub struct Canvas<'a, A> {
    pub map: Pixmap,
    scale: f32,
    fonts: &'a Fonts,
    pub hits: Vec<(Rect, A)>,
    pub hover: Option<A>,
    /// Chữ sáng trên nền tối trông mảnh hơn thật nên phải đậm lên; số nhỏ hơn 1 là đậm hơn.
    pub weight: f32,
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
pub struct Style {
    size: f32,
    color: u32,
    bold: bool,
}

pub fn style(size: f32, color: u32) -> Style {
    Style { size, color, bold: false }
}

pub fn bold(size: f32, color: u32) -> Style {
    Style { size, color, bold: true }
}

impl<'a, A: Copy + PartialEq> Canvas<'a, A> {
    pub fn new(w: f32, h: f32, scale: f32, fonts: &'a Fonts, hover: Option<A>) -> Self {
        let mut map = Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32).unwrap();
        map.fill(color(BG));
        Canvas { map, scale, fonts, hits: vec![], hover, weight: 0.8 }
    }

    pub fn fill(&mut self, r: Rect, radius: f32, rgb: u32) {
        if r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let mut paint = Paint::default();
        paint.set_color(color(rgb));
        if let Some(p) = rounded(r, radius.min(r.w / 2.0).min(r.h / 2.0)) {
            self.map.fill_path(&p, &paint, FillRule::Winding, Transform::from_scale(self.scale, self.scale), None);
        }
    }

    /// Tô lại cả nền, gọi trước khi vẽ.
    pub fn background(&mut self, rgb: u32) {
        self.map.fill(color(rgb));
    }

    fn stroke(&mut self, path: &Path, width: f32, rgb: u32, at: Transform) {
        let mut paint = Paint::default();
        paint.set_color(color(rgb));
        let line = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        self.map.stroke_path(path, &paint, &line, at.post_scale(self.scale, self.scale), None);
    }

    pub fn outline(&mut self, r: Rect, radius: f32, width: f32, rgb: u32) {
        if let Some(p) = rounded(r, radius) {
            self.stroke(&p, width, rgb, Transform::identity());
        }
    }

    /// Icon nét mảnh trong ô 24×24. `d` là đường SVG chỉ gồm M, L, C, Z tọa độ tuyệt đối, cách nhau bằng khoảng trắng.
    pub fn icon(&mut self, x: f32, y: f32, size: f32, d: &str, rgb: u32) {
        let mut b = PathBuilder::new();
        let mut parts = d.split_whitespace();
        while let Some(command) = parts.next() {
            let mut n = || parts.next().and_then(|v| v.parse().ok()).unwrap_or(0.0f32);
            match command {
                "M" => b.move_to(n(), n()),
                "L" => b.line_to(n(), n()),
                "C" => b.cubic_to(n(), n(), n(), n(), n(), n()),
                _ => b.close(),
            }
        }
        if let Some(p) = b.finish() {
            self.stroke(&p, 1.8, rgb, Transform::from_scale(size / 24.0, size / 24.0).post_translate(x, y));
        }
    }

    /// PxScale của ab_glyph tính theo chiều cao dòng, nên đổi từ cỡ chữ (em) sang.
    pub fn px(&self, font: &FontArc, size: f32) -> PxScale {
        let em = font.units_per_em().unwrap_or(1000.0);
        PxScale::from(size * self.scale * font.height_unscaled() / em)
    }

    pub fn width(&self, text: &str, s: Style) -> f32 {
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
    pub fn text(&mut self, x: f32, y: f32, text: &str, s: Style) {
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
        let weight = self.weight;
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
                    let a = cover.clamp(0.0, 1.0).powf(weight);
                    for (k, &v) in rgb.iter().enumerate() {
                        pixels[i + k] = (pixels[i + k] as f32 * (1.0 - a) + v as f32 * a) as u8;
                    }
                });
            }
            pen += f.h_advance(id);
            last = Some(id);
        }
    }

    pub fn text_center(&mut self, r: Rect, t: &str, s: Style) {
        let w = self.width(t, s);
        self.text(r.x + (r.w - w) / 2.0, r.y + r.h / 2.0, t, s);
    }

    /// Cắt bớt và thêm dấu ba chấm nếu dài hơn `max`.
    pub fn text_fit(&mut self, x: f32, y: f32, t: &str, max: f32, s: Style) {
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

    /// Xuống dòng ở khoảng trắng, tối đa hai dòng; phần còn dư bị cắt bằng dấu ba chấm.
    pub fn text_two_lines(&mut self, x: f32, y: f32, t: &str, max: f32, s: Style) {
        let mut cut = t.len();
        while self.width(&t[..cut], s) > max {
            match t[..cut].rfind(' ') {
                Some(i) => cut = i,
                None => return self.text_fit(x, y, t, max, s),
            }
        }
        self.text(x, y, &t[..cut], s);
        self.text_fit(x, y + s.size * 1.45, t[cut..].trim_start(), max, s);
    }

    pub fn button(&mut self, r: Rect, label: &str, action: A, enabled: bool) {
        let hot = enabled && self.hover == Some(action);
        self.fill(r, 6.0, if hot { HOVER } else { RAISED });
        self.text_center(r, label, style(13.0, if enabled { TEXT } else { OFF }));
        if enabled {
            self.hits.push((r, action));
        }
    }

    pub fn segments(&mut self, x: f32, y: f32, w: f32, options: &[(String, A, bool)], enabled: bool) {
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

pub fn comma(v: f32) -> String {
    format!("{v:.1}").replace('.', ",")
}
