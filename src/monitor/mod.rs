use eframe::egui::{Pos2, Rect};

#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "windows")]
pub use windows::{enumerate_monitors, DisplayChangeWatcher};

#[cfg(target_os = "linux")]
pub use linux::{enumerate_monitors, DisplayChangeWatcher};

/// Metadata for a connected display monitor in physical virtual-screen coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    /// Stable device identifier (e.g. `\\.\DISPLAY1` on Windows, `DP-1` / `eDP-1` on Linux).
    pub id: String,
    /// Short user-facing label (e.g. `1*` or `2`).
    pub short_label: String,
    pub is_primary: bool,
    /// `[left, top, right, bottom]` work area (excludes taskbar/panels) in physical virtual-screen pixels.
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
