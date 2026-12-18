use eframe::egui::Pos2;
use std::sync::{Mutex, OnceLock};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, KeyButMask};
use x11rb::rust_connection::RustConnection;
use x11rb::NONE;

const XK_ESCAPE: u32 = 0xff1b;

struct X11InputState {
    conn: RustConnection,
    root: u32,
    escape_keycode: Option<u8>,
    atom_active_window: u32,
    atom_wm_state: u32,
    atom_wm_state_fullscreen: u32,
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
            let atom_wm_state_fullscreen = intern(b"_NET_WM_STATE_FULLSCREEN");

            Some(Mutex::new(X11InputState {
                conn,
                root,
                escape_keycode,
                atom_active_window,
                atom_wm_state,
                atom_wm_state_fullscreen,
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
