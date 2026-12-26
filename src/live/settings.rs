//! Lựa chọn của người dùng, lưu ở %LOCALAPPDATA%\LivestreamManHinh\settings.txt. Khóa stream được mã hóa trước khi lưu.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Platform {
    YouTube,
    Facebook,
    Twitch,
}

pub const PLATFORMS: [Platform; 3] = [Platform::YouTube, Platform::Facebook, Platform::Twitch];

impl Platform {
    pub fn name(self) -> &'static str {
        ["YouTube", "Facebook", "Twitch"][self as usize]
    }

    /// Trang để lấy khóa stream và xem buổi phát.
    pub fn page(self) -> &'static str {
        ["https://www.youtube.com/live_dashboard", "https://www.facebook.com/live/producer", "https://dashboard.twitch.tv/settings/stream"]
            [self as usize]
    }
}

pub struct Preset {
    pub name: &'static str,
    pub full: bool,
    pub fps: u32,
}

pub const PRESETS: [Preset; 3] = [
    Preset { name: "Nhẹ", full: false, fps: 30 },
    Preset { name: "Nét", full: true, fps: 30 },
    Preset { name: "Mượt", full: true, fps: 60 },
];

/// Hình gửi đi.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    /// Luôn là 16:9, vì Facebook chỉ nhận vài cỡ cố định.
    pub size: (u32, u32),
    /// Vùng đặt màn hình trong đó (trái, trên, phải, dưới); quanh nó là viền đen.
    pub area: (i32, i32, i32, i32),
    pub fps: u32,
    /// Mbps
    pub bitrate: u32,
}

pub fn output(native: (u32, u32), preset: &Preset, platform: Platform) -> Output {
    // Màn hình nhỏ thì không phóng to lên 1080, chỉ tốn mạng.
    let size = if preset.full && native.1 >= 900 { (1920, 1080) } else { (1280, 720) };
    let k = (size.0 as f64 / native.0 as f64).min(size.1 as f64 / native.1 as f64);
    let fit = |n: u32, max: u32| (((n as f64 * k / 2.0).round() as u32) * 2).min(max);
    let (w, h) = (fit(native.0, size.0), fit(native.1, size.1));
    let (x, y) = ((size.0 - w) / 4 * 2, (size.1 - h) / 4 * 2);
    // Mức mà cả YouTube và Facebook nhận; Twitch nhận tối đa 6.
    let bitrate = match (size.1, preset.fps) {
        (720, 30) => 4,
        (1080, 60) if platform != Platform::Twitch => 9,
        _ => 6,
    };
    Output { size, area: (x as i32, y as i32, (x + w) as i32, (y + h) as i32), fps: preset.fps, bitrate }
}

/// Khóa hợp lệ, hoặc lý do không nhận. Chép nhầm thứ khác là lỗi hay gặp nhất.
pub fn check_key(text: &str, platform: Platform) -> Result<String, String> {
    let key = text.trim();
    if key.is_empty() {
        return Err("Chưa chép gì. Hãy chép khóa stream rồi bấm lại.".into());
    }
    if key.contains("://") {
        return Err("Đây là một địa chỉ, không phải khóa stream.".into());
    }
    if !(8..=500).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Nội dung vừa chép không giống khóa stream.".into());
    }
    let real = if key.starts_with("live_") {
        Some(Platform::Twitch)
    } else if key.starts_with("FB-") {
        Some(Platform::Facebook)
    } else {
        None
    };
    match real {
        Some(r) if r != platform => Err(format!("Khóa này có vẻ là của {}, không phải {}.", r.name(), platform.name())),
        _ => Ok(key.into()),
    }
}

#[derive(Clone, PartialEq)]
pub struct Settings {
    pub platform: Platform,
    pub keys: [String; 3],
    pub quality: usize,
    pub sound: bool,
    /// Mặc định tắt: phát công khai mà không biết micro đang mở thì tai hại hơn là quên bật.
    pub mic: bool,
    pub cursor: bool,
    pub screen: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { platform: Platform::YouTube, keys: Default::default(), quality: 0, sound: true, mic: false, cursor: true, screen: 0 }
    }
}

