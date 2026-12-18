use super::ExtractedIcon;
use std::path::Path;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::{Receiver, Sender},
    Arc,
};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{HWND, MAX_PATH, SIZE};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::{
    ExtractIconExW, IShellItemImageFactory, IShellLinkW, SHCreateItemFromParsingName,
    SHGetFileInfoW, ShellLink, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SIIGBF_BIGGERSIZEOK,
    SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

// ============================================================================
// Win32 Shell Real App Icon Extraction (IShellItemImageFactory + .lnk resolver)
// ============================================================================

pub(super) fn run_loader_loop<F>(
    req_rx: Receiver<String>,
    res_tx: Sender<(String, Option<ExtractedIcon>)>,
    cpu_ref: Arc<AtomicU64>,
    on_ready: F,
) where
    F: Fn() + Send + 'static,
{
    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
    cpu_ref.store(crate::telemetry::current_thread_cpu_us(), Ordering::Relaxed);
    while let Ok(path) = req_rx.recv() {
        let icon = extract_icon_rgba_in_com(&path);
        let _ = res_tx.send((path, icon));
        cpu_ref.store(crate::telemetry::current_thread_cpu_us(), Ordering::Relaxed);
        on_ready();
    }
    if com_ok {
        unsafe { CoUninitialize() };
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Public entry point that balances COM initialization on the calling thread.
#[allow(dead_code)]
pub fn extract_icon_rgba(path: &str) -> Option<ExtractedIcon> {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
    let result = extract_icon_rgba_in_com(path);
    if com_ok {
        unsafe { CoUninitialize() };
    }
    result
}

fn extract_icon_rgba_in_com(path: &str) -> Option<ExtractedIcon> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }

    let is_shell_uri = trimmed.starts_with("shell:");
    let file_path = Path::new(trimmed);
    if !is_shell_uri && !file_path.exists() {
        return None;
    }

    // For .lnk shortcuts, resolve target & icon location first so we avoid the shortcut arrow overlay
    let is_lnk = file_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("lnk"))
        .unwrap_or(false);

    if is_lnk {
        if let Some((target_path, icon_loc, icon_idx)) = resolve_lnk(trimmed) {
            if !icon_loc.is_empty() && Path::new(&icon_loc).exists() {
                if icon_idx == 0 {
                    if let Some(img) = extract_via_shell_item(&icon_loc) {
                        return Some(img);
                    }
                }
                if let Some(img) = extract_via_extract_icon_ex(&icon_loc, icon_idx) {
                    return Some(img);
                }
            }
            if !target_path.is_empty() && Path::new(&target_path).exists() {
                if let Some(img) = extract_via_shell_item(&target_path) {
                    return Some(img);
                }
                if let Some(img) = extract_via_shgetfileinfo(&target_path) {
                    return Some(img);
                }
            }
        }
        // Fallback for UWP / Store app .lnk shortcuts (no direct file target):
        // IShellItemImageFactory with SIIGBF_ICONONLY fetches the clean Store app icon.
        if let Some(img) = extract_via_shell_item(trimmed) {
            return Some(img);
        }
        return extract_via_shgetfileinfo(trimmed);
    }

    // Normal .exe or other files
    if let Some(img) = extract_via_shell_item(trimmed) {
        return Some(img);
    }
    extract_via_shgetfileinfo(trimmed)
}

fn resolve_lnk(lnk_path: &str) -> Option<(String, String, i32)> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        let wide = to_wide(lnk_path);
        persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

        let mut target_buf = vec![0u16; MAX_PATH as usize * 2];
        let _ = link.GetPath(&mut target_buf, std::ptr::null_mut(), 0);
        let target = wide_buf_to_string(&target_buf);

        let mut icon_buf = vec![0u16; MAX_PATH as usize * 2];
        let mut icon_idx: i32 = 0;
        let _ = link.GetIconLocation(&mut icon_buf, &mut icon_idx);
        let icon_loc = wide_buf_to_string(&icon_buf);

        Some((target, icon_loc, icon_idx))
    }
}

