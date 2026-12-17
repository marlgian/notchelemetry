use eframe::egui::{Pos2, Rect};
use std::sync::{
    atomic::{AtomicBool, AtomicIsize, Ordering},
    Arc, OnceLock,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, PostMessageW, PostQuitMessage, RegisterClassExW, TranslateMessage,
    MONITORINFOF_PRIMARY, MSG, SM_CXSCREEN, SM_CYSCREEN, SPI_SETWORKAREA, WM_CLOSE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_SETTINGCHANGE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// Metadata for a connected display monitor in physical virtual-screen coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    /// Stable Windows device identifier (e.g. `\\.\DISPLAY1`).
    pub id: String,
    /// Short user-facing label (e.g. `Display 1` or `Display 2`).
    pub short_label: String,
    pub is_primary: bool,
    /// `[left, top, right, bottom]` work area (excludes taskbar) in physical virtual-screen pixels.
    pub work_px: [i32; 4],
    /// `[left, top, right, bottom]` full monitor bounds in physical virtual-screen pixels.
    pub bounds_px: [i32; 4],
    /// Effective DPI scale factor for this monitor (`dpi / 96.0`, e.g. `1.0`, `1.25`, `1.5`).
    pub scale: f32,
}

impl MonitorInfo {
    /// Convert this monitor's physical work area into logical coordinates divided by `ppp`.
    /// Passing the window's current `ctx.pixels_per_point()` ensures `winit` / `eframe`
    /// `OuterPosition` and `InnerSize` map back to the exact physical pixels.
    pub fn work_rect_for_ppp(&self, ppp: f32) -> Rect {
        let s = ppp.max(0.5);
        Rect::from_min_max(
            Pos2::new(self.work_px[0] as f32 / s, self.work_px[1] as f32 / s),
            Pos2::new(self.work_px[2] as f32 / s, self.work_px[3] as f32 / s),
        )
    }

    pub fn contains_physical_point(&self, x: i32, y: i32) -> bool {
        x >= self.bounds_px[0]
            && x < self.bounds_px[2]
            && y >= self.bounds_px[1]
            && y < self.bounds_px[3]
    }
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

unsafe extern "system" fn enum_monitor_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _lprc: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let out = &mut *(data.0 as *mut Vec<MonitorInfo>);
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut MONITORINFO).as_bool() {
        let rc_w = info.monitorInfo.rcWork;
        let rc_m = info.monitorInfo.rcMonitor;
        if rc_w.right > rc_w.left && rc_w.bottom > rc_w.top {
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let scale = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                && dpi_x >= 48
            {
                dpi_x as f32 / 96.0
            } else {
                1.0
            };
            let id = wide_buf_to_string(&info.szDevice);
            let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
            out.push(MonitorInfo {
                id,
                short_label: String::new(),
                is_primary,
                work_px: [rc_w.left, rc_w.top, rc_w.right, rc_w.bottom],
                bounds_px: [rc_m.left, rc_m.top, rc_m.right, rc_m.bottom],
                scale,
            });
        }
    }
    BOOL(1)
}

/// Enumerate all connected display monitors (primary first, then left-to-right, top-to-bottom).
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut list: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let ptr = &mut list as *mut Vec<MonitorInfo> as isize;
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(enum_monitor_proc), LPARAM(ptr));
    }

    if list.is_empty() {
        let w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(640);
        let h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(480);
        list.push(MonitorInfo {
            id: r"\\.\DISPLAY1".to_owned(),
            short_label: "Display 1".to_owned(),
            is_primary: true,
            work_px: [0, 0, w, h],
            bounds_px: [0, 0, w, h],
            scale: 1.0,
        });
        return list;
    }

    list.sort_by(|a, b| {
        b.is_primary
            .cmp(&a.is_primary)
            .then_with(|| a.bounds_px[0].cmp(&b.bounds_px[0]))
            .then_with(|| a.bounds_px[1].cmp(&b.bounds_px[1]))
            .then_with(|| a.id.cmp(&b.id))
    });

    for (i, m) in list.iter_mut().enumerate() {
        if m.id.is_empty() {
            m.id = format!(r"\\.\DISPLAY{}", i + 1);
        }
        m.short_label = if m.is_primary {
            format!("{}*", i + 1)
        } else {
            format!("{}", i + 1)
        };
    }

    list
}

pub fn primary_monitor(monitors: &[MonitorInfo]) -> &MonitorInfo {
    monitors
        .iter()
        .find(|m| m.is_primary)
        .unwrap_or(&monitors[0])
}

