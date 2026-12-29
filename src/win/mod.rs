//! Cửa sổ chính, khay hệ thống, và nối giao diện với phần cast.

mod audio;
mod caster;
mod encoder;
pub mod live;
mod pointer;
mod screen;
mod selftest;
mod system;

use crate::hub::Hub;
use crate::server::{new_pin, Server};
use crate::settings::{output_size, Settings, CAPS, QUALITIES};
use crate::canvas::{Fonts, Rect};
use crate::view::{self, Action, Model, Switch};
use ab_glyph::FontArc;
use caster::{Control, Job};
use std::cell::RefCell;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const TITLE: PCWSTR = w!("Cast màn hình");
const CLASS: PCWSTR = w!("CastManHinhWindow");
const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW: u32 = WM_APP + 2;
const TIMER: usize = 1;
const MENU_SHOW: usize = 1;
const MENU_POWER: usize = 2;
const MENU_MIC: usize = 3;
const MENU_EXIT: usize = 4;

struct App {
    hwnd: HWND,
    model: Model,
    /// Chỉ nạp khi cửa sổ hiện, để lúc chạy ở khay không tốn RAM.
    fonts: Option<Fonts>,
    scale: f32,
    hits: Vec<(Rect, Action)>,
    icons: (HICON, HICON),
    server: Arc<Server>,
    port: u16,
    control: Arc<Control>,
    sent: u64,
    ticks: u64,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Menu và hộp thoại bơm thông điệp lồng nhau, nên không được giữ App khi mở chúng.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

pub fn main() {
    let args: Vec<String> = std::env::args().collect();
    unsafe { _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if args.get(1).map(String::as_str) == Some("--test") {
        std::process::exit(selftest::run(&args[2..]));
    }
    unsafe {
        let _single = CreateMutexW(None, false, w!("CastManHinh_SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(CLASS, None) {
                _ = PostMessageW(h, WM_SHOW, WPARAM(0), LPARAM(0));
            }
            return;
        }
        if let Err(why) = run() {
            MessageBoxW(None, &HSTRING::from(why), TITLE, MB_ICONERROR);
        }
    }
}

fn load_fonts() -> Option<Fonts> {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into()) + r"\Fonts\";
    let font = |names: &[&str]| names.iter().find_map(|n| FontArc::try_from_vec(std::fs::read(dir.clone() + n).ok()?).ok());
    Some(Fonts { regular: font(&["segoeui.ttf", "arial.ttf"])?, bold: font(&["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"])? })
}

fn make_job(m: &Model) -> Job {
    let q = &QUALITIES[m.settings.quality];
    let (cap, crisp) = (CAPS[m.settings.cap], m.settings.crisp);
    Job { screen: m.settings.screen, cap, crisp, options: encoder::Options { size: output_size(m.native(), q.half), fps: q.fps, kbps: q.bitrate * 1000, live: false } }
}

unsafe fn run() -> Result<(), String> {
    let windows_error = |e: windows::core::Error| format!("Không mở được app: {}", e.message());
    let instance: HINSTANCE = GetModuleHandleW(None).map_err(windows_error)?.into();
    let icons = (dot_icon(0x7C8999), dot_icon(0x2F7BEA));
    RegisterClassExW(&WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hCursor: LoadCursorW(None, IDC_ARROW).map_err(windows_error)?,
        hIcon: icons.1,
        lpszClassName: CLASS,
        ..Default::default()
    });
    let fonts = Some(load_fonts().ok_or("Không tìm thấy phông Segoe UI hoặc Arial.")?);
    let text = std::fs::read_to_string(system::data_folder("CastManHinh") + r"\settings.txt").unwrap_or_default();
    let mut model = Model { settings: Settings::parse(&text), screens: system::screens(), light: system::light_mode(), on: true, ..view::sample() };
    if model.settings.screen >= model.screens.len() {
        model.settings.screen = 0;
    }
    let hub = Arc::new(Hub::default());
    let (server, port) = Server::start(hub.clone(), model.settings.pin.clone())
        .map_err(|e| format!("Không mở được cổng mạng 8720-8729: {e}"))?;
    let control = Control::start(hub, make_job(&model));

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0), CLASS, TITLE, style, CW_USEDEFAULT, CW_USEDEFAULT, 100, 100, None, None, instance, None,
    )
    .map_err(windows_error)?;
    title_bar(hwnd, !model.light);
    let app = App { hwnd, model, fonts, scale: 1.0, hits: vec![], icons, server, port, control, sent: 0, ticks: 0 };
    APP.with(|a| *a.borrow_mut() = Some(app));
    resize(hwnd, GetDpiForWindow(hwnd), None);
    with(|a| {
        a.apply();
        a.save();
        a.refresh();
        a.tray(NIM_ADD);
    });
    _ = ShowWindow(hwnd, SW_SHOW);
    SetTimer(hwnd, TIMER, 1000, None);
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    Ok(())
}

