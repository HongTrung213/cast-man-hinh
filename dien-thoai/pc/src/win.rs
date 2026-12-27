//! Phần chỉ có trên Windows: nghe Bluetooth, khay hệ thống, mở cửa sổ app.

use crate::core::{Core, Host};
use crate::link::{Pipe, Reader, Writer};
use crate::store::Store;
use crate::web::{self, Web};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use windows::core::{w, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Devices::Bluetooth::*;
use windows::Win32::Foundation::*;
use windows::Win32::Networking::WinSock::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::WindowsProgramming::GetComputerNameW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const TITLE: PCWSTR = w!("Điện thoại lên máy tính");
const CLASS: PCWSTR = w!("DienThoaiLenMayWindow");
/// Cùng mã với app Android.
const SERVICE: GUID = GUID::from_u128(0x6f1d3c52_8a47_4e0b_9c1e_2b7d5a90e314);
const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW: u32 = WM_APP + 2;
const MENU_SHOW: usize = 1;
const MENU_FOLDER: usize = 2;
const MENU_EXIT: usize = 3;

static CORE: OnceLock<Arc<Core>> = OnceLock::new();
static DESK: OnceLock<Desk> = OnceLock::new();

struct Desk {
    address: String,
    data: PathBuf,
    browser: Mutex<Option<std::process::Child>>,
}

fn shell(verb: PCWSTR, what: &str, args: Option<&str>) {
    let (what, args) = (HSTRING::from(what), args.map(HSTRING::from));
    unsafe { ShellExecuteW(None, verb, &what, args.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())), None, SW_SHOWNORMAL) };
}

fn browser() -> Option<PathBuf> {
    let roots = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].iter().filter_map(|v| std::env::var(v).ok()).collect::<Vec<_>>();
    [r"Microsoft\Edge\Application\msedge.exe", r"Google\Chrome\Application\chrome.exe"]
        .iter()
        .flat_map(|e| roots.iter().map(move |r| Path::new(r).join(e)))
        .find(|p| p.exists())
}

/// Cửa sổ của trình duyệt đang hiện trang của app.
fn page_window() -> Option<HWND> {
    unsafe extern "system" fn look(h: HWND, found: LPARAM) -> BOOL {
        let (mut title, mut class) = ([0u16; 128], [0u16; 64]);
        let n = GetWindowTextW(h, &mut title) as usize;
        let c = GetClassNameW(h, &mut class) as usize;
        let ours = String::from_utf16_lossy(&title[..n]).starts_with(&TITLE.to_string().unwrap());
        if ours && String::from_utf16_lossy(&class[..c]).starts_with("Chrome_WidgetWin") && IsWindowVisible(h).as_bool() {
            *(found.0 as *mut HWND) = h;
            return FALSE;
        }
        TRUE
    }
    let mut h = HWND::default();
    unsafe { _ = EnumWindows(Some(look), LPARAM(&mut h as *mut _ as isize)) };
    (!h.is_invalid()).then_some(h)
}