impl Settings {
    pub fn key(&self) -> &str {
        &self.keys[self.platform as usize]
    }

    /// Dòng lạ hoặc giá trị sai được bỏ qua, giữ mặc định.
    pub fn parse(text: &str, unseal: impl Fn(&str) -> Option<String>) -> Self {
        let mut s = Settings::default();
        for (name, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let on = value == "1";
            match name {
                "platform" => s.platform = PLATFORMS.into_iter().find(|p| p.name() == value).unwrap_or(s.platform),
                "quality" => s.quality = value.parse().ok().filter(|&q| q < PRESETS.len()).unwrap_or(0),
                "sound" => s.sound = on,
                "mic" => s.mic = on,
                "cursor" => s.cursor = on,
                "screen" => s.screen = value.parse().unwrap_or(0),
                _ => {
                    if let Some(p) = PLATFORMS.into_iter().find(|p| name.strip_prefix("key_") == Some(p.name())) {
                        s.keys[p as usize] = unseal(value).unwrap_or_default();
                    }
                }
            }
        }
        s
    }

    /// `seal` không mã hóa được thì khóa không được lưu, thay vì lưu dạng đọc được.
    pub fn serialize(&self, seal: impl Fn(&str) -> Option<String>) -> String {
        let mut out = format!(
            "platform={}\nquality={}\nsound={}\nmic={}\ncursor={}\nscreen={}\n",
            self.platform.name(), self.quality, self.sound as u8, self.mic as u8, self.cursor as u8, self.screen
        );
        for p in PLATFORMS {
            let key = &self.keys[p as usize];
            if let Some(sealed) = Some(key).filter(|k| !k.is_empty()).and_then(|k| seal(k)) {
                out += &format!("key_{}={sealed}\n", p.name());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_never_writes_a_plain_key() {
        let flip = |s: &str| Some(s.chars().rev().collect::<String>());
        let s = Settings { platform: Platform::Twitch, keys: ["".into(), "FB-1?a=b=c".into(), "live_123".into()], quality: 2, mic: true, ..Default::default() };
        let text = s.serialize(flip);
        assert!(Settings::parse(&text, flip) == s && !text.contains("live_123"));
        assert!(!s.serialize(|_| None).contains("key_"));
        let bad = Settings::parse("platform=Tik\nquality=9\nkey_YouTube=x\nrac\n", |_| None);
        assert!(bad == Settings::default());
    }

    #[test]
    fn output_is_always_16_by_9() {
        let at = |native, i: usize, p| output(native, &PRESETS[i], p);
        let o = at((1920, 1080), 2, Platform::YouTube);
        assert_eq!((o.size, o.area, o.bitrate), ((1920, 1080), (0, 0, 1920, 1080), 9));
        assert_eq!(at((1920, 1080), 2, Platform::Twitch).bitrate, 6);
        assert_eq!(at((1366, 768), 1, Platform::Facebook).size, (1280, 720));
        assert_eq!(at((1366, 768), 1, Platform::Facebook).area, (0, 0, 1280, 720));
        assert_eq!(at((2560, 1080), 1, Platform::YouTube).area, (0, 134, 1920, 944));
        assert_eq!(at((1080, 1920), 0, Platform::YouTube).area, (436, 0, 842, 720));
    }

    #[test]
    fn catches_wrong_paste() {
        let y = Platform::YouTube;
        assert_eq!(check_key(" abcd-efgh-ijkl \r\n", y).unwrap(), "abcd-efgh-ijkl");
        for bad in ["", "ngắn", "rtmp://a.b/live2", "hai chu cach nhau", "live_123_abc"] {
            assert!(check_key(bad, y).is_err(), "{bad}");
        }
        assert!(check_key("live_123_abc", Platform::Twitch).is_ok());
        assert!(check_key("FB-1-0-Ab?s_bl=1&s_ps=1", Platform::Facebook).is_ok());
    }
}
