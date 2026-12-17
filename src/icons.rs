use crate::config::DockEdge;
use eframe::egui::{Color32, Painter, Pos2, Stroke};
use std::f32::consts::TAU;
use std::path::Path;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::{self, Receiver, Sender},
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

const ICON_STROKE: f32 = 1.5;

/// Crisp 1.5px stroke cog wheel (Settings) icon — zero icon fonts, zero bloat
pub fn draw_cog(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let stroke = Stroke::new(ICON_STROKE, color);
    painter.circle_stroke(center, radius * 0.36, stroke);
    painter.circle_stroke(center, radius * 0.72, stroke);
    for i in 0..8 {
        let angle = (i as f32) * (TAU / 8.0);
        let dir = Pos2::new(angle.cos(), angle.sin());
        let p0 = Pos2::new(
            center.x + dir.x * radius * 0.70,
            center.y + dir.y * radius * 0.70,
        );
        let p1 = Pos2::new(
            center.x + dir.x * radius * 1.04,
            center.y + dir.y * radius * 1.04,
        );
        painter.line_segment([p0, p1], stroke);
    }
}

/// Crisp angled push-pin icon (filled head when pinned)
pub fn draw_pushpin(painter: &Painter, center: Pos2, size: f32, color: Color32, pinned: bool) {
    let s = size * 0.5;
    let stroke = Stroke::new(ICON_STROKE, color);
    let head_a = Pos2::new(center.x + s * 0.15, center.y - s * 0.85);
    let head_b = Pos2::new(center.x + s * 0.85, center.y - s * 0.15);
    let collar_a = Pos2::new(center.x - s * 0.35, center.y - s * 0.15);
    let collar_b = Pos2::new(center.x + s * 0.15, center.y + s * 0.35);
    let mid_collar = Pos2::new(
        (collar_a.x + collar_b.x) * 0.5,
        (collar_a.y + collar_b.y) * 0.5,
    );
    let tip = Pos2::new(center.x - s * 0.82, center.y + s * 0.82);

    if pinned {
        painter.add(eframe::egui::Shape::convex_polygon(
            vec![head_a, head_b, collar_b, collar_a],
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 70),
            stroke,
        ));
    } else {
        painter.line_segment([head_a, head_b], stroke);
        painter.line_segment([head_a, collar_a], stroke);
        painter.line_segment([head_b, collar_b], stroke);
        painter.line_segment([collar_a, collar_b], stroke);
    }
    painter.line_segment([mid_collar, tip], stroke);
}

/// Crisp close 'X' vector icon
pub fn draw_close(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.36;
    let stroke = Stroke::new(ICON_STROKE, color);
    painter.line_segment(
        [
            Pos2::new(center.x - r, center.y - r),
            Pos2::new(center.x + r, center.y + r),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x + r, center.y - r),
            Pos2::new(center.x - r, center.y + r),
        ],
        stroke,
    );
}

/// Crisp left-pointing back arrow vector icon
pub fn draw_back_arrow(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.40;
    let stroke = Stroke::new(ICON_STROKE, color);
    let left = Pos2::new(center.x - r, center.y);
    let right = Pos2::new(center.x + r, center.y);
    painter.line_segment([left, right], stroke);
    painter.line_segment(
        [left, Pos2::new(center.x - r * 0.1, center.y - r * 0.72)],
        stroke,
    );
    painter.line_segment(
        [left, Pos2::new(center.x - r * 0.1, center.y + r * 0.72)],
        stroke,
    );
}