impl Desk {
    fn window(&self) {
        // Khóa giữ suốt lúc mở, để hai lời gọi sát nhau không mở hai cửa sổ.
        let mut child = self.browser.lock().unwrap();
        if let Some(h) = page_window() {
            unsafe {
                if IsIconic(h).as_bool() {
                    _ = ShowWindow(h, SW_RESTORE);
                }
                _ = SetForegroundWindow(h);
            }
            return;
        }
        let Some(exe) = browser() else { return shell(w!("open"), &self.address, None) };
        // Hồ sơ riêng: không lẫn với trình duyệt đang dùng, và cho phép tiếng phát ngay.
        let started = Command::new(exe)
            .arg(format!("--app={}", self.address))
            .arg(format!("--user-data-dir={}", self.data.join("cua-so").display()))
            .args(["--no-first-run", "--no-default-browser-check", "--disable-extensions", "--disable-sync"])
            .args(["--autoplay-policy=no-user-gesture-required", "--window-size=1040,760"])
            .spawn();
        *child = started.ok();
        for _ in 0..40 {
            if child.is_none() || page_window().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

struct Os;

impl Host for Os {
    fn show(&self) {
        std::thread::spawn(|| DESK.get().map(Desk::window));
    }
    fn open(&self, path: &Path) {
        shell(w!("open"), &path.to_string_lossy(), None);
    }
    fn reveal(&self, path: &Path) {
        shell(w!("open"), "explorer.exe", Some(&format!("/select,\"{}\"", path.display())));
    }
    fn recycle(&self, path: &Path) -> bool {
        let from: Vec<u16> = path.to_string_lossy().encode_utf16().chain([0, 0]).collect();
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: PCWSTR(from.as_ptr()),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16,
            ..Default::default()
        };
        unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
    }
    fn bluetooth_settings(&self) {
        shell(w!("open"), "ms-settings:bluetooth", None);
    }
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(Into::into)
    }
}

fn computer_name() -> String {
    let mut b = [0u16; 64];
    let mut n = b.len() as u32;
    unsafe { GetComputerNameW(PWSTR(b.as_mut_ptr()), &mut n) }.map_or("Máy tính".into(), |_| String::from_utf16_lossy(&b[..n as usize]))
}

// ---- Bluetooth ----

/// Socket Bluetooth, đóng đúng một lần. Đóng từ luồng khác sẽ đánh thức `recv` đang chờ, điều mà
/// `shutdown` không bảo đảm với RFCOMM.
struct Radio(SOCKET, AtomicBool);

impl Radio {
    fn close(&self) {
        if !self.1.swap(true, Relaxed) {
            unsafe {
                shutdown(self.0, SD_BOTH);
                closesocket(self.0);
            }
        }
    }
    fn open(&self) -> Result<SOCKET> {
        if self.1.load(Relaxed) { Err(ErrorKind::NotConnected.into()) } else { Ok(self.0) }
    }
}

impl Drop for Radio {
    fn drop(&mut self) {
        self.close();
    }
}

fn failed() -> Error {
    Error::from_raw_os_error(unsafe { WSAGetLastError() }.0)
}

struct Half(Arc<Radio>);

impl Read for Half {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        let n = unsafe { recv(self.0.open()?, buf, SEND_RECV_FLAGS(0)) };
        if n < 0 { Err(failed()) } else { Ok(n as usize) }
    }
}

impl Write for Half {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        let n = unsafe { send(self.0.open()?, buf, SEND_RECV_FLAGS(0)) };
        if n < 0 { Err(failed()) } else { Ok(n as usize) }
    }
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

fn has_radio() -> bool {
    let p = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: std::mem::size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
    let mut radio = HANDLE::default();
    unsafe {
        let Ok(find) = BluetoothFindFirstRadio(&p, &mut radio) else { return false };
        _ = BluetoothFindRadioClose(find);
        _ = CloseHandle(radio);
    }
    true
}

/// Mở cổng RFCOMM và khai báo dịch vụ để điện thoại tìm thấy theo mã `SERVICE`.
fn listen() -> Result<Radio> {
    unsafe {
        let s = Radio(socket(AF_BTH as i32, SOCK_STREAM, BTHPROTO_RFCOMM as i32).map_err(|_| failed())?, AtomicBool::new(false));
        // Bắt buộc đã ghép đôi và mã hóa ở tầng Bluetooth.
        for option in [SO_BTH_AUTHENTICATE, SO_BTH_ENCRYPT] {
            if setsockopt(s.0, SOL_RFCOMM as i32, option as i32, Some(&1u32.to_ne_bytes())) != 0 {
                return Err(failed());
            }
        }
        let mut at = SOCKADDR_BTH { addressFamily: AF_BTH, port: u32::MAX /* BT_PORT_ANY */, ..Default::default() };
        let mut size = std::mem::size_of::<SOCKADDR_BTH>() as i32;
        if bind(s.0, &at as *const _ as *const SOCKADDR, size) != 0
            || getsockname(s.0, &mut at as *mut _ as *mut SOCKADDR, &mut size) != 0
            || windows::Win32::Networking::WinSock::listen(s.0, 4) != 0
        {
            return Err(failed());
        }
        let mut service = SERVICE;
        let mut name: Vec<u16> = "Dien thoai len may".encode_utf16().chain([0]).collect();
        let mut place = CSADDR_INFO {
            LocalAddr: SOCKET_ADDRESS { lpSockaddr: &mut at as *mut _ as *mut SOCKADDR, iSockaddrLength: size },
            iSocketType: SOCK_STREAM.0,
            iProtocol: BTHPROTO_RFCOMM as i32,
            ..Default::default()
        };
        let query = WSAQUERYSETW {
            dwSize: std::mem::size_of::<WSAQUERYSETW>() as u32,
            lpszServiceInstanceName: PWSTR(name.as_mut_ptr()),
            lpServiceClassId: &mut service,
            dwNameSpace: NS_BTH,
            dwNumberOfCsAddrs: 1,
            lpcsaBuffer: &mut place,
            ..Default::default()
        };
        if WSASetServiceW(&query, RNRSERVICE_REGISTER, 0) != 0 {
            return Err(failed());
        }
        Ok(s)
    }
}

