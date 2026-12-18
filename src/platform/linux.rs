use eframe::egui::Pos2;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::{Mutex, OnceLock};
use x11rb::connection::Connection;
use x11rb::properties::WmHints;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, KeyButMask, MapState, PropMode,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::NONE;

const XK_ESCAPE: u32 = 0xff1b;
const NET_WM_STATE_ADD: u32 = 1;
const NET_WM_SOURCE_APPLICATION: u32 = 1;
const NET_WM_DESKTOP_ALL: u32 = 0xFFFF_FFFF;

struct X11InputState {
    conn: RustConnection,
    root: u32,
    escape_keycode: Option<u8>,
    atom_active_window: u32,
    atom_wm_state: u32,
    atom_wm_state_above: u32,
    atom_wm_state_fullscreen: u32,
    atom_wm_state_skip_taskbar: u32,
    atom_wm_state_skip_pager: u32,
    atom_wm_state_sticky: u32,
    atom_wm_desktop: u32,
}

static X11_STATE: OnceLock<Option<Mutex<X11InputState>>> = OnceLock::new();

fn with_x11<T>(f: impl FnOnce(&X11InputState) -> T) -> Option<T> {
    let lock = X11_STATE
        .get_or_init(|| {
            // Avoid probing an X11 display when running on a pure Wayland session without DISPLAY.
            std::env::var_os("DISPLAY")?;
            let (conn, screen_num) = RustConnection::connect(None).ok()?;
            let setup = conn.setup();
            let root = setup.roots.get(screen_num)?.root;
            let min_kc = setup.min_keycode;
            let max_kc = setup.max_keycode;
            let count = max_kc.saturating_sub(min_kc).saturating_add(1);
            let escape_keycode = conn
                .get_keyboard_mapping(min_kc, count)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|reply| {
                    let per = reply.keysyms_per_keycode as usize;
                    if per == 0 {
                        return None;
                    }
                    for (i, chunk) in reply.keysyms.chunks_exact(per).enumerate() {
                        if chunk.contains(&XK_ESCAPE) {
                            return Some(min_kc.saturating_add(i as u8));
                        }
                    }
                    None
                });

            let intern = |name: &[u8]| -> u32 {
                conn.intern_atom(false, name)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| r.atom)
                    .unwrap_or(NONE)
            };

            let atom_active_window = intern(b"_NET_ACTIVE_WINDOW");
            let atom_wm_state = intern(b"_NET_WM_STATE");
            let atom_wm_state_above = intern(b"_NET_WM_STATE_ABOVE");
            let atom_wm_state_fullscreen = intern(b"_NET_WM_STATE_FULLSCREEN");
            let atom_wm_state_skip_taskbar = intern(b"_NET_WM_STATE_SKIP_TASKBAR");
            let atom_wm_state_skip_pager = intern(b"_NET_WM_STATE_SKIP_PAGER");
            let atom_wm_state_sticky = intern(b"_NET_WM_STATE_STICKY");
            let atom_wm_desktop = intern(b"_NET_WM_DESKTOP");

            Some(Mutex::new(X11InputState {
                conn,
                root,
                escape_keycode,
                atom_active_window,
                atom_wm_state,
                atom_wm_state_above,
                atom_wm_state_fullscreen,
                atom_wm_state_skip_taskbar,
                atom_wm_state_skip_pager,
                atom_wm_state_sticky,
                atom_wm_desktop,
            }))
        })
        .as_ref()?;
    let guard = lock.lock().ok()?;
    Some(f(&guard))
}

pub(crate) fn current_process_cpu_us() -> u64 {
    unsafe {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) == 0 {
            (ts.tv_sec.max(0) as u64)
                .saturating_mul(1_000_000)
                .saturating_add((ts.tv_nsec.max(0) as u64) / 1_000)
        } else {
            0
        }
    }
}

/// Global pointer position in physical root-window pixels (X11/XWayland only).
/// Returns `None` on pure Wayland where compositors disallow global pointer queries.
pub(crate) fn get_cursor_physical() -> Option<(i32, i32)> {
    with_x11(|x| {
        let reply = x.conn.query_pointer(x.root).ok()?.reply().ok()?;
        Some((reply.root_x as i32, reply.root_y as i32))
    })
    .flatten()
}