/// Crisp collapse chevron pointing toward the docked edge
pub fn draw_collapse_chevron(
    painter: &Painter,
    center: Pos2,
    size: f32,
    edge: DockEdge,
    color: Color32,
) {
    let r = size * 0.34;
    let stroke = Stroke::new(ICON_STROKE, color);
    let (a, mid, b) = match edge {
        DockEdge::Top => (
            Pos2::new(center.x - r, center.y + r * 0.45),
            Pos2::new(center.x, center.y - r * 0.55),
            Pos2::new(center.x + r, center.y + r * 0.45),
        ),
        DockEdge::Bottom => (
            Pos2::new(center.x - r, center.y - r * 0.45),
            Pos2::new(center.x, center.y + r * 0.55),
            Pos2::new(center.x + r, center.y - r * 0.45),
        ),
        DockEdge::Left => (
            Pos2::new(center.x + r * 0.45, center.y - r),
            Pos2::new(center.x - r * 0.55, center.y),
            Pos2::new(center.x + r * 0.45, center.y + r),
        ),
        DockEdge::Right => (
            Pos2::new(center.x - r * 0.45, center.y - r),
            Pos2::new(center.x + r * 0.55, center.y),
            Pos2::new(center.x - r * 0.45, center.y + r),
        ),
    };
    painter.line_segment([a, mid], stroke);
    painter.line_segment([mid, b], stroke);
}

/// Crisp vector '+' icon for Quick Launch
pub fn draw_plus(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.38;
    let stroke = Stroke::new(ICON_STROKE, color);
    painter.line_segment(
        [
            Pos2::new(center.x - r, center.y),
            Pos2::new(center.x + r, center.y),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - r),
            Pos2::new(center.x, center.y + r),
        ],
        stroke,
    );
}

/// Tiny vector down arrow icon for Network Down chip
pub fn draw_arrow_down(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.42;
    let stroke = Stroke::new(1.3_f32, color);
    let top = Pos2::new(center.x, center.y - r);
    let bot = Pos2::new(center.x, center.y + r);
    painter.line_segment([top, bot], stroke);
    painter.line_segment(
        [bot, Pos2::new(center.x - r * 0.65, center.y + r * 0.25)],
        stroke,
    );
    painter.line_segment(
        [bot, Pos2::new(center.x + r * 0.65, center.y + r * 0.25)],
        stroke,
    );
}

/// Tiny vector up arrow icon for Network Up chip
pub fn draw_arrow_up(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.42;
    let stroke = Stroke::new(1.3_f32, color);
    let top = Pos2::new(center.x, center.y - r);
    let bot = Pos2::new(center.x, center.y + r);
    painter.line_segment([bot, top], stroke);
    painter.line_segment(
        [top, Pos2::new(center.x - r * 0.65, center.y - r * 0.25)],
        stroke,
    );
    painter.line_segment(
        [top, Pos2::new(center.x + r * 0.65, center.y - r * 0.25)],
        stroke,
    );
}

/// Tiny vector clock icon for Uptime chip
pub fn draw_clock(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.45;
    let stroke = Stroke::new(1.25_f32, color);
    painter.circle_stroke(center, r, stroke);
    painter.line_segment([center, Pos2::new(center.x, center.y - r * 0.55)], stroke);
    painter.line_segment(
        [center, Pos2::new(center.x + r * 0.45, center.y + r * 0.15)],
        stroke,
    );
}

// ============================================================================
// Win32 Shell Real App Icon Extraction (IShellItemImageFactory + .lnk resolver)
// ============================================================================

#[derive(Clone, Debug)]
pub struct ExtractedIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Background COM-initialized worker thread for non-blocking app icon extraction
pub struct IconLoader {
    req_tx: Sender<String>,
    res_rx: Receiver<(String, Option<ExtractedIcon>)>,
    pub thread_cpu_us: Arc<AtomicU64>,
}

impl IconLoader {
    pub fn spawn<F>(on_ready: F) -> Self
    where
        F: Fn() + Send + 'static,
    {
        let (req_tx, req_rx) = mpsc::channel::<String>();
        let (res_tx, res_rx) = mpsc::channel::<(String, Option<ExtractedIcon>)>();
        let thread_cpu_us = Arc::new(AtomicU64::new(0));
        let cpu_ref = thread_cpu_us.clone();

        std::thread::spawn(move || {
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
        });

        Self {
            req_tx,
            res_rx,
            thread_cpu_us,
        }
    }

    pub fn request(&self, path: String) {
        let _ = self.req_tx.send(path);
    }

    pub fn poll(&self) -> Vec<(String, Option<ExtractedIcon>)> {
        let mut out = Vec::new();
        while let Ok(item) = self.res_rx.try_recv() {
            out.push(item);
        }
        out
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