fn accept_one(l: &Radio) -> Result<(Pipe, String)> {
    unsafe {
        let mut from = SOCKADDR_BTH::default();
        let mut size = std::mem::size_of::<SOCKADDR_BTH>() as i32;
        let s = accept(l.0, Some(&mut from as *mut _ as *mut SOCKADDR), Some(&mut size)).map_err(|_| failed())?;
        let s = Arc::new(Radio(s, AtomicBool::new(false)));
        let address = from.btAddr;
        let held = s.clone();
        let pipe = Pipe {
            reader: Reader { from: Box::new(std::io::BufReader::with_capacity(16 << 10, Half(s.clone()))), cipher: None },
            writer: Writer { to: Box::new(Half(s)), cipher: None },
            close: Box::new(move || held.close()),
        };
        Ok((pipe, format!("{address:012x}")))
    }
}

/// Chờ có khách tối đa hai giây. Err khi socket hỏng, ví dụ vừa tắt Bluetooth.
fn waiting(l: &Radio) -> Result<bool> {
    let mut set = FD_SET { fd_count: 1, ..Default::default() };
    set.fd_array[0] = l.0;
    let limit = TIMEVAL { tv_sec: 2, tv_usec: 0 };
    match unsafe { select(0, Some(&mut set), None, None, Some(&limit)) } {
        0 => Ok(false),
        n if n > 0 => Ok(true),
        _ => Err(failed()),
    }
}

fn bluetooth(core: Arc<Core>) {
    loop {
        if !has_radio() {
            core.set_bluetooth("off");
            std::thread::sleep(Duration::from_secs(3));
            continue;
        }
        let Ok(l) = listen() else {
            core.set_bluetooth("error");
            std::thread::sleep(Duration::from_secs(5));
            continue;
        };
        core.set_bluetooth("on");
        loop {
            match waiting(&l) {
                Ok(true) => {
                    let Ok((pipe, address)) = accept_one(&l) else { break };
                    let core = core.clone();
                    std::thread::spawn(move || _ = core.bluetooth(pipe, address));
                }
                Ok(false) if has_radio() => {}
                _ => break,
            }
        }
    }
}

// ---- Khay ----

fn dot_icon(rgb: u32) -> HICON {
    const N: i32 = 32;
    let mut px = vec![0u8; (N * N * 4) as usize];
    for y in 0..N {
        for x in 0..N {
            // Hình chiếc điện thoại: khung bo góc, màn hình tối.
            let inside = |l: i32, t: i32, r: i32, b: i32| x >= l && x < r && y >= t && y < b;
            let corner = [(8, 2), (23, 2), (8, 29), (23, 29)].contains(&(x, y));
            let i = ((y * N + x) * 4) as usize;
            let c = if inside(11, 5, 21, 24) { 0x101317 } else { rgb };
            px[i..i + 3].copy_from_slice(&c.to_le_bytes()[..3]);
            px[i + 3] = if inside(8, 2, 24, 30) && !corner { 255 } else { 0 };
        }
    }
    let mask = [0u8; (N * N / 8) as usize];
    unsafe { CreateIcon(None, N, N, 1, 32, mask.as_ptr(), px.as_ptr()).unwrap_or_default() }
}

unsafe fn tray(hwnd: HWND, what: NOTIFY_ICON_MESSAGE) {
    static ICON: OnceLock<isize> = OnceLock::new();
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: HICON(*ICON.get_or_init(|| dot_icon(0x4CC38A).0 as isize) as _),
        ..Default::default()
    };
    for (to, from) in d.szTip.iter_mut().zip(TITLE.as_wide()) {
        *to = *from;
    }
    _ = Shell_NotifyIconW(what, &d);
}

fn show() {
    if let Some(c) = CORE.get() {
        c.host.show();
    }
}

