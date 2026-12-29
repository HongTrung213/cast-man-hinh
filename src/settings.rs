//! Lựa chọn của người dùng, lưu dạng `khóa=giá trị` ở %LOCALAPPDATA%\CastManHinh\settings.txt.

use crate::server::{new_pin, valid_pin};

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub pin: String,
    pub quality: usize,
    pub sound: bool,
    pub mic: bool,
    pub cursor: bool,
    /// Gửi thêm hình không mất điểm ảnh cho phần đứng yên.
    pub crisp: bool,
    /// Thứ tự trong `CAPS`.
    pub cap: usize,
    pub screen: usize,
}

pub struct Quality {
    pub name: &'static str,
    /// Thu nhỏ về cao 720.
    pub half: bool,
    pub fps: u32,
    /// Mbps
    pub bitrate: u32,
}

pub const QUALITIES: [Quality; 3] = [
    Quality { name: "Nhẹ", half: true, fps: 30, bitrate: 3 },
    Quality { name: "Nét", half: false, fps: 30, bitrate: 6 },
    Quality { name: "Mượt", half: false, fps: 60, bitrate: 10 },
];

/// Trần băng thông cho mọi máy thu cộng lại, Mbps. 0 là không đặt.
pub const CAPS: [u32; 4] = [0, 8, 4, 2];

impl Default for Settings {
    fn default() -> Self {
        Settings { pin: new_pin(), quality: 0, sound: true, mic: true, cursor: true, crisp: true, cap: 0, screen: 0 }
    }
}

impl Settings {
    /// Dòng lạ hoặc giá trị sai được bỏ qua, giữ mặc định.
    pub fn parse(text: &str) -> Self {
        let mut s = Settings::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let on = value == "1";
            match key {
                "pin" if valid_pin(value) => s.pin = value.into(),
                "quality" => s.quality = value.parse().ok().filter(|&q| q < QUALITIES.len()).unwrap_or(0),
                "sound" => s.sound = on,
                "mic" => s.mic = on,
                "cursor" => s.cursor = on,
                "crisp" => s.crisp = on,
                "cap" => s.cap = value.parse().ok().filter(|&c| c < CAPS.len()).unwrap_or(0),
                "screen" => s.screen = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        s
    }

    pub fn serialize(&self) -> String {
        format!(
            "pin={}\nquality={}\nsound={}\nmic={}\ncursor={}\ncrisp={}\ncap={}\nscreen={}\n",
            self.pin, self.quality, self.sound as u8, self.mic as u8, self.cursor as u8, self.crisp as u8, self.cap, self.screen
        )
    }
}

/// Kích thước video theo tỉ lệ thật của màn hình. Màn hình lớn hơn 1080p được thu về cao 1080.
pub fn output_size((w, h): (u32, u32), half: bool) -> (u32, u32) {
    let max = if half { 720 } else { 1080 };
    let (w, h) = if h > max { (w * max / h, max) } else { (w, h) };
    (w & !1, h & !1) // NV12 cần số chẵn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_ignores_garbage() {
        let s = Settings { pin: "001234".into(), quality: 2, sound: false, mic: false, cursor: false, crisp: false, cap: 2, screen: 1 };
        assert_eq!(Settings::parse(&s.serialize()), s);
        let bad = Settings::parse("pin=abc\nquality=9\ncap=7\nrac\n");
        assert!(valid_pin(&bad.pin) && bad.quality == 0 && bad.cap == 0 && bad.mic && bad.crisp);
    }

    #[test]
    fn output_keeps_monitor_shape() {
        assert_eq!(output_size((1920, 1080), true), (1280, 720));
        assert_eq!(output_size((2560, 1440), false), (1920, 1080));
        assert_eq!(output_size((1366, 768), false), (1366, 768));
    }
}
