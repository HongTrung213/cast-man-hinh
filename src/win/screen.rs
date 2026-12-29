//! Lấy hình màn hình bằng Desktop Duplication (API của Windows, không chạm vào tiến trình game),
//! rồi để GPU co giãn và đổi sang NV12 trong một bước.

use super::pointer::Pointer;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

pub struct Device {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub output: IDXGIOutput1,
    pub vendor: u32,
}

/// Mọi màn hình của mọi GPU, theo thứ tự hiện trong app.
pub fn outputs(factory: &IDXGIFactory1) -> Vec<(IDXGIAdapter1, IDXGIOutput)> {
    let mut all = vec![];
    for a in (0..).map_while(|i| unsafe { factory.EnumAdapters1(i) }.ok()) {
        all.extend((0..).map_while(|i| unsafe { a.EnumOutputs(i) }.ok()).map(|o| (a.clone(), o)));
    }
    all
}

impl Device {
    pub fn new(screen: usize) -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            // Laptop hai GPU: phải dùng đúng GPU đang nối với màn hình cần chụp.
            let mut all = outputs(&factory);
            if all.is_empty() {
                return Err(DXGI_ERROR_NOT_FOUND.into());
            }
            let (adapter, output) = all.swap_remove(if screen < all.len() { screen } else { 0 });
            let vendor = adapter.GetDesc1()?.VendorId;
            let output = output.cast()?;
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                &adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(),
                // Không cho driver mở thêm thread và vùng đệm tối ưu: việc ở đây quá nhẹ để cần tới.
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT
                    | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
                None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context),
            )?;
            let (device, context) = (device.unwrap(), context.unwrap());
            // Bộ mã hóa chạy ở thread riêng trên cùng thiết bị này.
            _ = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            // Khi game chiếm hết GPU, vài lệnh copy nhỏ này vẫn cần được chen vào đúng nhịp.
            _ = device.cast::<IDXGIDevice>()?.SetGPUThreadPriority(7);
            Ok(Device { device, context, output, vendor })
        }
    }
}

fn texture(device: &ID3D11Device, w: u32, h: u32, init: Option<&[u8]>) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0, MiscFlags: 0,
    };
    let data = init.map(|b| D3D11_SUBRESOURCE_DATA { pSysMem: b.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 });
    let mut t = None;
    unsafe { device.CreateTexture2D(&desc, data.as_ref().map(|d| d as *const _), Some(&mut t))? };
    Ok(t.unwrap())
}

/// Phần màn hình đã đổi kể từ lần hỏi trước, để biết ô nào cần gửi lại ở dạng nét gốc.
#[derive(Default)]
pub struct Changes {
    pub all: bool,
    pub rects: Vec<RECT>,
}

/// Ảnh đang được chép từ GPU về RAM.
struct Grab {
    staging: ID3D11Texture2D,
    size: (u32, u32),
    waiting: bool,
}

/// Bản sao của khung hình có vẽ thêm con trỏ; chỉ tạo khi con trỏ hiện.
struct Composed {
    texture: ID3D11Texture2D,
    target: ID3D11RenderTargetView,
    view: ID3D11VideoProcessorInputView,
}

struct Converter {
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    source: ID3D11Texture2D,
    source_view: ID3D11VideoProcessorInputView,
    composed: Option<Composed>,
    size: (u32, u32),
}

struct Cursor {
    image: ID3D11ShaderResourceView,
    size: (i32, i32),
}

pub struct Screen {
    d3d: Device,
    video: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    duplication: Option<IDXGIOutputDuplication>,
    converter: Option<Converter>,
    pointer: Option<Pointer>,
    cursor: Option<Cursor>,
    cursor_pos: Option<(i32, i32)>,
    out: (u32, u32),
    fps: u32,
    pub show_cursor: bool,
    /// Vùng đặt hình (trái, trên, phải, dưới) trong khung ra, quanh nó là viền đen. None thì kéo kín khung.
    pub area: Option<(i32, i32, i32, i32)>,
    /// Số lần màn hình thật sự được vẽ lại kể từ lúc mở.
    presents: u32,
    /// Màn hình xoay thì hình của Windows trả về nằm ngang, không khớp ô với trang xem.
    rotated: bool,
    /// None thì không theo dõi, đỡ tốn công cho app livestream.
    changes: Option<Changes>,
    composed_now: bool,
    grab: Option<Grab>,
}

