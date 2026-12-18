use super::MonitorInfo;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use x11rb::connection::Connection;
use x11rb::protocol::randr::{ConnectionExt as _, NotifyMask};
use x11rb::protocol::xproto::{AtomEnum, ChangeWindowAttributesAux, ConnectionExt, EventMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

fn read_xft_scale(conn: &RustConnection, root: u32) -> f32 {
    if let Ok(val) = std::env::var("QT_SCALE_FACTOR") {
        if let Ok(s) = val.trim().parse::<f32>() {
            if s.is_finite() && (0.5..=4.0).contains(&s) {
                return s;
            }
        }
    }
    if let Ok(val) = std::env::var("GDK_SCALE") {
        if let Ok(s) = val.trim().parse::<f32>() {
            if s.is_finite() && (0.5..=4.0).contains(&s) {
                return s;
            }
        }
    }
    if let Ok(cookie) = conn.get_property(
        false,
        root,
        AtomEnum::RESOURCE_MANAGER,
        AtomEnum::STRING,
        0,
        16 * 1024,
    ) {
        if let Ok(reply) = cookie.reply() {
            if let Ok(text) = std::str::from_utf8(&reply.value) {
                for line in text.lines() {
                    if let Some(rest) = line.strip_prefix("Xft.dpi:") {
                        if let Ok(dpi) = rest.trim().parse::<f32>() {
                            if dpi.is_finite() && dpi >= 48.0 {
                                return (dpi / 96.0).clamp(0.5, 4.0);
                            }
                        }
                    }
                }
            }
        }
    }
    1.0
}

fn read_net_workarea(conn: &RustConnection, root: u32) -> Option<[i32; 4]> {
    let atom = conn
        .intern_atom(false, b"_NET_WORKAREA")
        .ok()?
        .reply()
        .ok()?
        .atom;
    let reply = conn
        .get_property(false, root, atom, AtomEnum::CARDINAL, 0, 4)
        .ok()?
        .reply()
        .ok()?;
    let mut vals = reply.value32()?;
    let x = vals.next()? as i32;
    let y = vals.next()? as i32;
    let w = vals.next()? as i32;
    let h = vals.next()? as i32;
    if w > 0 && h > 0 {
        Some([x, y, x + w, y + h])
    } else {
        None
    }
}

fn intersect_rect(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    let l = a[0].max(b[0]);
    let t = a[1].max(b[1]);
    let r = a[2].min(b[2]);
    let bot = a[3].min(b[3]);
    if r > l && bot > t {
        [l, t, r, bot]
    } else {
        a
    }
}

fn enumerate_x11_monitors() -> Option<Vec<MonitorInfo>> {
    std::env::var_os("DISPLAY")?;
    let (conn, screen_num) = RustConnection::connect(None).ok()?;
    let screen = conn.setup().roots.get(screen_num)?;
    let root = screen.root;
    let scale = read_xft_scale(&conn, root);
    let workarea = read_net_workarea(&conn, root);

    let mut list = Vec::new();
    if let Ok(cookie) = conn.randr_get_monitors(root, true) {
        if let Ok(reply) = cookie.reply() {
            for (idx, m) in reply.monitors.iter().enumerate() {
                if m.width == 0 || m.height == 0 {
                    continue;
                }
                let name = conn
                    .get_atom_name(m.name)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("X11-{}", idx + 1));
                let bounds = [
                    m.x as i32,
                    m.y as i32,
                    m.x as i32 + m.width as i32,
                    m.y as i32 + m.height as i32,
                ];
                let work = workarea
                    .map(|wa| intersect_rect(bounds, wa))
                    .unwrap_or(bounds);
                list.push(MonitorInfo {
                    id: name,
                    short_label: String::new(),
                    is_primary: m.primary,
                    work_px: work,
                    bounds_px: bounds,
                    scale,
                });
            }
        }
    }

    if list.is_empty() {
        let w = (screen.width_in_pixels as i32).max(640);
        let h = (screen.height_in_pixels as i32).max(480);
        let bounds = [0, 0, w, h];
        let work = workarea
            .map(|wa| intersect_rect(bounds, wa))
            .unwrap_or(bounds);
        list.push(MonitorInfo {
            id: "X11-1".to_owned(),
            short_label: "1*".to_owned(),
            is_primary: true,
            work_px: work,
            bounds_px: bounds,
            scale,
        });
    }

    Some(list)
}