pub(crate) fn get_cursor_logical(ppp: f32) -> Option<Pos2> {
    let (x, y) = get_cursor_physical()?;
    Some(Pos2::new(x as f32 / ppp, y as f32 / ppp))
}

/// Warp pointer to physical root-window coordinates (X11 only; no-op on Wayland).
pub(crate) fn set_cursor_physical(x: i32, y: i32) {
    let _ = with_x11(|st| {
        let _ = st.conn.warp_pointer(
            NONE,
            st.root,
            0,
            0,
            0,
            0,
            x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        );
        let _ = st.conn.flush();
    });
}

/// Global primary mouse button state (X11 only; returns `false` on pure Wayland).
pub(crate) fn is_left_mouse_down() -> bool {
    with_x11(|x| {
        x.conn
            .query_pointer(x.root)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.mask.contains(KeyButMask::BUTTON1))
            .unwrap_or(false)
    })
    .unwrap_or(false)
}

/// Global Escape key state (X11 only; on Wayland egui's focused `key_pressed(Escape)` still fires).
pub(crate) fn is_escape_down() -> bool {
    with_x11(|x| {
        let Some(kc) = x.escape_keycode else {
            return false;
        };
        let Ok(cookie) = x.conn.query_keymap() else {
            return false;
        };
        let Ok(reply) = cookie.reply() else {
            return false;
        };
        let byte_idx = (kc / 8) as usize;
        let bit_mask = 1u8 << (kc % 8);
        reply
            .keys
            .get(byte_idx)
            .map(|&b| (b & bit_mask) != 0)
            .unwrap_or(false)
    })
    .unwrap_or(false)
}

/// Send a 32-bit EWMH `ClientMessage` to the root window so the window manager updates
/// properties on a mapped window without clobbering existing states (such as `_NET_WM_STATE_ABOVE`).
fn send_ewmh_client_message(
    conn: &RustConnection,
    root: u32,
    window_id: u32,
    msg_type: u32,
    data: [u32; 5],
) {
    let event = ClientMessageEvent::new(32, window_id, msg_type, data);
    let _ = conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    );
}

/// Extract the native X11 window ID from a `raw-window-handle` provider, returning `None` on
/// non-X11 backends (such as Wayland).
pub(crate) fn extract_x11_window_id(provider: &impl HasWindowHandle) -> Option<u32> {
    let handle = provider.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Xlib(h) => u32::try_from(h.window).ok().filter(|&id| id != NONE),
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        _ => None,
    }
}

/// Merge `required` EWMH state atoms onto `existing` while preserving order and avoiding
/// duplicates or `NONE` (`0`) entries.
fn merge_ewmh_state_atoms(existing: &[u32], required: &[u32]) -> Vec<u32> {
    let mut merged = Vec::with_capacity(existing.len() + required.len());
    for &atom in existing.iter().chain(required.iter()) {
        if atom != NONE && !merged.contains(&atom) {
            merged.push(atom);
        }
    }
    merged
}

