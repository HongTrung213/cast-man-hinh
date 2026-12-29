//! Nén H.264 bằng chip mã hóa của GPU và nén AAC, qua Media Foundation có sẵn trong Windows.
//! Gọi thẳng bộ mã hóa thay vì ghi MP4, để lấy được từng khung ngay khi nén xong.

use crate::timeline::RATE;
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result, GUID, VARIANT};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

/// Mỗi khung NV12 1080p khoảng 3 MB VRAM.
const MAX_FRAMES_IN_FLIGHT: u32 = 6;
/// Khi cast, bộ nén chạy ở chế độ độ trễ thấp nên chỉ giữ một hai khung.
const MAX_FRAMES_CAST: u32 = 4;
/// Dưới mức này mắt không thấy khác, nên đừng tốn thêm bit. Chữ đứng yên đã có mảnh nét gốc lo.
const LEAST_QP: u32 = 20;
const TICKS: i64 = 10_000_000;

#[derive(Clone)]
pub struct Options {
    pub size: (u32, u32),
    pub fps: u32,
    pub kbps: u32,
    /// Phát lên nền tảng: tốc độ cố định và cứ 2 giây có một khung đầy đủ, như YouTube, Facebook, Twitch yêu cầu.
    pub live: bool,
}

/// Một khung đã nén.
pub struct Coded {
    /// Số thứ tự nhịp và số nhịp mà khung này chiếm.
    pub tick: u64,
    pub ticks: u64,
    pub data: Vec<u8>,
}

fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

fn video_type(o: &Options, format: &GUID) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, format)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(o.size.0, o.size.1))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(o.fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

fn audio_type(format: &GUID, bytes_per_second: u32, align: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, format)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
        t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, align)?;
        Ok(t)
    }
}

pub fn memory_sample(bytes: &[u8]) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
        let mut data = std::ptr::null_mut();
        buffer.Lock(&mut data, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(bytes.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        Ok(sample)
    }
}

fn bytes_of(sample: &IMFSample) -> Result<Vec<u8>> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut len))?;
        let out = std::slice::from_raw_parts(data, len as usize).to_vec();
        buffer.Unlock()?;
        Ok(out)
    }
}

/// Lấy một khung ra khỏi bộ nén. None nghĩa là nó cần thêm dữ liệu vào.
fn pull(mft: &IMFTransform, stream: u32, is_async: bool) -> Result<Option<Vec<u8>>> {
    unsafe {
        for _ in 0..3 {
            let info = mft.GetOutputStreamInfo(stream)?;
            let own = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
            let sample = if own {
                None
            } else {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(4096))?)?;
                Some(sample)
            };
            let mut out = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: stream, pSample: ManuallyDrop::new(sample), ..Default::default() }];
            let mut status = 0;
            let result = mft.ProcessOutput(0, &mut out, &mut status);
            let sample = ManuallyDrop::take(&mut out[0].pSample);
            ManuallyDrop::drop(&mut out[0].pEvents);
            match result {
                Ok(()) => return sample.map(|s| bytes_of(&s)).transpose(),
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let t = mft.GetOutputAvailableType(stream, 0)?;
                    mft.SetOutputType(stream, &t, 0)?;
                    if is_async {
                        return Ok(None); // phải chờ sự kiện kế tiếp mới được lấy tiếp
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Err(E_FAIL.into())
    }
}

pub struct VideoEncoder {
    mft: IMFTransform,
    /// Chỉ bộ mã hóa phần cứng mới chạy theo sự kiện.
    events: Option<IMFMediaEventGenerator>,
    codec: Option<ICodecAPI>,
    streams: (u32, u32),
    /// Số khung bộ mã hóa đang sẵn sàng nhận.
    wanted: u32,
    waiting: VecDeque<(u64, u64)>,
    pool: Option<IMFVideoSampleAllocatorEx>,
    _manager: Option<IMFDXGIDeviceManager>,
    fps: u32,
    started: bool,
    pub name: String,
}

