//! Cửa sổ và khay của app livestream.

mod selftest;
mod streamer;

use super::*;
use crate::live::settings::{check_key, Settings};
use crate::live::view::{self, Action, Model, Phase};
use std::time::Instant;
use streamer::{Control, Order};
use windows::Win32::Security::Cryptography::*;

const APP_NAME: &str = "LivestreamManHinh";
const TITLE: PCWSTR = w!("Livestream màn hình");
const CLASS: PCWSTR = w!("LivestreamManHinhWindow");

struct App {
    hwnd: HWND,
    model: Model,
    /// Chỉ nạp khi cửa sổ hiện, để lúc chạy ở khay không tốn RAM.
    fonts: Option<Fonts>,
    scale: f32,
    hits: Vec<(Rect, Action)>,
    /// Chưa phát, đang phát, trục trặc.
    icons: [HICON; 3],
    control: Arc<Control>,
    sent: u64,
    /// Lời nhắc sau khi dán khóa, giữ tới lần bấm kế tiếp.
    note: String,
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
        let _single = CreateMutexW(None, false, w!("LivestreamManHinh_SingleInstance"));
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

/// Mã hóa bằng tài khoản Windows đang dùng: chép file cài đặt sang máy hay tài khoản khác thì không đọc được khóa.
fn seal(key: &str) -> Option<String> {
    let input = CRYPT_INTEGER_BLOB { cbData: key.len() as u32, pbData: key.as_ptr() as _ };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()? };
    Some(take_blob(out).iter().map(|b| format!("{b:02x}")).collect())
}

fn unseal(hex: &str) -> Option<String> {
    let bytes: Option<Vec<u8>> = hex.as_bytes().chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok()).collect();
    let bytes = bytes?;
    let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as _ };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()? };
    String::from_utf8(take_blob(out)).ok()
}

fn take_blob(b: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    unsafe {
        let v = std::slice::from_raw_parts(b.pbData, b.cbData as usize).to_vec();
        _ = LocalFree(HLOCAL(b.pbData as _));
        v
    }
}

fn settings_file() -> String {
    system::data_folder(APP_NAME) + r"\settings.txt"
}