/// Resolve a saved monitor id, falling back to the primary monitor if disconnected.
pub fn resolve_monitor<'a>(monitors: &'a [MonitorInfo], saved_id: Option<&str>) -> &'a MonitorInfo {
    if let Some(id) = saved_id {
        if let Some(found) = monitors.iter().find(|m| m.id == id) {
            return found;
        }
    }
    primary_monitor(monitors)
}

/// Find the monitor containing the given physical virtual-screen point.
pub fn monitor_containing_point_px(monitors: &[MonitorInfo], x: i32, y: i32) -> Option<usize> {
    monitors
        .iter()
        .position(|m| m.contains_physical_point(x, y))
}

// ============================================================================
// Zero-CPU Display Change Watcher (hidden top-level WS_POPUP + GetMessageW)
// ============================================================================

struct WatcherCallback {
    changed: Arc<AtomicBool>,
    on_change: Box<dyn Fn() + Send + Sync>,
}

static WATCHER_CB: OnceLock<WatcherCallback> = OnceLock::new();

unsafe extern "system" fn display_watch_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE => {
            if let Some(cb) = WATCHER_CB.get() {
                cb.changed.store(true, Ordering::Release);
                (cb.on_change)();
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wparam.0 == SPI_SETWORKAREA.0 as usize {
                if let Some(cb) = WATCHER_CB.get() {
                    cb.changed.store(true, Ordering::Release);
                    (cb.on_change)();
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Listens for `WM_DISPLAYCHANGE` and taskbar `SPI_SETWORKAREA` broadcasts on a dedicated
/// thread blocked in `GetMessageW` (0% resting CPU, never interferes with winit's WndProc).
pub struct DisplayChangeWatcher {
    changed: Arc<AtomicBool>,
    hwnd: Arc<AtomicIsize>,
}

impl DisplayChangeWatcher {
    pub fn spawn<F>(on_change: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        let changed = Arc::new(AtomicBool::new(false));
        let hwnd_slot = Arc::new(AtomicIsize::new(0));
        let _ = WATCHER_CB.set(WatcherCallback {
            changed: changed.clone(),
            on_change: Box::new(on_change),
        });

        let hwnd_ref = hwnd_slot.clone();
        std::thread::spawn(move || unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null())
                .map(Into::into)
                .unwrap_or_default();
            let class_name: Vec<u16> = "NOTCHelemetryDisplayWatch\0".encode_utf16().collect();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(display_watch_wndproc),
                hInstance: hinst,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);

            if let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(class_name.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                HWND::default(),
                None,
                hinst,
                None,
            ) {
                hwnd_ref.store(hwnd.0 as isize, Ordering::Release);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                hwnd_ref.store(0, Ordering::Release);
            }
        });

        Self {
            changed,
            hwnd: hwnd_slot,
        }
    }

    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for DisplayChangeWatcher {
    fn drop(&mut self) {
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(raw as *mut std::ffi::c_void),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_monitors() -> Vec<MonitorInfo> {
        vec![
            MonitorInfo {
                id: r"\\.\DISPLAY1".to_owned(),
                short_label: "1*".to_owned(),
                is_primary: true,
                work_px: [0, 0, 1920, 1040],
                bounds_px: [0, 0, 1920, 1080],
                scale: 1.0,
            },
            MonitorInfo {
                id: r"\\.\DISPLAY2".to_owned(),
                short_label: "2".to_owned(),
                is_primary: false,
                work_px: [-2560, 0, 0, 1400],
                bounds_px: [-2560, 0, 0, 1440],
                scale: 1.25,
            },
        ]
    }

    #[test]
    fn resolve_monitor_falls_back_to_primary() {
        let mons = sample_monitors();
        assert_eq!(resolve_monitor(&mons, None).id, r"\\.\DISPLAY1");
        assert_eq!(
            resolve_monitor(&mons, Some(r"\\.\DISPLAY2")).id,
            r"\\.\DISPLAY2"
        );
        assert_eq!(
            resolve_monitor(&mons, Some(r"\\.\DISPLAY99")).id,
            r"\\.\DISPLAY1"
        );
    }

    #[test]
    fn monitor_containing_point_handles_negative_coords() {
        let mons = sample_monitors();
        assert_eq!(monitor_containing_point_px(&mons, 500, 500), Some(0));
        assert_eq!(monitor_containing_point_px(&mons, -100, 700), Some(1));
        assert_eq!(monitor_containing_point_px(&mons, 3000, 500), None);
    }

    #[test]
    fn work_rect_scales_with_ppp() {
        let mons = sample_monitors();
        let r = mons[1].work_rect_for_ppp(1.25);
        assert!((r.left() - (-2048.0)).abs() < 0.1);
        assert!((r.right() - 0.0).abs() < 0.1);
        assert!((r.height() - 1120.0).abs() < 0.1);
    }
}