fn list(flags: MFT_ENUM_FLAG) -> Vec<IMFActivate> {
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
    let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
    let (mut all, mut n) = (std::ptr::null_mut(), 0);
    unsafe {
        if MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags | MFT_ENUM_FLAG_SORTANDFILTER, Some(&input), Some(&output), &mut all, &mut n).is_err() || all.is_null() {
            return vec![];
        }
        let out = (0..n as usize).filter_map(|i| (*all.add(i)).take()).collect();
        CoTaskMemFree(Some(all as _));
        out
    }
}

fn text(a: &IMFActivate, key: &GUID) -> String {
    let mut buf = [0u16; 128];
    let mut len = 0;
    match unsafe { a.GetString(key, &mut buf, Some(&mut len)) } {
        Ok(()) => String::from_utf16_lossy(&buf[..(len as usize).min(128)]),
        Err(_) => String::new(),
    }
}

impl VideoEncoder {
    /// `device`: thiết bị D3D11 và mã hãng GPU của nó. None thì khung hình nằm ở RAM (chỉ dùng khi tự kiểm tra).
    /// Ưu tiên chip mã hóa; không có mới dùng CPU. Trả về kèm việc có phải phần cứng không.
    pub fn new(device: Option<(&ID3D11Device, u32)>, o: &Options) -> Result<(Self, bool)> {
        let vendor = device.map(|d| format!("VEN_{:04X}", d.1));
        let mut last = E_FAIL.into();
        for (hardware, flags) in [(true, MFT_ENUM_FLAG_HARDWARE), (false, MFT_ENUM_FLAG_SYNCMFT)] {
            for a in list(flags) {
                // Laptop hai GPU: chip mã hóa phải cùng GPU với khung hình.
                let made_by = text(&a, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute);
                if hardware && !made_by.is_empty() && vendor.as_ref().is_some_and(|v| !made_by.eq_ignore_ascii_case(v)) {
                    continue;
                }
                match Self::open(&a, device.map(|d| d.0), o, hardware) {
                    Ok(e) => return Ok((e, hardware)),
                    Err(e) => {
                        last = e;
                        unsafe { _ = a.ShutdownObject() };
                    }
                }
            }
        }
        Err(last)
    }