unsafe fn run() -> Result<(), String> {
    let windows_error = |e: windows::core::Error| format!("Không mở được app: {}", e.message());
    let instance: HINSTANCE = GetModuleHandleW(None).map_err(windows_error)?.into();
    let icons = [dot_icon(0x97A1AD), dot_icon(0xF2555A), dot_icon(0xE5A84B)];
    RegisterClassExW(&WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hCursor: LoadCursorW(None, IDC_ARROW).map_err(windows_error)?,
        hIcon: icons[1],
        lpszClassName: CLASS,
        ..Default::default()
    });
    let fonts = Some(load_fonts().ok_or("Không tìm thấy phông Segoe UI hoặc Arial.")?);
    let text = std::fs::read_to_string(settings_file()).unwrap_or_default();
    let mut settings = Settings::parse(&text, unseal);
    let screens = system::screens();
    if settings.screen >= screens.len() {
        settings.screen = 0;
    }
    let model = Model { settings, phase: Phase::Off, rate: 0.0, seconds: 0, warning: String::new(), screens, hover: None };
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0), CLASS, TITLE, style, CW_USEDEFAULT, CW_USEDEFAULT, 100, 100, None, None, instance, None,
    )
    .map_err(windows_error)?;
    dark_title_bar(hwnd);
    let app = App { hwnd, model, fonts, scale: 1.0, hits: vec![], icons, control: Control::start(), sent: 0, note: String::new() };
    APP.with(|a| *a.borrow_mut() = Some(app));
    resize(hwnd, GetDpiForWindow(hwnd), None);
    with(|a| {
        a.apply();
        a.tray(NIM_ADD, "");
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

unsafe fn resize(hwnd: HWND, dpi: u32, at: Option<(i32, i32)>) {
    fit_window(hwnd, dpi, at, (view::WIDTH, view::HEIGHT), |scale| _ = with(|a| a.scale = scale));
}

fn fill(to: &mut [u16], text: &str) {
    let room = to.len() - 1; // chừa số 0 ở cuối
    to[..room].iter_mut().zip(text.encode_utf16()).for_each(|(t, c)| *t = c);
}

impl App {
    fn redraw(&self) {
        unsafe { _ = InvalidateRect(self.hwnd, None, false) };
    }

    fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() && !IsIconic(self.hwnd).as_bool() }
    }

    /// `alert` khác rỗng thì hiện thêm thông báo của Windows.
    fn tray(&self, what: NOTIFY_ICON_MESSAGE, alert: &str) {
        let place = self.model.settings.platform.name();
        let (icon, tip) = match self.model.phase {
            Phase::Off => (0, "Chưa phát".to_string()),
            Phase::Connecting => (0, format!("Đang nối tới {place}")),
            Phase::Live => (1, format!("Đang phát lên {place}")),
            Phase::Retrying => (2, "Mất kết nối, đang nối lại".into()),
            Phase::Failed => (2, "Không phát được".into()),
        };
        let mut d = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icons[icon],
            ..Default::default()
        };
        fill(&mut d.szTip, &tip);
        if !alert.is_empty() {
            d.uFlags |= NIF_INFO;
            fill(&mut d.szInfoTitle, &tip);
            fill(&mut d.szInfo, alert);
        }
        unsafe { _ = Shell_NotifyIconW(what, &d) };
    }

    /// Mỗi giây một lần. Chỉ vẽ lại khi có gì đổi và cửa sổ đang hiện.
    fn refresh(&mut self) {
        let before = self.model.clone();
        let sent = self.control.sent.load(Relaxed);
        self.model.rate = (sent - std::mem::replace(&mut self.sent, sent)) as f32 * 8.0 / 1e6;
        {
            let s = self.control.status();
            self.model.phase = s.phase;
            self.model.warning = if self.note.is_empty() { s.warning.clone() } else { self.note.clone() };
            self.model.seconds = s.since.map_or(0, |t: Instant| t.elapsed().as_secs());
        }
        if before.phase != self.model.phase {
            // Đang ẩn thì người dùng không thấy cửa sổ, nên phải báo khi buổi phát trục trặc.
            let trouble = matches!(self.model.phase, Phase::Retrying | Phase::Failed) && !self.visible();
            let alert = if trouble { self.model.warning.clone() } else { String::new() };
            self.tray(NIM_MODIFY, &alert);
        }
        if before != self.model && self.visible() {
            self.redraw();
        }
    }

    /// Âm thanh và con trỏ đổi ngay cả khi đang phát.
    fn apply(&self) {
        let (s, c) = (&self.model.settings, &self.control);
        c.sound.store(s.sound, Relaxed);
        c.mic.store(s.mic, Relaxed);
        c.cursor.store(s.cursor, Relaxed);
    }

    fn save(&self) {
        _ = std::fs::create_dir_all(system::data_folder(APP_NAME));
        _ = std::fs::write(settings_file(), self.model.settings.serialize(seal));
    }

    fn act(&mut self, action: Action) {
        let on = self.model.on();
        self.note.clear();
        let s = &mut self.model.settings;
        match action {
            Action::Power if on => self.control.stop(),
            Action::Power if s.key().is_empty() => return,
            Action::Power => {
                let (platform, key, screen) = (s.platform, s.key().to_string(), s.screen);
                self.control.go(Order { platform, key, screen, output: self.model.output() });
            }
            Action::GetKey => unsafe {
                ShellExecuteW(self.hwnd, w!("open"), &HSTRING::from(s.platform.page()), None, None, SW_SHOWNORMAL);
            },
            Action::Sound(v) => s.sound = v,
            Action::Mic(v) => s.mic = v,
            Action::Cursor(v) => s.cursor = v,
            _ if on => return, // các mục còn lại chỉ đổi được khi không phát
            Action::Platform(p) => s.platform = p,
            Action::PasteKey => match check_key(&paste(self.hwnd).unwrap_or_default(), s.platform) {
                Ok(key) => s.keys[s.platform as usize] = key,
                Err(why) => self.note = why,
            },
            Action::ForgetKey => s.keys[s.platform as usize].clear(),
            Action::Quality(i) => s.quality = i,
            Action::NextScreen => {
                self.model.screens = system::screens();
                s.screen = (s.screen + 1) % self.model.screens.len().max(1);
            }
        }
        // Lỗi của lần phát trước không còn đúng khi đã đổi gì đó.
        if self.model.phase == Phase::Failed && action != Action::Power && action != Action::GetKey {
            self.control.stop();
        }
        self.apply();
        self.save();
        self.refresh();
        self.redraw();
    }

    /// Ẩn xuống khay thì nhả phông chữ và trả RAM.
    fn hide(&mut self) {
        self.fonts = None;
        unsafe {
            _ = ShowWindow(self.hwnd, SW_HIDE);
            _ = EmptyWorkingSet(GetCurrentProcess());
        }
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
        if let Some(fonts) = &self.fonts {
            let (mut map, hits) = view::render(&self.model, fonts, self.scale);
            self.hits = hits;
            blit(dc, &mut map);
        }
        _ = EndPaint(self.hwnd, &ps);
    }
}

