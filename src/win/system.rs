//! Thông tin máy: màn hình và thư mục.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use windows::core::{w, PWSTR};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Shell::*;

fn wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

/// Kích thước từng màn hình, cùng thứ tự với `screen::outputs`.
pub fn screens() -> Vec<(u32, u32)> {
    let native = native_sizes();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return vec![] };
    let sizes = super::screen::outputs(&factory).into_iter().filter_map(|(_, o)| unsafe { o.GetDesc() }.ok()).map(|d| {
        let r = d.DesktopCoordinates;
        let now = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
        let size = native.get(&wide(&d.DeviceName)).copied().unwrap_or(now);
        // Màn hình xoay dọc: độ phân giải gốc của tấm nền vẫn là chiều ngang.
        if (now.0 < now.1) != (size.0 < size.1) { (size.1, size.0) } else { size }
    });
    sizes.collect()
}

/// Độ phân giải thật của tấm nền, kể cả khi desktop hoặc game đang để 4:3.
fn native_sizes() -> HashMap<String, (u32, u32)> {
    let mut map = HashMap::new();
    unsafe {
        let (mut np, mut nm) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
            return map;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return map;
        }
        for p in &paths[..np as usize] {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: std::mem::size_of_val(&source) as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            let mut target = DISPLAYCONFIG_TARGET_PREFERRED_MODE::default();
            target.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE,
                size: std::mem::size_of_val(&target) as u32,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut source.header) == 0
                && DisplayConfigGetDeviceInfo(&mut target.header) == 0
                && target.width >= 640
                && target.height >= 480
            {
                map.insert(wide(&source.viewGdiDeviceName), (target.width, target.height));
            }
        }
    }
    map
}

fn known_folder(id: &windows::core::GUID) -> Option<String> {
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// Thư mục lưu cài đặt của từng app.
pub fn data_folder(app: &str) -> String {
    known_folder(&FOLDERID_LocalAppData).unwrap_or_else(|| ".".into()) + "\\" + app
}

/// Trả về cho máy những trang RAM mà app không còn dùng tới. Trang nào còn cần thì Windows tự đưa lại ngay.
pub fn trim_memory() {
    unsafe { _ = EmptyWorkingSet(GetCurrentProcess()) };
}

/// Windows đang để app nền sáng hay tối.
pub fn light_mode() -> bool {
    let (mut value, mut size) = (0u32, 4u32);
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD, None, Some(&mut value as *mut u32 as _), Some(&mut size),
        ) == ERROR_SUCCESS && value == 1
    }
}

/// Tên dễ hiểu và địa chỉ của từng card mạng đang nối. Card đi ra Internet đứng đầu; card ảo của máy ảo bị bỏ qua.
pub fn addresses() -> Vec<(&'static str, Ipv4Addr)> {
    const ETHERNET: u32 = 6;
    const WIFI: u32 = 71;
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16u32 << 10;
    let mut buffer = vec![];
    for _ in 0..3 {
        buffer = vec![0u64; size as usize / 8 + 1]; // u64 để đúng căn lề của cấu trúc
        let code = unsafe { GetAdaptersAddresses(AF_INET.0 as u32, flags, None, Some(buffer.as_mut_ptr() as _), &mut size) };
        if code == ERROR_SUCCESS.0 {
            break;
        }
        buffer.clear();
        if code != ERROR_BUFFER_OVERFLOW.0 {
            break;
        }
    }
    let mut all = vec![];
    let mut next = if buffer.is_empty() { std::ptr::null() } else { buffer.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH };
    while let Some(a) = unsafe { next.as_ref() } {
        next = a.Next;
        let about = unsafe { a.Description.to_string() }.unwrap_or_default().to_lowercase();
        let made_up = ["virtual", "vmware", "hyper-v", "vpn", "tap-", "wintun"].iter().any(|n| about.contains(n));
        if a.OperStatus != IfOperStatusUp || made_up || ![ETHERNET, WIFI].contains(&a.IfType) {
            continue;
        }
        let has_gateway = !a.FirstGatewayAddress.is_null();
        let name = match (a.IfType, has_gateway) {
            (WIFI, _) => "Wi-Fi",
            (_, true) => "Dây LAN",
            _ => "Cáp nối thẳng",
        };
        let mut unicast = a.FirstUnicastAddress;
        while let Some(u) = unsafe { unicast.as_ref() } {
            unicast = u.Next;
            if let Some(s) = unsafe { (u.Address.lpSockaddr as *const SOCKADDR_IN).as_ref() }.filter(|s| s.sin_family == AF_INET) {
                all.push((name, Ipv4Addr::from(u32::from_be(unsafe { s.sin_addr.S_un.S_addr }))));
            }
        }
    }
    let main = crate::server::local_ip();
    if let Some(ip) = main.filter(|ip| all.iter().all(|a| a.1 != *ip)) {
        all.push(("Mạng", ip));
    }
    all.sort_by_key(|a| Some(a.1) != main);
    all
}