unsafe fn menu(hwnd: HWND) {
    let Ok(m) = CreatePopupMenu() else { return };
    _ = AppendMenuW(m, MF_STRING, MENU_SHOW, w!("Mở cửa sổ"));
    _ = AppendMenuW(m, MF_STRING, MENU_FOLDER, w!("Mở thư mục nhận tệp"));
    _ = AppendMenuW(m, MF_STRING, MENU_EXIT, w!("Thoát"));
    let mut p = POINT::default();
    _ = GetCursorPos(&mut p);
    _ = SetForegroundWindow(hwnd);
    _ = TrackPopupMenu(m, TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, None);
    _ = DestroyMenu(m);
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    static RESTARTED: OnceLock<u32> = OnceLock::new();
    match msg {
        WM_TRAY if l.0 as u32 == WM_LBUTTONUP => show(),
        WM_TRAY if l.0 as u32 == WM_RBUTTONUP => menu(hwnd),
        WM_SHOW => show(),
        WM_COMMAND => match w.0 & 0xFFFF {
            MENU_SHOW => show(),
            MENU_FOLDER => {
                if let Some(c) = CORE.get() {
                    _ = std::fs::create_dir_all(&c.folder);
                    c.host.open(&c.folder);
                }
            }
            MENU_EXIT => _ = DestroyWindow(hwnd),
            _ => {}
        },
        WM_DESTROY => {
            tray(hwnd, NIM_DELETE);
            if let Some(h) = page_window() {
                _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            PostQuitMessage(0);
        }
        // Explorer khởi động lại thì đặt lại biểu tượng.
        _ if msg == *RESTARTED.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated"))) => tray(hwnd, NIM_ADD),
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}

pub fn main() {
    // `--test`: kiểm tra phần Windows mà không mở cửa sổ, ghi kết quả ra bao-cao-thu.txt.
    let test = std::env::args().nth(1).as_deref() == Some("--test");
    unsafe {
        let _single = CreateMutexW(None, false, w!("DienThoaiLenMay_SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS && !test {
            if let Ok(h) = FindWindowW(CLASS, None) {
                _ = AllowSetForegroundWindow(ASFW_ANY);
                _ = PostMessageW(h, WM_SHOW, WPARAM(0), LPARAM(0));
            }
            return;
        }
        if let Err(why) = run(test) {
            if test {
                _ = std::fs::write("bao-cao-thu.txt", format!("Lỗi: {why}"));
                std::process::exit(1);
            }
            MessageBoxW(None, &HSTRING::from(format!("Không mở được app: {why}")), TITLE, MB_ICONERROR);
        }
    }
}

unsafe fn run(test: bool) -> Result<()> {
    let mut data = WSADATA::default();
    if WSAStartup(0x0202, &mut data) != 0 {
        return Err(Error::other("Windows không cho dùng mạng"));
    }
    let instance: HINSTANCE = GetModuleHandleW(None)?.into();
    let data = known_folder(&FOLDERID_LocalAppData).unwrap_or_else(|| ".".into()).join("DienThoaiLenMay");
    let folder = known_folder(&FOLDERID_Downloads).unwrap_or_else(|| ".".into()).join("Từ điện thoại");
    let (web, listener) = Web::listen()?;
    _ = DESK.set(Desk { address: web.address(), data: data.clone(), browser: Mutex::new(None) });
    let core = Core::start(Store::load(data), folder, computer_name(), Box::new(Os));
    _ = CORE.set(core.clone());
    let (for_web, address) = (core.clone(), web.address());
    std::thread::spawn(move || web::serve(for_web, listener, &web));
    if test {
        let radio = has_radio();
        let service = listen().map(|_| "nghe được".to_string()).unwrap_or_else(|e| e.to_string());
        core.host.show();
        std::thread::sleep(Duration::from_secs(8));
        let windows = core.view.count();
        let report = format!("Trang {address}\nBluetooth: {radio}, {service}\nCửa sổ đang mở: {windows}, thấy tiêu đề: {}\n", page_window().is_some());
        if let Some(h) = page_window() {
            _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return std::fs::write("bao-cao-thu.txt", report);
    }
    std::thread::spawn(move || bluetooth(core));
    RegisterClassExW(&WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: CLASS,
        ..Default::default()
    });
    // Cửa sổ ẩn, chỉ để nhận thông điệp của khay.
    let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, TITLE, WS_OVERLAPPED, 0, 0, 0, 0, None, None, instance, None)?;
    tray(hwnd, NIM_ADD);
    show();
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    Ok(())
}