fn input_view(video: &ID3D11VideoDevice, e: &ID3D11VideoProcessorEnumerator, t: &ID3D11Texture2D) -> Result<ID3D11VideoProcessorInputView> {
    let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { FourCC: 0, ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
    let mut v = None;
    unsafe { video.CreateVideoProcessorInputView(t, e, &desc, Some(&mut v))? };
    Ok(v.unwrap())
}

impl Screen {
    pub fn new(d3d: Device, out: (u32, u32), fps: u32, show_cursor: bool) -> Result<Self> {
        let video = d3d.device.cast()?;
        let video_context = d3d.context.cast()?;
        Ok(Screen {
            d3d, video, video_context, duplication: None, converter: None, pointer: None, cursor: None, cursor_pos: None, out, fps, show_cursor, area: None, presents: 0,
            rotated: false, changes: None, composed_now: false, grab: None,
        })
    }

    pub fn has_picture(&self) -> bool {
        self.converter.is_some()
    }

    /// Khung đầu tiên Windows trả về có thể đen hoàn toàn, nên chỉ tin từ lần vẽ thứ hai.
    pub fn is_settled(&self) -> bool {
        self.presents >= 2
    }

    /// Cập nhật hình mới nhất. Mất kết nối (game đổi độ phân giải, UAC) thì giữ hình cũ và thử nối lại.
    /// Trả về true nếu có gì thay đổi, kể cả con trỏ.
    pub fn update(&mut self) -> Result<bool> {
        if self.duplication.is_none() {
            match unsafe { self.d3d.output.DuplicateOutput(&self.d3d.device) } {
                Ok(d) => {
                    self.rotated = ![DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_MODE_ROTATION_IDENTITY].contains(&unsafe { d.GetDesc() }.Rotation);
                    self.duplication = Some(d);
                    self.changed_all();
                }
                Err(e) if [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_UNSUPPORTED].contains(&e.code()) => {
                    return Err(e)
                }
                Err(_) => return Ok(false),
            }
        }
        let dup = self.duplication.clone().unwrap();
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        match unsafe { dup.AcquireNextFrame(0, &mut info, &mut resource) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
            Err(e) if [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET].contains(&e.code()) => return Err(e),
            Err(_) => {
                self.duplication = None;
                return Ok(false);
            }
        }
        let result = self.take(&dup, &info, resource);
        unsafe { _ = dup.ReleaseFrame() };
        result
    }

    fn take(&mut self, dup: &IDXGIOutputDuplication, info: &DXGI_OUTDUPL_FRAME_INFO, resource: Option<IDXGIResource>) -> Result<bool> {
        let mut moved = false;
        if info.LastMouseUpdateTime != 0 {
            let p = info.PointerPosition;
            let at = p.Visible.as_bool().then_some((p.Position.x, p.Position.y));
            moved = self.show_cursor && at != self.cursor_pos;
            if moved {
                self.changed_cursor();
            }
            self.cursor_pos = at;
            if moved {
                self.changed_cursor();
            }
        }
        if info.PointerShapeBufferSize > 0 {
            self.changed_cursor();
            self.cursor = self.read_cursor(dup, info.PointerShapeBufferSize)?;
            self.changed_cursor();
        }
        let Some(resource) = resource.filter(|_| info.LastPresentTime != 0 || self.converter.is_none()) else { return Ok(moved) };
        self.presents += (info.LastPresentTime != 0) as u32;
        let frame: ID3D11Texture2D = resource.cast()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { frame.GetDesc(&mut desc) };
        let size = (desc.Width, desc.Height);
        if self.converter.as_ref().map(|c| c.size) != Some(size) {
            self.converter = Some(self.make_converter(size)?);
            self.changed_all();
        }
        if self.changes.is_some() && self.note_changes(dup, info.TotalMetadataBufferSize).is_err() {
            self.changed_all();
        }
        unsafe { self.d3d.context.CopyResource(&self.converter.as_ref().unwrap().source, &frame) };
        Ok(true)
    }

    pub fn track_changes(&mut self) {
        self.changes = Some(Changes { all: true, rects: vec![] });
    }

    pub fn take_changes(&mut self) -> Changes {
        self.changes.as_mut().map(std::mem::take).unwrap_or_default()
    }

    fn changed_all(&mut self) {
        if let Some(c) = &mut self.changes {
            c.all = true;
        }
    }

    fn changed_cursor(&mut self) {
        if let (Some(c), Some((x, y)), Some(cursor)) = (&mut self.changes, self.cursor_pos, &self.cursor) {
            c.rects.push(RECT { left: x, top: y, right: x + cursor.size.0, bottom: y + cursor.size.1 });
        }
    }

    fn note_changes(&mut self, dup: &IDXGIOutputDuplication, bytes: u32) -> Result<()> {
        let Some(c) = &mut self.changes else { return Ok(()) };
        if c.all || bytes == 0 {
            c.all = true;
            return Ok(());
        }
        let mut used = 0;
        let mut moves = vec![DXGI_OUTDUPL_MOVE_RECT::default(); bytes as usize / std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>() + 1];
        unsafe { dup.GetFrameMoveRects(std::mem::size_of_val(&moves[..]) as u32, moves.as_mut_ptr(), &mut used)? };
        c.rects.extend(moves[..used as usize / std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>()].iter().map(|m| m.DestinationRect));
        let mut dirty = vec![RECT::default(); bytes as usize / std::mem::size_of::<RECT>() + 1];
        unsafe { dup.GetFrameDirtyRects(std::mem::size_of_val(&dirty[..]) as u32, dirty.as_mut_ptr(), &mut used)? };
        c.rects.extend(&dirty[..used as usize / std::mem::size_of::<RECT>()]);
        Ok(())
    }

    /// Độ phân giải gốc của hình đang có, nếu lấy được mảnh nét gốc từ nó.
    pub fn original_size(&self) -> Option<(u32, u32)> {
        self.converter.as_ref().filter(|_| !self.rotated).map(|c| c.size)
    }

    /// Bảo GPU chép một vùng của khung vừa vẽ (có cả con trỏ) về RAM. Không chờ; lấy kết quả bằng `grabbed`.
    pub fn grab(&mut self, (x, y, w, h): (u32, u32, u32, u32)) -> Result<()> {
        use crate::tiles::{RUN, TILE};
        if self.grab.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: RUN * TILE, Height: TILE, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING,
                BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0,
            };
            let mut t = None;
            unsafe { self.d3d.device.CreateTexture2D(&desc, None, Some(&mut t))? };
            self.grab = Some(Grab { staging: t.unwrap(), size: (0, 0), waiting: false });
        }
        let (Some(c), Some(g)) = (&self.converter, &mut self.grab) else { return Ok(()) };
        let from = c.composed.as_ref().filter(|_| self.composed_now).map_or(&c.source, |x| &x.texture);
        let part = D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
        unsafe {
            self.d3d.context.CopySubresourceRegion(&g.staging, 0, 0, 0, 0, from, 0, Some(&part));
            self.d3d.context.Flush();
        }
        (g.size, g.waiting) = ((w, h), true);
        Ok(())
    }

    /// Điểm ảnh RGB của vùng đã xin, hoặc None nếu GPU chưa chép xong.
    pub fn grabbed(&mut self) -> Result<Option<(Vec<u8>, u32, u32)>> {
        let Some(g) = self.grab.as_mut().filter(|g| g.waiting) else { return Ok(None) };
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        match unsafe { self.d3d.context.Map(&g.staging, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut map)) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(None),
            Err(e) => return Err(e),
        }
        let (w, h) = g.size;
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h as usize {
            let row = unsafe { std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize), w as usize * 4) };
            rgb.extend(row.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]));
        }
        unsafe { self.d3d.context.Unmap(&g.staging, 0) };
        g.waiting = false;
        Ok(Some((rgb, w, h)))
    }

    fn make_converter(&self, size: (u32, u32)) -> Result<Converter> {
        let rate = DXGI_RATIONAL { Numerator: self.fps, Denominator: 1 };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate, InputWidth: size.0, InputHeight: size.1,
            OutputFrameRate: rate, OutputWidth: self.out.0, OutputHeight: self.out.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        unsafe {
            let enumerator = self.video.CreateVideoProcessorEnumerator(&content)?;
            let processor = self.video.CreateVideoProcessor(&enumerator, 0)?;
            let source = texture(&self.d3d.device, size.0, size.1, None)?;
            let source_view = input_view(&self.video, &enumerator, &source)?;
            let ctx = &self.video_context;
            // Màn hình là RGB đầy đủ dải; video là BT.709 dải 16-235.
            let rgb = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
            let bt709 = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (1 << 4) };
            ctx.VideoProcessorSetStreamColorSpace(&processor, 0, &rgb);
            ctx.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            ctx.VideoProcessorSetStreamFrameFormat(&processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            ctx.VideoProcessorSetOutputColorSpace(&processor, &bt709);
            if let Some((left, top, right, bottom)) = self.area {
                let mut black = D3D11_VIDEO_COLOR::default();
                black.Anonymous.YCbCr = D3D11_VIDEO_COLOR_YCbCrA { Y: 16.0 / 255.0, Cb: 0.5, Cr: 0.5, A: 1.0 };
                ctx.VideoProcessorSetOutputBackgroundColor(&processor, true, &black);
                ctx.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&RECT { left, top, right, bottom }));
            }
            Ok(Converter { enumerator, processor, source, source_view, composed: None, size })
        }
    }

    /// Vẽ hình hiện tại, kéo giãn kín khung ra, vào texture NV12 của bộ mã hóa.
    pub fn draw_into(&mut self, target: &ID3D11Texture2D, slice: u32) -> Result<()> {
        let with_cursor = self.draw_cursor()?;
        self.composed_now = with_cursor;
        let c = self.converter.as_ref().unwrap();
        let mut desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY, ..Default::default() };
        desc.Anonymous.Texture2DArray = D3D11_TEX2D_ARRAY_VPOV { MipSlice: 0, FirstArraySlice: slice, ArraySize: 1 };
        let mut view = None;
        unsafe { self.video.CreateVideoProcessorOutputView(target, &c.enumerator, &desc, Some(&mut view))? };
        let input = c.composed.as_ref().filter(|_| with_cursor).map_or(&c.source_view, |x| &x.view);
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: TRUE, pInputSurface: ManuallyDrop::new(Some(input.clone())), ..Default::default()
        };
        unsafe {
            let result = self.video_context.VideoProcessorBlt(&c.processor, view.as_ref().unwrap(), 0, std::slice::from_ref(&stream));
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result
        }
    }

    /// Trong game con trỏ thường ẩn, khi đó không tốn thêm bước nào. Trả về true nếu đã vẽ con trỏ.
    fn draw_cursor(&mut self) -> Result<bool> {
        if !self.show_cursor {
            return Ok(false);
        }
        let (Some(at), Some(cursor), Some(c)) = (self.cursor_pos, &self.cursor, &mut self.converter) else { return Ok(false) };
        let device = &self.d3d.device;
        if self.pointer.is_none() {
            self.pointer = Some(Pointer::new(device)?);
        }
        if c.composed.is_none() {
            let copy = texture(device, c.size.0, c.size.1, None)?;
            let mut target = None;
            unsafe { device.CreateRenderTargetView(&copy, None, Some(&mut target))? };
            let view = input_view(&self.video, &c.enumerator, &copy)?;
            c.composed = Some(Composed { texture: copy, target: target.unwrap(), view });
        }
        let x = c.composed.as_ref().unwrap();
        unsafe { self.d3d.context.CopyResource(&x.texture, &c.source) };
        self.pointer.as_ref().unwrap().draw(&self.d3d.context, &x.target, &cursor.image, at, cursor.size);
        Ok(true)
    }

    fn read_cursor(&self, dup: &IDXGIOutputDuplication, size: u32) -> Result<Option<Cursor>> {
        let mut raw = vec![0u8; size as usize];
        let (mut needed, mut info) = (0, DXGI_OUTDUPL_POINTER_SHAPE_INFO::default());
        unsafe { dup.GetFramePointerShape(size, raw.as_mut_ptr() as _, &mut needed, &mut info)? };
        let Some((w, h, pixels)) = crate::cursor::to_bgra(info.Type, info.Width, info.Height, info.Pitch, &raw) else {
            return Ok(None);
        };
        let t = texture(&self.d3d.device, w, h, Some(&pixels))?;
        let mut image = None;
        unsafe { self.d3d.device.CreateShaderResourceView(&t, None, Some(&mut image))? };
        Ok(Some(Cursor { image: image.unwrap(), size: (w as i32, h as i32) }))
    }
}