    fn open(activate: &IMFActivate, device: Option<&ID3D11Device>, o: &Options, hardware: bool) -> Result<Self> {
        unsafe {
            let mft: IMFTransform = activate.ActivateObject()?;
            let attributes = mft.GetAttributes().ok();
            let flag = |key: &GUID| attributes.as_ref().and_then(|a| a.GetUINT32(key).ok()).unwrap_or(0) != 0;
            let is_async = flag(&MF_TRANSFORM_ASYNC);
            if let Some(a) = &attributes {
                if is_async {
                    a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                }
                _ = a.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            let mut manager = None;
            if let Some(device) = device {
                let mut token = 0;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let m = manager.as_ref().unwrap();
                m.ResetDevice(device, token)?;
                if hardware || flag(&MF_SA_D3D11_AWARE) {
                    mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, m.as_raw() as usize)?;
                }
            }
            let (mut input, mut output) = ([0], [0]);
            if mft.GetStreamIDs(&mut input, &mut output).is_err() {
                (input, output) = ([0], [0]); // bộ nén có số luồng cố định thì đánh số từ 0
            }

            let codec: Option<ICodecAPI> = mft.cast().ok();
            // Bộ nén nào không hỗ trợ mục nào thì bỏ qua mục đó.
            let tune = |key: &GUID, v: VARIANT| codec.as_ref().is_some_and(|c| c.SetValue(key, &v).is_ok());
            let bits = o.kbps * 1000;
            tune(&CODECAPI_AVLowLatencyMode, true.into());
            let mode = if o.live { eAVEncCommonRateControlMode_CBR } else { eAVEncCommonRateControlMode_PeakConstrainedVBR };
            tune(&CODECAPI_AVEncCommonRateControlMode, (mode.0 as u32).into());
            tune(&CODECAPI_AVEncCommonMeanBitRate, bits.into());
            tune(&CODECAPI_AVEncCommonMaxBitRate, (bits / 4 * 5).into());
            tune(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32.into());
            // Khi cast, khung hình đầy đủ được chèn lúc có máy vào xem và TCP không làm mất gói nào. Nhịp 10 giây
            // chỉ để trang xem có chỗ cắt bớt hình cũ khỏi bộ nhớ. Khung đầy đủ rất to, càng ít càng đỡ tốn mạng.
            tune(&CODECAPI_AVEncMPVGOPSize, (o.fps * if o.live { 2 } else { 10 }).into());
            if !o.live {
                tune(&CODECAPI_AVEncVideoMinQP, LEAST_QP.into());
            }

            let coded = video_type(o, &MFVideoFormat_H264)?;
            coded.SetUINT32(&MF_MT_AVG_BITRATE, bits)?;
            coded.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            if mft.SetOutputType(output[0], &coded, 0).is_err() {
                coded.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
                mft.SetOutputType(output[0], &coded, 0)?;
            }
            let raw = video_type(o, &MFVideoFormat_NV12)?;
            mft.SetInputType(input[0], &raw, 0)?;

            let pool = match &manager {
                Some(m) => {
                    let mut ptr = std::ptr::null_mut();
                    MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut ptr)?;
                    let pool = IMFVideoSampleAllocatorEx::from_raw(ptr);
                    pool.SetDirectXManager(m)?;
                    let mut a = None;
                    MFCreateAttributes(&mut a, 1)?;
                    let a = a.unwrap();
                    a.SetUINT32(&MF_SA_D3D11_BINDFLAGS, (D3D11_BIND_RENDER_TARGET.0 | if hardware { D3D11_BIND_VIDEO_ENCODER.0 } else { 0 }) as u32)?;
                    pool.InitializeSampleAllocatorEx(2, if o.live { MAX_FRAMES_IN_FLIGHT } else { MAX_FRAMES_CAST }, &a, &raw)?;
                    Some(pool)
                }
                None => None,
            };
            let events = if is_async { Some(mft.cast()?) } else { None };
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(VideoEncoder {
                mft, events, codec, streams: (input[0], output[0]), wanted: 0, waiting: VecDeque::new(), pool, _manager: manager,
                fps: o.fps, started: false, name: text(activate, &MFT_FRIENDLY_NAME_Attribute),
            })
        }
    }

    pub fn force_key(&self) {
        if let Some(c) = &self.codec {
            unsafe { _ = c.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &1u32.into()) };
        }
    }

    /// Đổi tốc độ khi đang nén. Trả về false nếu bộ nén không cho đổi giữa chừng.
    pub fn set_rate(&self, kbps: u32) -> bool {
        let Some(c) = &self.codec else { return false };
        let bits = kbps * 1000;
        unsafe {
            _ = c.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &(bits / 4 * 5).into());
            c.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &bits.into()).is_ok()
        }
    }

    pub fn busy(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Vẽ một khung vào vùng nhớ của GPU rồi nén. Trả về false nếu bộ mã hóa chưa kịp, tức là bỏ khung này.
    pub fn draw(&mut self, tick: u64, ticks: u64, out: &mut Vec<Coded>, draw: impl FnOnce(&ID3D11Texture2D, u32) -> Result<()>) -> Result<bool> {
        self.poll(out)?;
        let ready = self.events.is_none() || self.wanted > 0;
        let Some(pool) = self.pool.as_ref().filter(|_| ready) else { return Ok(false) };
        let sample = unsafe {
            let sample = match pool.AllocateSample() {
                Ok(s) => s,
                Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => return Ok(false),
                Err(e) => return Err(e),
            };
            let buffer = sample.GetBufferByIndex(0)?;
            let dxgi: IMFDXGIBuffer = buffer.cast()?;
            let mut ptr = std::ptr::null_mut();
            dxgi.GetResource(&ID3D11Texture2D::IID, &mut ptr)?;
            let texture = ID3D11Texture2D::from_raw(ptr);
            draw(&texture, dxgi.GetSubresourceIndex()?)?;
            buffer.SetCurrentLength(buffer.GetMaxLength()?)?;
            sample
        };
        self.submit(&sample, tick, ticks, out)
    }

    pub fn submit(&mut self, sample: &IMFSample, tick: u64, ticks: u64, out: &mut Vec<Coded>) -> Result<bool> {
        self.poll(out)?;
        if self.events.is_some() && self.wanted == 0 {
            return Ok(false);
        }
        unsafe {
            sample.SetSampleTime(tick as i64 * TICKS / self.fps as i64)?;
            sample.SetSampleDuration(ticks as i64 * TICKS / self.fps as i64)?;
            self.mft.ProcessInput(self.streams.0, sample, 0)?;
        }
        self.wanted = self.wanted.saturating_sub(1);
        self.waiting.push_back((tick, ticks));
        self.poll(out)?;
        Ok(true)
    }

    fn collect(&mut self, out: &mut Vec<Coded>) -> Result<bool> {
        let Some(mut data) = pull(&self.mft, self.streams.1, self.events.is_some())? else { return Ok(false) };
        // Vài bộ nén không kèm SPS/PPS trong luồng mà để riêng ở kiểu dữ liệu ra.
        if !std::mem::replace(&mut self.started, true) && crate::mp4::parse(&data).sps.is_none() {
            let mut head = [0u8; 512];
            let mut len = 0;
            let found = unsafe { self.mft.GetOutputCurrentType(self.streams.1).and_then(|t| t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut head, Some(&mut len))) };
            if found.is_ok() {
                data.splice(0..0, head[..len as usize].iter().copied());
            }
        }
        if let Some((tick, ticks)) = self.waiting.pop_front() {
            out.push(Coded { tick, ticks, data });
        }
        Ok(true)
    }

    /// Nhận mọi khung đã nén xong, không chờ.
    pub fn poll(&mut self, out: &mut Vec<Coded>) -> Result<()> {
        let Some(events) = self.events.clone() else {
            while self.busy() && self.collect(out)? {}
            return Ok(());
        };
        loop {
            let event = match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(e) => e,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(e) => return Err(e),
            };
            let kind = unsafe {
                event.GetStatus()?.ok()?;
                MF_EVENT_TYPE(event.GetType()? as i32)
            };
            if kind == METransformNeedInput {
                self.wanted += 1;
            } else if kind == METransformHaveOutput {
                self.collect(out)?;
            }
        }
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        unsafe {
            _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                _ = s.Shutdown();
            }
        }
    }
}