unsafe fn dark_title_bar(hwnd: HWND) {
    title_bar(hwnd, true);
}

unsafe fn title_bar(hwnd: HWND, dark: bool) {
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: HWND, attribute: u32, value: *const i32, size: u32) -> i32;
    }
    DwmSetWindowAttribute(hwnd, 20, &(dark as i32), 4); // DWMWA_USE_IMMERSIVE_DARK_MODE
}

/// Đặt cỡ cửa sổ theo DPI, thu nhỏ nếu màn hình không đủ cao. Mặc định đặt giữa màn hình.
unsafe fn fit_window(hwnd: HWND, dpi: u32, at: Option<(i32, i32)>, size: (f32, f32), set_scale: impl FnOnce(f32)) {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
    let work = info.rcWork;
    let mut frame = RECT::default();
    let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
    _ = AdjustWindowRectExForDpi(&mut frame, style, false, WINDOW_EX_STYLE(0), dpi);
    let (fw, fh) = (frame.right - frame.left, frame.bottom - frame.top);
    let scale = (dpi as f32 / 96.0)
        .min((work.right - work.left - fw) as f32 / size.0)
        .min((work.bottom - work.top - fh) as f32 / size.1)
        .max(0.5);
    let (w, h) = ((size.0 * scale).round() as i32 + fw, (size.1 * scale).round() as i32 + fh);
    let (x, y) = at.unwrap_or(((work.left + work.right - w) / 2, (work.top + work.bottom - h) / 2));
    set_scale(scale);
    _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    _ = InvalidateRect(hwnd, None, false);
}

unsafe fn resize(hwnd: HWND, dpi: u32, at: Option<(i32, i32)>) {
    fit_window(hwnd, dpi, at, (view::WIDTH, view::HEIGHT), |scale| _ = with(|a| a.scale = scale));
}

/// Đưa ảnh đã vẽ lên cửa sổ.
unsafe fn blit(dc: HDC, map: &mut tiny_skia::Pixmap) {
    let (w, h) = (map.width() as i32, map.height() as i32);
    // tiny-skia dùng RGBA, GDI dùng BGRA.
    map.data_mut().chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    SetDIBitsToDevice(dc, 0, 0, w as u32, h as u32, 0, 0, 0, h as u32, map.data().as_ptr() as _, &info, DIB_RGB_COLORS);
}

