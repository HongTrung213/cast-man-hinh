//! Đóng gói H.264 và AAC thành fMP4 từng khung một, để trình duyệt phát ngay khi nhận.
//! Hình và tiếng là hai luồng riêng, mỗi luồng có đoạn mở đầu (init) của nó.

pub const VIDEO_SCALE: u64 = 90_000;
pub const AUDIO_SCALE: u64 = 48_000;
/// Số mẫu trong một khung AAC.
pub const AAC_FRAME: u64 = 1024;

fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let len = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut out = Vec::with_capacity(len);
    out.extend((len as u32).to_be_bytes());
    out.extend(name);
    parts.iter().for_each(|p| out.extend_from_slice(p));
    out
}

fn full(name: &[u8; 4], version: u8, flags: u32, parts: &[&[u8]]) -> Vec<u8> {
    let head = (((version as u32) << 24) | flags).to_be_bytes();
    let mut all: Vec<&[u8]> = vec![&head];
    all.extend(parts);
    boxed(name, &all)
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

fn init(scale: u32, size: (u32, u32), handler: &[u8; 4], media_header: Vec<u8>, entry: Vec<u8>) -> Vec<u8> {
    let audio = size == (0, 0);
    let ftyp = boxed(b"ftyp", &[b"iso5", &512u32.to_be_bytes(), b"iso5iso6mp41"]);
    let mvhd = full(b"mvhd", 0, 0, &[&u32s(&[0, 0, scale, 0, 0x10000, 0x0100_0000, 0, 0]), &u32s(&MATRIX), &u32s(&[0; 6]), &u32s(&[2])]);
    let volume = if audio { 0x0100_0000 } else { 0 };
    let tkhd = full(b"tkhd", 0, 3, &[
        &u32s(&[0, 0, 1, 0, 0, 0, 0, 0, volume]), &u32s(&MATRIX), &u32s(&[size.0 << 16, size.1 << 16]),
    ]);
    let mdhd = full(b"mdhd", 0, 0, &[&u32s(&[0, 0, scale, 0]), &[0x55, 0xC4, 0, 0]]);
    let hdlr = full(b"hdlr", 0, 0, &[&[0; 4], handler, &[0; 12], b"cast\0"]);
    let dinf = boxed(b"dinf", &[&full(b"dref", 0, 0, &[&u32s(&[1]), &full(b"url ", 0, 1, &[])])]);
    let empty = |n| full(n, 0, 0, &[&[0; 4]]);
    let stbl = boxed(b"stbl", &[
        &full(b"stsd", 0, 0, &[&u32s(&[1]), &entry]), &empty(b"stts"), &empty(b"stsc"), &full(b"stsz", 0, 0, &[&[0; 8]]), &empty(b"stco"),
    ]);
    let minf = boxed(b"minf", &[&media_header, &dinf, &stbl]);
    let trak = boxed(b"trak", &[&tkhd, &boxed(b"mdia", &[&mdhd, &hdlr, &minf])]);
    let mvex = boxed(b"mvex", &[&full(b"trex", 0, 0, &[&u32s(&[1, 1, 0, 0, 0])])]);
    [ftyp, boxed(b"moov", &[&mvhd, &trak, &mvex])].concat()
}

/// AVCDecoderConfigurationRecord: thông số mà bộ giải mã cần trước khung đầu tiên. FLV và MP4 dùng chung dạng này.
pub fn decoder_config(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let (s, p) = ((sps.len() as u16).to_be_bytes(), (pps.len() as u16).to_be_bytes());
    [&[1, sps[1], sps[2], sps[3], 0xFF, 0xE1], &s[..], sps, &[1], &p, pps].concat()
}

pub fn video_init(sps: &[u8], pps: &[u8], size: (u32, u32)) -> Vec<u8> {
    let avcc = boxed(b"avcC", &[&decoder_config(sps, pps)]);
    let entry = boxed(b"avc1", &[
        &[0, 0, 0, 0, 0, 0, 0, 1], &[0; 16], &(size.0 as u16).to_be_bytes(), &(size.1 as u16).to_be_bytes(),
        &u32s(&[0x48_0000, 0x48_0000, 0]), &[0, 1], &[0; 32], &[0, 0x18, 0xFF, 0xFF], &avcc,
    ]);
    init(VIDEO_SCALE as u32, size, b"vide", full(b"vmhd", 0, 1, &[&[0; 8]]), entry)
}

/// AAC-LC, 48 kHz, stereo.
pub fn audio_init() -> Vec<u8> {
    const RATE: u32 = 96_000;
    let mut es = vec![3, 25, 0, 1, 0, 4, 17, 0x40, 0x15, 0, 0, 0];
    es.extend(u32s(&[RATE, RATE]));
    es.extend([5, 2, 0x11, 0x90, 6, 1, 2]);
    let entry = boxed(b"mp4a", &[
        &[0, 0, 0, 0, 0, 0, 0, 1], &[0; 8], &[0, 2, 0, 16, 0, 0, 0, 0], &((AUDIO_SCALE as u32) << 16).to_be_bytes(), &full(b"esds", 0, 0, &[&es]),
    ]);
    init(AUDIO_SCALE as u32, (0, 0), b"soun", full(b"smhd", 0, 0, &[&[0; 4]]), entry)
}

/// Một khung hình, hoặc vài khung tiếng liền nhau. `time`, `duration` theo thang của luồng đó.
/// Trang xem đọc thẳng thời gian ở byte 60 và cờ khung đầy đủ ở byte 96.
pub fn fragment<T: AsRef<[u8]>>(seq: u32, time: u64, duration: u32, key: bool, frames: &[T]) -> Vec<u8> {
    let flags: u32 = if key { 0x0200_0000 } else { 0x0101_0000 };
    let table = |offset: u32| {
        let each = frames.iter().flat_map(|f| [duration, f.as_ref().len() as u32, flags]);
        u32s(&[frames.len() as u32, offset].into_iter().chain(each).collect::<Vec<_>>())
    };
    let total: usize = frames.iter().map(|f| f.as_ref().len()).sum();
    let build = |offset: u32| {
        let traf = boxed(b"traf", &[
            &full(b"tfhd", 0, 0x02_0000, &[&u32s(&[1])]),
            &full(b"tfdt", 1, 0, &[&time.to_be_bytes()]),
            &full(b"trun", 0, 0x701, &[&table(offset)]),
        ]);
        boxed(b"moof", &[&full(b"mfhd", 0, 0, &[&u32s(&[seq])]), &traf])
    };
    let size = build(0).len() as u32;
    let mut out = build(size + 8);
    out.reserve_exact(total + 8);
    out.extend((total as u32 + 8).to_be_bytes());
    out.extend(b"mdat");
    frames.iter().for_each(|f| out.extend_from_slice(f.as_ref()));
    out
}

#[derive(Default, Debug)]
pub struct Picture {
    pub sps: Option<Vec<u8>>,
    pub pps: Option<Vec<u8>>,
    pub key: bool,
    /// Các NAL hình, mỗi NAL có 4 byte độ dài phía trước.
    pub data: Vec<u8>,
}

/// Tách luồng Annex B (ngăn bằng 00 00 01) mà bộ mã hóa trả về.
pub fn parse(stream: &[u8]) -> Picture {
    let mut starts = vec![];
    let mut i = 0;
    while i + 3 <= stream.len() {
        if stream[i + 2] > 1 {
            i += 3;
        } else if stream[i..i + 3] == [0, 0, 1] {
            starts.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut p = Picture::default();
    for (k, &s) in starts.iter().enumerate() {
        let mut nal = &stream[s + 3..starts.get(k + 1).copied().unwrap_or(stream.len())];
        while let [rest @ .., 0] = nal {
            nal = rest;
        }
        let Some(first) = nal.first() else { continue };
        match first & 31 {
            7 if nal.len() > 3 => p.sps = Some(nal.to_vec()),
            8 => p.pps = Some(nal.to_vec()),
            kind @ 1..=5 => {
                p.key |= kind == 5;
                p.data.extend((nal.len() as u32).to_be_bytes());
                p.data.extend_from_slice(nal);
            }
            _ => {} // dấu ngăn khung, SEI: trình duyệt không cần
        }
    }
    p
}

pub fn codec(sps: &[u8]) -> String {
    format!("avc1.{:02x}{:02x}{:02x}", sps[1], sps[2], sps[3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_annex_b() {
        let p = parse(&[0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 1, 0x68, 4, 0, 0, 0, 1, 0x65, 0, 0, 3, 1, 7]);
        assert_eq!(p.sps.unwrap(), [0x67, 1, 2, 3]);
        assert_eq!(p.pps.unwrap(), [0x68, 4]);
        assert!(p.key);
        assert_eq!(p.data, [0, 0, 0, 6, 0x65, 0, 0, 3, 1, 7]);
    }

    #[test]
    fn fragment_points_at_its_data() {
        let f = fragment(1, 5, 3000, true, &[&[7, 8, 9][..], &[10]]);
        let moof = u32::from_be_bytes(f[..4].try_into().unwrap()) as usize;
        let trun = f.windows(4).position(|w| w == b"trun").unwrap();
        let offset = u32::from_be_bytes(f[trun + 12..trun + 16].try_into().unwrap()) as usize;
        assert_eq!(offset, moof + 8);
        assert_eq!(&f[offset..], [7, 8, 9, 10]);
        assert_eq!(&f[trun + 16..trun + 24], [0, 0, 0x0B, 0xB8, 0, 0, 0, 3]);
        assert_eq!((&f[60..68], f[96]), (&5u64.to_be_bytes()[..], 2)); // trang xem dựa vào hai chỗ này
    }
}