/// Fallback for pure Wayland sessions without `DISPLAY`: inspect enabled DRM connectors.
fn enumerate_drm_fallback() -> Vec<MonitorInfo> {
    let mut list = Vec::new();
    let mut x_offset = 0i32;
    if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !fname.starts_with("card") || !fname.contains('-') {
                continue;
            }
            let status = std::fs::read_to_string(path.join("status")).unwrap_or_default();
            let enabled = std::fs::read_to_string(path.join("enabled")).unwrap_or_default();
            if status.trim() != "connected" || enabled.trim() != "enabled" {
                continue;
            }
            let modes = std::fs::read_to_string(path.join("modes")).unwrap_or_default();
            let Some(first_mode) = modes.lines().next() else {
                continue;
            };
            let Some((ws, hs)) = first_mode.trim().split_once('x') else {
                continue;
            };
            let (Ok(w), Ok(h)) = (ws.parse::<i32>(), hs.parse::<i32>()) else {
                continue;
            };
            if w <= 0 || h <= 0 {
                continue;
            }
            let bounds = [x_offset, 0, x_offset + w, h];
            x_offset += w;
            list.push(MonitorInfo {
                id: fname.to_owned(),
                short_label: String::new(),
                is_primary: list.is_empty(),
                work_px: bounds,
                bounds_px: bounds,
                scale: 1.0,
            });
        }
    }
    list
}

/// Enumerate all connected display monitors (primary first, then left-to-right, top-to-bottom).
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut list = enumerate_x11_monitors().unwrap_or_default();
    if list.is_empty() {
        list = enumerate_drm_fallback();
    }
    if list.is_empty() {
        let id = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            "WAYLAND-1"
        } else {
            "DISPLAY-1"
        };
        list.push(MonitorInfo {
            id: id.to_owned(),
            short_label: "1*".to_owned(),
            is_primary: true,
            work_px: [0, 0, 1920, 1080],
            bounds_px: [0, 0, 1920, 1080],
            scale: 1.0,
        });
        return list;
    }

    if !list.iter().any(|m| m.is_primary) {
        list[0].is_primary = true;
    }

    list.sort_by(|a, b| {
        b.is_primary
            .cmp(&a.is_primary)
            .then_with(|| a.bounds_px[0].cmp(&b.bounds_px[0]))
            .then_with(|| a.bounds_px[1].cmp(&b.bounds_px[1]))
            .then_with(|| a.id.cmp(&b.id))
    });

    for (i, m) in list.iter_mut().enumerate() {
        m.short_label = if m.is_primary {
            format!("{}*", i + 1)
        } else {
            format!("{}", i + 1)
        };
    }

    list
}

/// Listens for XRandR screen/output changes and root `_NET_WORKAREA` property changes on X11.
/// On pure Wayland (without `DISPLAY`), stays idle with zero CPU usage.
/// Note: Linux system tray (`StatusNotifierItem`) is not yet implemented; `set_tray_visible` is a no-op.
pub struct DisplayChangeWatcher {
    changed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl DisplayChangeWatcher {
    pub fn spawn<F>(on_change: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        let changed = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));

        if std::env::var_os("DISPLAY").is_some() {
            let changed_ref = changed.clone();
            let stop_ref = stop.clone();
            std::thread::spawn(move || {
                let Ok((conn, screen_num)) = RustConnection::connect(None) else {
                    return;
                };
                let Some(root) = conn.setup().roots.get(screen_num).map(|s| s.root) else {
                    return;
                };
                let _ = conn.randr_select_input(
                    root,
                    NotifyMask::SCREEN_CHANGE | NotifyMask::OUTPUT_CHANGE | NotifyMask::CRTC_CHANGE,
                );
                let _ = conn.change_window_attributes(
                    root,
                    &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
                );
                let workarea_atom = conn
                    .intern_atom(false, b"_NET_WORKAREA")
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| r.atom);
                let _ = conn.flush();

                while !stop_ref.load(Ordering::Acquire) {
                    match conn.wait_for_event() {
                        Ok(Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_)) => {
                            changed_ref.store(true, Ordering::Release);
                            on_change();
                        }
                        Ok(Event::PropertyNotify(ev)) => {
                            if Some(ev.atom) == workarea_atom {
                                changed_ref.store(true, Ordering::Release);
                                on_change();
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            });
        }

        Self { changed, stop }
    }

    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }

    pub fn take_tray_open(&self) -> bool {
        false
    }

    pub fn take_tray_quit(&self) -> bool {
        false
    }

    pub fn set_tray_visible(&self, _visible: bool) {}
}

impl Drop for DisplayChangeWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