pub struct AudioEncoder {
    mft: IMFTransform,
}

impl AudioEncoder {
    /// `bytes_per_second`: Windows chỉ nhận 12000, 16000, 20000 hoặc 24000 (96 đến 192 kbps).
    pub fn new(bytes_per_second: u32) -> Result<Self> {
        unsafe {
            let mft: IMFTransform = CoCreateInstance(&AACMFTEncoder, None, CLSCTX_ALL)?;
            mft.SetInputType(0, &audio_type(&MFAudioFormat_PCM, RATE as u32 * 4, 4)?, 0)?;
            mft.SetOutputType(0, &audio_type(&MFAudioFormat_AAC, bytes_per_second, 1)?, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(AudioEncoder { mft })
        }
    }

    /// `at`: vị trí của mẫu đầu tiên. Trả về các khung AAC, mỗi khung 1024 mẫu.
    pub fn encode(&mut self, pcm: &[i16], at: i64) -> Result<Vec<Vec<u8>>> {
        let mut out = vec![];
        if pcm.is_empty() {
            return Ok(out);
        }
        let bytes = unsafe { std::slice::from_raw_parts(pcm.as_ptr() as *const u8, std::mem::size_of_val(pcm)) };
        let sample = memory_sample(bytes)?;
        unsafe {
            sample.SetSampleTime(at * TICKS / RATE)?;
            sample.SetSampleDuration(pcm.len() as i64 / 2 * TICKS / RATE)?;
            self.mft.ProcessInput(0, &sample, 0)?;
        }
        while let Some(frame) = pull(&self.mft, 0, false)? {
            out.push(frame);
        }
        Ok(out)
    }
}