/// Apply Linux X11 EWMH overlay state (`ABOVE`, `SKIP_TASKBAR`, `SKIP_PAGER`, `STICKY`,
/// all-desktops) and `WM_HINTS` `input = false` (no focus steal on map/click) to an X11 window.
///
/// Follows EWMH lifecycle rules:
/// - While unmapped (`MapState::UNMAPPED`), writes `_NET_WM_STATE` (merging with any existing
///   atoms) and `_NET_WM_DESKTOP` directly via `change_property`.
/// - Once mapped, sends `ClientMessage` events (`_NET_WM_STATE_ADD`, source indication `1`).
///
/// Returns `true` when the window is already `MapState::VIEWABLE` (or when X11 cannot be
/// queried, so callers do not retry indefinitely), and `false` while still awaiting mapping.
///
/// `_NET_WM_WINDOW_TYPE_DOCK` is set pre-map via `ViewportBuilder::with_window_type`.
/// `override_redirect` remains disabled.
pub(crate) fn configure_x11_overlay_window(window_id: u32) -> bool {
    if window_id == NONE {
        return true;
    }
    with_x11(|x| {
        // Prevent the overlay from stealing keyboard focus while preserving other WM_HINTS fields.
        let mut hints = WmHints::get(&x.conn, window_id)
            .ok()
            .and_then(|c| c.reply().ok())
            .flatten()
            .unwrap_or_default();
        if hints.input != Some(false) {
            hints.input = Some(false);
            let _ = hints.set(&x.conn, window_id);
        }

        let Some(map_state) = x
            .conn
            .get_window_attributes(window_id)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.map_state)
        else {
            let _ = x.conn.flush();
            return true;
        };

        let required_states = [
            x.atom_wm_state_skip_taskbar,
            x.atom_wm_state_skip_pager,
            x.atom_wm_state_sticky,
            x.atom_wm_state_above,
        ];

        if map_state == MapState::UNMAPPED {
            if x.atom_wm_state != NONE {
                let existing: Vec<u32> = x
                    .conn
                    .get_property(false, window_id, x.atom_wm_state, AtomEnum::ATOM, 0, 64)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .and_then(|r| r.value32().map(|it| it.collect()))
                    .unwrap_or_default();
                let merged = merge_ewmh_state_atoms(&existing, &required_states);
                if !merged.is_empty() && merged != existing {
                    let _ = x.conn.change_property32(
                        PropMode::REPLACE,
                        window_id,
                        x.atom_wm_state,
                        AtomEnum::ATOM,
                        &merged,
                    );
                }
            }
            if x.atom_wm_desktop != NONE {
                let _ = x.conn.change_property32(
                    PropMode::REPLACE,
                    window_id,
                    x.atom_wm_desktop,
                    AtomEnum::CARDINAL,
                    &[NET_WM_DESKTOP_ALL],
                );
            }
            let _ = x.conn.flush();
            return false;
        }

        if x.atom_wm_state != NONE {
            let valid: Vec<u32> = required_states.into_iter().filter(|&a| a != NONE).collect();
            for pair in valid.chunks(2) {
                let second = pair.get(1).copied().unwrap_or(0);
                send_ewmh_client_message(
                    &x.conn,
                    x.root,
                    window_id,
                    x.atom_wm_state,
                    [
                        NET_WM_STATE_ADD,
                        pair[0],
                        second,
                        NET_WM_SOURCE_APPLICATION,
                        0,
                    ],
                );
            }
        }
        if x.atom_wm_desktop != NONE {
            send_ewmh_client_message(
                &x.conn,
                x.root,
                window_id,
                x.atom_wm_desktop,
                [NET_WM_DESKTOP_ALL, NET_WM_SOURCE_APPLICATION, 0, 0, 0],
            );
        }
        let _ = x.conn.flush();
        map_state == MapState::VIEWABLE
    })
    .unwrap_or(true)
}

/// Check `_NET_ACTIVE_WINDOW` for `_NET_WM_STATE_FULLSCREEN` on X11 (EWMH).
/// Returns `false` on pure Wayland or if the window manager does not expose EWMH atoms.
pub(crate) fn is_x11_fullscreen_active() -> bool {
    with_x11(|x| {
        if x.atom_active_window == NONE
            || x.atom_wm_state == NONE
            || x.atom_wm_state_fullscreen == NONE
        {
            return false;
        }
        let active_win = x
            .conn
            .get_property(false, x.root, x.atom_active_window, AtomEnum::WINDOW, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32()?.next())
            .unwrap_or(NONE);
        if active_win == NONE || active_win == x.root {
            return false;
        }
        x.conn
            .get_property(false, active_win, x.atom_wm_state, AtomEnum::ATOM, 0, 32)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| {
                r.value32()
                    .map(|mut it| it.any(|a| a == x.atom_wm_state_fullscreen))
            })
            .unwrap_or(false)
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{merge_ewmh_state_atoms, NONE};

    #[test]
    fn merge_ewmh_state_atoms_preserves_existing_and_deduplicates() {
        let existing = [10, 20, NONE];
        let required = [20, 30, 40, NONE, 30];
        assert_eq!(
            merge_ewmh_state_atoms(&existing, &required),
            vec![10, 20, 30, 40]
        );
    }
}
