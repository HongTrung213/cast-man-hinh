//! Đóng gói H.264 và AAC theo dạng FLV, là dạng mà RTMP chở.

use super::rtmp::{Amf, amf};
use crate::mp4::{decoder_config, parse, AAC_FRAME, AUDIO_SCALE};

pub const AUDIO: u8 = 8;
pub const VIDEO: u8 = 9;
pub const DATA: u8 = 18;

#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    pub kind: u8,
    /// Mili giây kể từ đầu lượt phát.
    pub time: u32,
    pub key: bool,
    /// Thông số luồng: không bao giờ được bỏ.
    pub setup: bool,
    pub body: Vec<u8>,
}

pub struct Format {
    pub size: (u32, u32),
    pub fps: u32,
    /// kbps
    pub video_rate: u32,
    pub audio_rate: u32,
}

pub struct Muxer {
    fps: u64,
    params: Option<(Vec<u8>, Vec<u8>)>,
    head: Vec<Packet>,
    sounds: u64,
    /// Tiếng lùi lại chừng này mẫu cho khớp hình.
    audio_delay: u64,
    last_key: Option<u64>,
}

impl Muxer {
    pub fn new(f: &Format, audio_delay: u64) -> Self {
        let n = |k: &str, v: u32| (k.to_string(), Amf::Number(v as f64));
        let info = Amf::Map(vec![
            n("width", f.size.0), n("height", f.size.1), n("framerate", f.fps), n("videocodecid", 7), n("videodatarate", f.video_rate),
            n("audiocodecid", 10), n("audiodatarate", f.audio_rate), n("audiosamplerate", AUDIO_SCALE as u32), n("audiosamplesize", 16),
            ("stereo".into(), Amf::Bool(true)), ("encoder".into(), Amf::Text("LivestreamManHinh".into())),
        ]);
        let setup = |kind, body| Packet { kind, time: 0, key: false, setup: true, body };
        let head = vec![setup(DATA, amf(&[Amf::Text("onMetaData".into()), info])), setup(AUDIO, vec![0xAF, 0, 0x11, 0x90])];
        Muxer { fps: f.fps as u64, params: None, head, sounds: 0, audio_delay, last_key: None }
    }

    /// Đã lâu không có khung đầy đủ nào: bộ nén không theo nhịp 2 giây đã đặt, phải yêu cầu.
    pub fn key_overdue(&self, tick: u64) -> bool {
        self.last_key.is_some_and(|k| tick > k + self.fps * 2 + 3)
    }

    /// `data`: một khung Annex B từ bộ nén.
    pub fn video(&mut self, tick: u64, data: &[u8], out: &mut Vec<Packet>) {
        let p = parse(data);
        let time = (tick * 1000 / self.fps) as u32;
        if let (Some(sps), Some(pps)) = (p.sps, p.pps) {
            if self.params.as_ref().map_or(true, |old| old.0 != sps || old.1 != pps) {
                out.append(&mut self.head);
                let body = [&[0x17, 0, 0, 0, 0], &decoder_config(&sps, &pps)[..]].concat();
                out.push(Packet { kind: VIDEO, time, key: false, setup: true, body });
                self.params = Some((sps, pps));
            }
        }
        // Người xem chỉ bắt đầu được từ khung đầy đủ, nên trước nó không gửi gì.
        if self.params.is_none() || p.data.is_empty() || (self.last_key.is_none() && !p.key) {
            return;
        }
        if p.key {
            self.last_key = Some(tick);
        }
        let body = [&[if p.key { 0x17 } else { 0x27 }, 1, 0, 0, 0], &p.data[..]].concat();
        out.push(Packet { kind: VIDEO, time, key: p.key, setup: false, body });
    }

    pub fn audio(&mut self, frame: &[u8], out: &mut Vec<Packet>) {
        let time = ((self.audio_delay + self.sounds * AAC_FRAME) * 1000 / AUDIO_SCALE) as u32;
        self.sounds += 1;
        if self.last_key.is_some() {
            out.push(Packet { kind: AUDIO, time, key: false, setup: false, body: [&[0xAF, 1], frame].concat() });
        }
    }
}

/// Nội dung file .flv, dùng khi tự kiểm tra.
pub fn file(packets: &[Packet]) -> Vec<u8> {
    let mut out = b"FLV\x01\x05\0\0\0\x09\0\0\0\0".to_vec();
    for p in packets {
        out.push(p.kind);
        out.extend(&(p.body.len() as u32).to_be_bytes()[1..]);
        let t = p.time.to_be_bytes();
        out.extend([t[1], t[2], t[3], t[0], 0, 0, 0]);
        out.extend(&p.body);
        out.extend((p.body.len() as u32 + 11).to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = &[0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 0, 1, 0x68, 4, 0, 0, 0, 1, 0x65, 9];
    const DELTA: &[u8] = &[0, 0, 0, 1, 0x41, 9];

    #[test]
    fn starts_at_a_keyframe_with_setup_first() {
        let f = Format { size: (2, 2), fps: 30, video_rate: 1, audio_rate: 1 };
        let (mut m, mut out) = (Muxer::new(&f, 960), vec![]);
        m.video(0, DELTA, &mut out);
        m.audio(&[1], &mut out);
        assert!(out.is_empty());
        m.video(30, KEY, &mut out);
        m.audio(&[1], &mut out);
        m.video(31, DELTA, &mut out);
        let kinds: Vec<_> = out.iter().map(|p| (p.kind, p.setup, p.key, p.time)).collect();
        assert_eq!(kinds, [
            (DATA, true, false, 0), (AUDIO, true, false, 0), (VIDEO, true, false, 1000), (VIDEO, false, true, 1000), (AUDIO, false, false, 41),
            (VIDEO, false, false, 1033),
        ]);
        assert!(!m.key_overdue(90) && m.key_overdue(94));
    }
}