fn extract_via_shell_item(path: &str) -> Option<ExtractedIcon> {
    unsafe {
        let wide = to_wide(path);
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let hbm = factory
            .GetImage(
                SIZE { cx: 64, cy: 64 },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        let result = hbitmap_to_rgba(hbm, true);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        result
    }
}

fn extract_via_extract_icon_ex(path: &str, index: i32) -> Option<ExtractedIcon> {
    unsafe {
        let wide = to_wide(path);
        let mut large_icon = HICON::default();
        let count = ExtractIconExW(PCWSTR(wide.as_ptr()), index, Some(&mut large_icon), None, 1);
        if count == 0 || large_icon.0.is_null() {
            return None;
        }
        let result = hicon_to_rgba(large_icon);
        let _ = DestroyIcon(large_icon);
        result
    }
}

fn extract_via_shgetfileinfo(path: &str) -> Option<ExtractedIcon> {
    unsafe {
        let wide = to_wide(path);
        let mut sfi = SHFILEINFOW::default();
        let ok = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || sfi.hIcon.0.is_null() {
            return None;
        }
        let result = hicon_to_rgba(sfi.hIcon);
        let _ = DestroyIcon(sfi.hIcon);
        result
    }
}

unsafe fn read_bitmap_bgra(hbm: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    let mut bmp = BITMAP::default();
    let got = GetObjectW(
        HGDIOBJ(hbm.0),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bmp as *mut BITMAP as *mut std::ffi::c_void),
    );
    if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
        return None;
    }

    let w = bmp.bmWidth as u32;
    let h = bmp.bmHeight as u32;
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bmp.bmWidth,
            biHeight: -bmp.bmHeight, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let hdc = GetDC(HWND::default());
    let scanlines = GetDIBits(
        hdc,
        hbm,
        0,
        h,
        Some(pixels.as_mut_ptr() as *mut std::ffi::c_void),
        &mut bmi,
        DIB_RGB_COLORS,
    );
    let _ = ReleaseDC(HWND::default(), hdc);
    if scanlines == 0 {
        return None;
    }
    Some((w, h, pixels))
}

unsafe fn hbitmap_to_rgba(hbm: HBITMAP, premultiplied: bool) -> Option<ExtractedIcon> {
    let (w, h, mut buf) = read_bitmap_bgra(hbm)?;
    let has_any_alpha = buf.as_chunks::<4>().0.iter().any(|px| px[3] != 0);

    // Detect if actually premultiplied (in premultiplied BGRA, no channel exceeds alpha)
    let is_premul = premultiplied
        && has_any_alpha
        && buf
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3]);

    for px in buf.as_chunks_mut::<4>().0 {
        let b = px[0];
        let g = px[1];
        let r = px[2];
        let a = if has_any_alpha { px[3] } else { 255 };
        if is_premul && a > 0 && a < 255 {
            let af = a as f32 / 255.0;
            px[0] = ((r as f32 / af).round().clamp(0.0, 255.0)) as u8;
            px[1] = ((g as f32 / af).round().clamp(0.0, 255.0)) as u8;
            px[2] = ((b as f32 / af).round().clamp(0.0, 255.0)) as u8;
            px[3] = a;
        } else {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = a;
        }
    }

    Some(ExtractedIcon {
        width: w,
        height: h,
        rgba: buf,
    })
}

unsafe fn hicon_to_rgba(hicon: HICON) -> Option<ExtractedIcon> {
    let mut info = ICONINFO::default();
    if GetIconInfo(hicon, &mut info).is_err() {
        return None;
    }

    let result = if !info.hbmColor.0.is_null() {
        if let Some((w, h, mut color)) = read_bitmap_bgra(info.hbmColor) {
            let has_alpha = color.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
            if !has_alpha && !info.hbmMask.0.is_null() {
                if let Some((mw, mh, mask)) = read_bitmap_bgra(info.hbmMask) {
                    if mw == w && mh == h {
                        for (cpx, mpx) in color
                            .as_chunks_mut::<4>()
                            .0
                            .iter_mut()
                            .zip(mask.as_chunks::<4>().0.iter())
                        {
                            let b = cpx[0];
                            let g = cpx[1];
                            let r = cpx[2];
                            // Mask bit 0 = opaque, non-zero = transparent
                            let a = if mpx[0] == 0 && mpx[1] == 0 && mpx[2] == 0 {
                                255
                            } else {
                                0
                            };
                            cpx[0] = r;
                            cpx[1] = g;
                            cpx[2] = b;
                            cpx[3] = a;
                        }
                    }
                }
            } else {
                for px in color.as_chunks_mut::<4>().0 {
                    let b = px[0];
                    let r = px[2];
                    px[0] = r;
                    px[2] = b;
                }
            }
            Some(ExtractedIcon {
                width: w,
                height: h,
                rgba: color,
            })
        } else {
            None
        }
    } else {
        None
    };

    if !info.hbmColor.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
    }
    if !info.hbmMask.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
    }
    result
}