fn dot_icon(rgb: u32) -> HICON {
    const N: i32 = 32;
    let mut px = vec![0u8; (N * N * 4) as usize];
    for y in 0..N {
        for x in 0..N {
            let d = ((x as f32 - 15.5).powi(2) + (y as f32 - 15.5).powi(2)).sqrt();
            let i = ((y * N + x) * 4) as usize;
            px[i] = rgb as u8;
            px[i + 1] = (rgb >> 8) as u8;
            px[i + 2] = (rgb >> 16) as u8;
            px[i + 3] = ((12.5 - d).clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
    let mask = [0u8; (N * N / 8) as usize];
    unsafe { CreateIcon(None, N, N, 1, 32, mask.as_ptr(), px.as_ptr()).unwrap_or_default() }
}

impl App {
    fn redraw(&self) {
        unsafe { _ = InvalidateRect(self.hwnd, None, false) };
    }

    fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() && !IsIconic(self.hwnd).as_bool() }
    }

    fn tray(&self, what: NOTIFY_ICON_MESSAGE) {
        let watched = self.model.viewers > 0;
        let mut d = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: if watched { self.icons.1 } else { self.icons.0 },
            ..Default::default()
        };
        let tip = match (self.model.on, self.model.viewers) {
            (false, _) => "Đang tắt cast".to_string(),
            (_, 0) => "Đang chờ máy thu".into(),
            (_, n) => format!("Đang cast tới {n} máy"),
        };
        for (to, from) in d.szTip.iter_mut().zip(tip.encode_utf16()) {
            *to = from;
        }
        unsafe { _ = Shell_NotifyIconW(what, &d) };
    }

    /// Mỗi giây một lần. Chỉ vẽ lại khi có gì đổi và cửa sổ đang hiện.
    fn refresh(&mut self) {
        let before = self.model.clone();
        let hub = &self.control.hub;
        self.model.viewers = hub.viewers();
        let sent = hub.sent.load(Relaxed);
        let rate = (sent - std::mem::replace(&mut self.sent, sent)) as f32 * 8.0 / 1e6;
        if self.model.viewers == 0 {
            self.model.rates.clear();
        } else {
            self.model.rates.push(rate);
            let old = self.model.rates.len().saturating_sub(view::HISTORY);
            self.model.rates.drain(..old);
        }
        self.model.slow = self.control.slow.load(Relaxed);
        self.model.warning = if self.model.on { self.control.warning.lock().unwrap().clone() } else { String::new() };
        self.model.failed = self.model.on && self.control.failed.load(Relaxed);
        if self.ticks % 5 == 0 && self.visible() || self.ticks == 0 {
            self.find_addresses();
        }
        self.ticks += 1;
        if (before.viewers, before.on) != (self.model.viewers, self.model.on) {
            self.tray(NIM_MODIFY);
        }
        if before != self.model && self.visible() {
            self.redraw();
        }
    }

    /// Card mạng đang chọn vẫn được giữ khi có card khác cắm vào hay rút ra.
    fn find_addresses(&mut self) {
        let chosen = self.model.chosen().cloned();
        self.model.addresses = system::addresses().into_iter().map(|(kind, ip)| (kind, format!("{ip}:{}", self.port))).collect();
        self.model.address = chosen.and_then(|c| self.model.addresses.iter().position(|a| *a == c)).unwrap_or(0);
    }

    /// Đưa cài đặt sang phần cast. Âm thanh và con trỏ đổi ngay, không ngắt hình.
    fn apply(&self) {
        let (s, c) = (&self.model.settings, &self.control);
        c.sound.store(s.sound, Relaxed);
        c.mic.store(s.mic, Relaxed);
        c.cursor.store(s.cursor, Relaxed);
    }

    fn save(&self) {
        let dir = system::data_folder("CastManHinh");
        _ = std::fs::create_dir_all(&dir);
        _ = std::fs::write(dir + r"\settings.txt", self.model.settings.serialize());
    }

    fn act(&mut self, action: Action) {
        let s = &mut self.model.settings;
        self.model.copied = false;
        match action {
            Action::Power => {
                self.model.on = !self.model.on;
                self.control.hub.set_open(self.model.on);
            }
            Action::CopyLink => {
                let link = self.model.addresses.get(self.model.address).map(|a| format!("http://{}/#{}", a.1, s.pin));
                self.model.copied = link.is_some_and(|l| copy(self.hwnd, &l));
            }
            Action::NextAddress => self.model.address = (self.model.address + 1) % self.model.addresses.len().max(1),
            Action::NewPin => {
                s.pin = new_pin();
                self.server.set_pin(s.pin.clone());
            }
            Action::Toggle(Switch::Sound) => s.sound = !s.sound,
            Action::Toggle(Switch::Mic) => s.mic = !s.mic,
            Action::Toggle(Switch::Cursor) => s.cursor = !s.cursor,
            Action::Quality(_) | Action::Cap(_) | Action::Toggle(Switch::Crisp) | Action::NextScreen => {
                match action {
                    Action::Quality(i) => s.quality = i,
                    Action::Cap(i) => s.cap = i,
                    Action::Toggle(_) => s.crisp = !s.crisp,
                    _ => {
                        self.model.screens = system::screens();
                        s.screen = (s.screen + 1) % self.model.screens.len().max(1);
                    }
                }
                self.control.set_job(make_job(&self.model));
            }
        }
        self.apply();
        self.save();
        self.refresh();
        self.tray(NIM_MODIFY);
        self.redraw();
    }

    /// Ẩn xuống khay thì nhả phông chữ và trả RAM.
    fn hide(&mut self) {
        self.fonts = None;
        unsafe { _ = ShowWindow(self.hwnd, SW_HIDE) };
        system::trim_memory();
    }

    /// Phím Tab chuyển qua từng nút theo thứ tự trên màn hình.
    fn focus_next(&mut self, back: bool) {
        let n = self.hits.len();
        if n == 0 {
            return;
        }
        let now = self.hits.iter().position(|h| Some(h.1) == self.model.focus);
        let next = match (now, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        self.model.focus = Some(self.hits[next].1);
        self.redraw();
    }

    fn at(&self, l: LPARAM) -> Option<Action> {
        let (x, y) = ((l.0 as i16) as f32 / self.scale, ((l.0 >> 16) as i16) as f32 / self.scale);
        self.hits.iter().find(|(r, _)| r.contains(x, y)).map(|h| h.1)
    }

    unsafe fn paint(&mut self) {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(self.hwnd, &mut ps);
        if self.fonts.is_none() {
            self.fonts = load_fonts();
        }
        let Some(fonts) = &self.fonts else {
            _ = EndPaint(self.hwnd, &ps);
            return;
        };
        let (mut map, hits) = view::render(&self.model, fonts, self.scale);
        self.hits = hits;
        blit(dc, &mut map);
        _ = EndPaint(self.hwnd, &ps);
    }
}

fn copy(hwnd: HWND, text: &str) -> bool {
    const UNICODE_TEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return false;
        }
        let done = (|| -> windows::core::Result<()> {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)?;
            std::ptr::copy_nonoverlapping(wide.as_ptr(), GlobalLock(memory) as *mut u16, wide.len());
            _ = GlobalUnlock(memory);
            SetClipboardData(UNICODE_TEXT, HANDLE(memory.0))?; // từ đây Windows giữ vùng nhớ này
            Ok(())
        })();
        _ = CloseClipboard();
        done.is_ok()
    }
}