fn paste(hwnd: HWND) -> Option<String> {
    const UNICODE_TEXT: u32 = 13;
    unsafe {
        OpenClipboard(hwnd).ok()?;
        let text = GetClipboardData(UNICODE_TEXT).ok().and_then(|h| {
            let memory = HGLOBAL(h.0);
            let p = GlobalLock(memory) as *const u16;
            if p.is_null() {
                return None;
            }
            let all = std::slice::from_raw_parts(p, GlobalSize(memory) / 2);
            let end = all.iter().position(|&c| c == 0).unwrap_or(all.len());
            let text = String::from_utf16_lossy(&all[..end]);
            _ = GlobalUnlock(memory);
            Some(text)
        });
        _ = CloseClipboard();
        text
    }
}

unsafe fn tray_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let (on, ready, mic) = with(|a| (a.model.on(), !a.model.settings.key().is_empty(), a.model.settings.mic)).unwrap_or_default();
    _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, w!("Mở cửa sổ"));
    let usable = if on || ready { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, usable, MENU_POWER, if on { w!("Dừng phát") } else { w!("Bắt đầu phát") });
    _ = AppendMenuW(menu, if mic { MF_STRING | MF_CHECKED } else { MF_STRING }, MENU_MIC, w!("Micro"));
    _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, if on { w!("Dừng phát và thoát") } else { w!("Thoát") });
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
                if let Some(action) = a.at(l) {
                    a.act(action);
                }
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
            MENU_MIC => _ = with(|a| a.act(Action::Mic(!a.model.settings.mic))),
            MENU_EXIT => _ = DestroyWindow(hwnd),
            _ => {}
        },
        WM_DPICHANGED => {
            let r = *(l.0 as *const RECT);
            resize(hwnd, w.0 as u32 & 0xFFFF, Some((r.left, r.top)));
        }
        // Đang phát thì bấm X chỉ ẩn xuống khay.
        WM_CLOSE => match with(|a| a.model.on().then(|| a.hide())) {
            Some(None) => _ = DestroyWindow(hwnd),
            _ => {}
        },
        WM_DESTROY => {
            with(|a| {
                let on = a.model.on();
                a.save();
                a.tray(NIM_DELETE, "");
                a.control.stop();
                if on {
                    // Cho phần gửi kịp báo nền tảng là buổi phát đã xong.
                    std::thread::sleep(std::time::Duration::from_millis(700));
                }
            });
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}
