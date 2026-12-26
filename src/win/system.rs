//! Thông tin máy: màn hình và thư mục.

use std::collections::HashMap;
use windows::core::PWSTR;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Com::CoTaskMemFree;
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