unsafe fn tray_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let (on, mic) = with(|a| (a.model.on, a.model.settings.mic)).unwrap_or_default();
    _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, w!("Mở cửa sổ"));
    _ = AppendMenuW(menu, MF_STRING, MENU_POWER, if on { w!("Dừng cast") } else { w!("Bật cast") });
    _ = AppendMenuW(menu, if mic { MF_STRING | MF_CHECKED } else { MF_STRING }, MENU_MIC, w!("Micro"));
    _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Thoát"));
    let mut p = POINT::default();
    _ = GetCursorPos(&mut p);
    _ = SetForegroundWindow(hwnd);
    _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, None);
    _ = DestroyMenu(menu);
}

unsafe fn show(hwnd: HWND) {
    _ = ShowWindow(hwnd, SW_SHOWNORMAL);
    _ = SetForegroundWindow(hwnd);
    with(|a| {
        a.ticks = 0; // cập nhật lại địa chỉ ngay
        a.refresh();
        a.redraw();
    });
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            if with(|a| a.paint()).is_none() {
                _ = ValidateRect(hwnd, None);
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE => {
            with(|a| {
                let hover = a.at(l);
                if hover != a.model.hover {
                    a.model.hover = hover;
                    a.redraw();
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0,
                    };
                    _ = TrackMouseEvent(&mut t);
                }
            });
        }
        WM_MOUSELEAVE => {
            with(|a| {
                a.model.hover = None;
                a.redraw();
            });
        }
        WM_SETCURSOR if l.0 as u16 as u32 == HTCLIENT => {
            let hand = with(|a| a.model.hover.is_some()).unwrap_or(false);
            if let Ok(c) = LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }) {
                SetCursor(c);
            }
            return LRESULT(1);
        }
        WM_LBUTTONDOWN => {
            with(|a| {
                a.model.focus = None;
                if let Some(action) = a.at(l) {
                    a.act(action);
                }
            });
        }
        WM_KEYDOWN => {
            with(|a| match VIRTUAL_KEY(w.0 as u16) {
                VK_TAB => a.focus_next(GetKeyState(VK_SHIFT.0 as i32) < 0),
                VK_RETURN | VK_SPACE => {
                    // Nút đang chọn có thể vừa biến mất, ví dụ khi chỉ còn một card mạng.
                    if let Some(action) = a.model.focus.filter(|f| a.hits.iter().any(|h| h.1 == *f)) {
                        a.act(action);
                    }
                }
                _ => {}
            });
        }
        WM_SETTINGCHANGE => {
            with(|a| {
                a.model.light = system::light_mode();
                title_bar(hwnd, !a.model.light);
                a.redraw();
            });
        }
        WM_TIMER => {
            with(|a| a.refresh());
        }
        WM_TRAY => match l.0 as u32 {
            WM_LBUTTONUP => show(hwnd),
            WM_RBUTTONUP => tray_menu(hwnd),
            _ => {}
        },
        WM_SHOW => show(hwnd),
        WM_COMMAND => match w.0 & 0xFFFF {
            MENU_SHOW => show(hwnd),
            MENU_POWER => _ = with(|a| a.act(Action::Power)),
            MENU_MIC => _ = with(|a| a.act(Action::Toggle(Switch::Mic))),
            MENU_EXIT => _ = DestroyWindow(hwnd),
            _ => {}
        },
        WM_DPICHANGED => {
            let r = *(l.0 as *const RECT);
            resize(hwnd, w.0 as u32 & 0xFFFF, Some((r.left, r.top)));
        }
        // Còn bật cast thì bấm X chỉ ẩn xuống khay.
        WM_CLOSE => match with(|a| a.model.on.then(|| a.hide())) {
            Some(None) => _ = DestroyWindow(hwnd),
            _ => {}
        },
        WM_DESTROY => {
            with(|a| {
                a.save();
                a.tray(NIM_DELETE);
                a.control.hub.set_open(false);
            });
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}
